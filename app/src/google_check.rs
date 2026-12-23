//! Google sign-in and reading, checked from outside the window, as the notes
//! check is (launch through `open` so it runs as Calenbear, with its
//! keychain and calendar access).
//!
//! `CALENBEAR_GOOGLE_SIGN_IN=<file>`: starts a sign-in, writes the page to
//! open to `<file>.url`, waits for the browser to come back, adds the
//! account to the settings and writes `{"signed_in": "<address>"}` or
//! `{"error": ...}` to `<file>`.
//!
//! `CALENBEAR_GOOGLE_CHECK=<file>`: for each signed-in account, counts its
//! calendars and this month's and next month's events as read from Google,
//! next to the same calendars as the Mac's store has them. Counts only,
//! never a title (see CLAUDE.md).

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use calenbear_core::{get_local_midnight, list_visible_events};
use calenbear_google::GoogleAccount;
use chrono::{Datelike, Local, Months};
use serde_json::{json, Value};

use crate::settings::Settings;
use crate::source::{find_google_groups, load_clients, MacSource, MoveOutcome, Source};

pub fn sign_in(out: &Path) {
    let report = match run_sign_in(out) {
        Ok(email) => json!({ "signed_in": email }),
        Err(error) => json!({ "error": error }),
    };
    let _ = std::fs::write(out, report.to_string());
}

fn run_sign_in(out: &Path) -> Result<String, String> {
    // CALENBEAR_GOOGLE_CLIENT picks a client by its label; else the first.
    let label = std::env::var("CALENBEAR_GOOGLE_CLIENT").ok();
    let clients = load_clients().map_err(|problem| problem.to_string())?;
    let client = clients
        .iter()
        .find(|c| label.is_none() || c.label == label)
        .ok_or("no such client in google-client.json")?;
    let pending = calenbear_google::start_sign_in(client, None)?;
    write_private(&out.with_extension("url"), &pending.url).map_err(|e| e.to_string())?;
    let email = pending.finish(Duration::from_secs(600), &AtomicBool::new(false))?;
    let mut settings = Settings::load();
    if !settings.google_accounts.contains(&email) {
        settings.google_accounts.push(email.clone());
        settings.save();
    }
    Ok(email)
}

/// Writes `text` to `path` readable by you alone: the sign-in page's
/// address carries its one-off state.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Whether the Mac's calendars can be read, as the window would.
fn has_store_access() -> bool {
    calenbear_eventkit::read_access_status() == calenbear_eventkit::AccessStatus::Granted
}

pub fn check(out: &Path) {
    let _ = std::fs::write(out, build_report().to_string());
}

fn build_report() -> Value {
    let settings = Settings::load();
    let clients = match load_clients() {
        Ok(clients) => clients,
        Err(problem) => return json!({ "error": problem.to_string() }),
    };
    let today = Local::now().date_naive().with_day(1).unwrap_or_default();
    let months: Vec<(i64, i64)> = (0..2)
        .filter_map(|n| {
            let first = today.checked_add_months(Months::new(n))?;
            let next = first.checked_add_months(Months::new(1))?;
            Some((
                get_local_midnight(first, &Local),
                get_local_midnight(next, &Local),
            ))
        })
        .collect();
    let mac_calendars = calenbear_eventkit::list_calendars().unwrap_or_default();
    let mut accounts = Vec::new();
    for email in &settings.google_accounts {
        let Some(account) = GoogleAccount::load(&clients, email) else {
            accounts.push(json!({ "account": email, "error": "not in the keychain" }));
            continue;
        };
        let calendars = match account.list_calendars() {
            Ok(calendars) => calendars,
            Err(error) => {
                accounts.push(json!({ "account": email, "error": error.to_string() }));
                continue;
            }
        };
        let shown: Vec<_> = calendars
            .iter()
            .filter(|c| !settings.hidden_calendar_ids.contains(&c.id))
            .collect();
        // The same calendars as the Mac's store has them, by title.
        let groups = find_google_groups(
            &mac_calendars,
            &BTreeMap::from([(email.clone(), calendars.clone())]),
        );
        let mac_ids: HashSet<String> = mac_calendars
            .iter()
            .filter(|c| groups.contains_key(&c.account_id))
            .filter(|c| shown.iter().any(|g| g.title == c.title))
            .map(|c| c.id.clone())
            .collect();
        let mut by_month = Vec::new();
        for &(starts_at, ends_at) in &months {
            let mut google = 0;
            let mut refused = 0;
            let mut invites = 0;
            let mut with_guests = 0;
            for calendar in &shown {
                match account.list_events(calendar, starts_at, ends_at) {
                    Ok(events) => {
                        google += events.len();
                        invites += events
                            .iter()
                            .filter(|e| {
                                e.guests.iter().any(|g| g.is_me)
                                    && !e.guests.iter().all(|g| g.is_me)
                            })
                            .count();
                        with_guests += events.iter().filter(|e| !e.guests.is_empty()).count();
                    }
                    Err(_) => refused += 1,
                }
            }
            let mac = calenbear_eventkit::list_events(starts_at, ends_at)
                .map(|events| {
                    events
                        .iter()
                        .filter(|e| mac_ids.contains(&e.calendar_id))
                        .count()
                })
                .unwrap_or(0);
            // Calendar by calendar, where both have it: occurrences only one
            // side has, by start time and title length (never the title).
            let mac_events =
                calenbear_eventkit::list_events(starts_at, ends_at).unwrap_or_default();
            let (mut only_google, mut only_mac, mut only_all_day, mut only_declined) = (0, 0, 0, 0);
            let mut extra_kinds: BTreeMap<String, usize> = BTreeMap::new();
            let mut same_time_other_title = 0;
            for calendar in &shown {
                let Some(mac_calendar) = mac_calendars
                    .iter()
                    .find(|c| mac_ids.contains(&c.id) && c.title == calendar.title)
                else {
                    continue;
                };
                let from_google = account
                    .list_events(calendar, starts_at, ends_at)
                    .unwrap_or_default();
                let from_mac: Vec<_> = mac_events
                    .iter()
                    .filter(|e| e.calendar_id == mac_calendar.id)
                    .collect();
                let key = |e: &calenbear_core::CalendarEvent| (e.starts_at, e.title.len());
                let mac_keys: HashSet<_> = from_mac.iter().map(|e| key(e)).collect();
                let google_keys: HashSet<_> = from_google.iter().map(key).collect();
                let kinds = account
                    .list_event_kinds(calendar, starts_at, ends_at)
                    .unwrap_or_default();
                for e in from_google.iter().filter(|e| !mac_keys.contains(&key(e))) {
                    if let Some((_, kind)) = kinds.iter().find(|(at, _)| *at == e.starts_at) {
                        *extra_kinds.entry(kind.clone()).or_insert(0) += 1;
                    }
                    let mac_at_same_time = from_mac.iter().any(|m| m.starts_at == e.starts_at);
                    same_time_other_title += usize::from(mac_at_same_time);
                    only_google += 1;
                    only_all_day += usize::from(e.all_day);
                    only_declined +=
                        usize::from(e.participation == calenbear_core::Participation::Declined);
                }
                for e in from_mac.iter().filter(|e| !google_keys.contains(&key(e))) {
                    only_mac += 1;
                    only_all_day += usize::from(e.all_day);
                }
            }
            by_month.push(json!({
                "same_calendars_only_from_google": only_google,
                "same_calendars_only_on_the_mac": only_mac,
                "of_those_all_day": only_all_day,
                "of_those_declined": only_declined,
                "google_only_by_kind": extra_kinds,
                "google_only_with_a_mac_event_at_that_time": same_time_other_title,
                "google_events": google,
                "mac_events_same_calendars": mac,
                "calendars_google_refused": refused,
                "invites": invites,
                "events_with_guests": with_guests,
            }));
        }
        accounts.push(json!({
            "account_domain": email.split('@').nth(1).unwrap_or(""),
            "calendars": calendars.len(),
            "calendars_shown": shown.len(),
            "calendars_also_on_the_mac": mac_ids.len(),
            "this_month_and_next": by_month,
        }));
    }
    // The whole source as the window reads it: Google plus the rest of the Mac.
    let source = Source::from_env(&settings.google_accounts);
    let read = source.list_calendars(has_store_access());
    let mut whole = BTreeMap::new();
    if let Ok(read) = &read {
        whole.insert("calendars", json!(read.calendars.len()));
        whole.insert("took_over_from_the_mac", json!(read.took_over.len()));
    }
    if let Some(&(starts_at, ends_at)) = months.first() {
        match source.list_events(
            starts_at,
            ends_at,
            &settings.hidden_calendar_ids,
            has_store_access(),
        ) {
            Ok(read) => {
                whole.insert(
                    "this_month_calendars_unread",
                    json!(read.unread_calendar_ids.len()),
                );
                let shown: Vec<_> = read
                    .events
                    .into_iter()
                    .filter(|e| !settings.hidden_calendar_ids.contains(&e.calendar_id))
                    .collect();
                whole.insert("this_month_copies", json!(shown.len()));
                whole.insert("this_month_shown", json!(list_visible_events(shown).len()));
            }
            Err(error) => {
                whole.insert("this_month_error", json!(error));
            }
        }
    }
    // How the Mac's store names its accounts (labels only, no calendar
    // titles), and which hold a calendar named after a signed-in address.
    let mut mac_accounts: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    for calendar in &mac_calendars {
        let entry = mac_accounts.entry(calendar.account.clone()).or_default();
        entry.0 += 1;
        if let Some(email) = settings
            .google_accounts
            .iter()
            .find(|e| e.eq_ignore_ascii_case(&calendar.title))
        {
            entry.1.push(email.clone());
        }
    }
    json!({ "accounts": accounts, "window": whole, "mac_accounts": mac_accounts })
}

/// `CALENBEAR_GOOGLE_ANSWER_TEST=<file>`, with `CALENBEAR_GOOGLE_ANSWER_UID`
/// (an invite's iCalendar UID, of a test invite made for this) and
/// `CALENBEAR_GOOGLE_ANSWER` (yes, maybe or no): answers it as the Details
/// buttons do, every copy that can be answered, then reads it back and
/// writes each copy's answer.
pub fn answer_test(out: &Path) {
    let _ = std::fs::write(out, run_answer_test().to_string());
}

fn run_answer_test() -> Value {
    let (Ok(uid), Ok(answer)) = (
        std::env::var("CALENBEAR_GOOGLE_ANSWER_UID"),
        std::env::var("CALENBEAR_GOOGLE_ANSWER"),
    ) else {
        return json!({ "error": "needs CALENBEAR_GOOGLE_ANSWER_UID and CALENBEAR_GOOGLE_ANSWER" });
    };
    let answer = match answer.as_str() {
        "yes" => calenbear_google::Answer::Yes,
        "maybe" => calenbear_google::Answer::Maybe,
        "no" => calenbear_google::Answer::No,
        _ => return json!({ "error": "answer yes, maybe or no" }),
    };
    let settings = Settings::load();
    let Source::Mac(mac) = Source::from_env(&settings.google_accounts) else {
        return json!({ "error": "demo data" });
    };
    let source = Source::Mac(mac.clone());
    let now = chrono::Utc::now().timestamp();
    let read = |source: &Source| -> Result<Vec<calenbear_core::CalendarEvent>, String> {
        source.list_calendars(has_store_access())?;
        Ok(source
            .list_events(
                now - 86_400,
                now + 30 * 86_400,
                &Default::default(),
                has_store_access(),
            )?
            .events
            .into_iter()
            .filter(|e| e.invite_uid.as_deref() == Some(uid.as_str()))
            .collect())
    };
    let before = match read(&source) {
        Ok(found) => found,
        Err(error) => return json!({ "error": error }),
    };
    let Some(merged) = list_visible_events(before.clone())
        .into_iter()
        .next()
        .or_else(|| {
            calenbear_core::merge_duplicate_invites(before.clone())
                .into_iter()
                .next()
        })
    else {
        return json!({ "error": "no event with that UID in the next 30 days" });
    };
    let outcome = mac.answer(&merged.answer_ids, answer);
    let after = read(&source).unwrap_or_default();
    let copies = |events: &[calenbear_core::CalendarEvent]| -> Vec<Value> {
        events
            .iter()
            .map(|e| json!({ "from_google": e.id.starts_with("google|"), "answer": format!("{:?}", e.participation) }))
            .collect()
    };
    json!({
        "copies_before": copies(&before),
        "answered": outcome.answered.len(),
        "failed": outcome.failed.iter().map(|(_, reason)| reason).collect::<Vec<_>>(),
        "copies_after": copies(&after),
    })
}

/// `CALENBEAR_GOOGLE_EDIT_TEST=<file>`, with `CALENBEAR_GOOGLE_EDIT_UID` (the
/// iCalendar UID of a test event of your own, made for this): edits it as
/// the Details form does (a word added to the title, a place, half an hour
/// later), reads it back, then checks a second save from the stale read is
/// refused. Refuses an event with guests, who'd be emailed. Writes what
/// happened, never the event's text.
pub fn edit_test(out: &Path) {
    let _ = std::fs::write(out, run_edit_test().to_string());
}

fn run_edit_test() -> Value {
    const MARK: &str = " (edited by Calenbear)";
    let Ok(uid) = std::env::var("CALENBEAR_GOOGLE_EDIT_UID") else {
        return json!({ "error": "needs CALENBEAR_GOOGLE_EDIT_UID" });
    };
    let settings = Settings::load();
    let Source::Mac(mac) = Source::from_env(&settings.google_accounts) else {
        return json!({ "error": "demo data" });
    };
    let source = Source::Mac(mac.clone());
    let now = chrono::Utc::now().timestamp();
    let find = |source: &Source| -> Result<Option<calenbear_core::MergedEvent>, String> {
        source.list_calendars(has_store_access())?;
        let found: Vec<_> = source
            .list_events(
                now - 86_400,
                now + 30 * 86_400,
                &Default::default(),
                has_store_access(),
            )?
            .events
            .into_iter()
            .filter(|e| e.invite_uid.as_deref() == Some(uid.as_str()))
            .collect();
        Ok(calenbear_core::merge_duplicate_invites(found)
            .into_iter()
            .next())
    };
    let merged = match find(&source) {
        Ok(Some(merged)) => merged,
        Ok(None) => return json!({ "error": "no event with that UID in the next 30 days" }),
        Err(error) => return json!({ "error": error }),
    };
    let Some(copy_id) = merged.editable_id.clone() else {
        return json!({ "editable": false, "copies": merged.copy_ids.len() });
    };
    if merged.shown.guests.iter().any(|g| !g.is_me) {
        return json!({ "error": "it has guests, who'd be emailed: use an event with none" });
    }
    let was = match mac.read_for_editing(&copy_id) {
        Ok(was) => was,
        Err(error) => return json!({ "editable": true, "read": error }),
    };
    if was.has_guests() {
        return json!({ "error": "it has guests, who'd be emailed: use an event with none" });
    }
    let edited = calenbear_core::EventDraft {
        title: format!("{}{MARK}", was.draft.title),
        place: "Calenbear test place".into(),
        starts_at: was.draft.starts_at + 1800,
        ends_at: was.draft.ends_at + 1800,
        ..was.draft.clone()
    };
    let saved = mac.save_edit(&copy_id, &was, &edited);
    let after = find(&source).ok().flatten();
    let shown = after.as_ref().map(|m| &m.shown);
    let stale = calenbear_core::EventDraft {
        title: "stale".into(),
        ..was.draft.clone()
    };
    json!({
        "editable": true,
        "has_guests": was.has_guests(),
        "saved": saved,
        "title_marked": shown.is_some_and(|e| e.title.ends_with(MARK)),
        "place_set": shown.is_some_and(|e| e.location.as_deref() == Some("Calenbear test place")),
        "moved_minutes": shown.map(|e| (e.starts_at - was.draft.starts_at) / 60),
        "length_minutes": shown.map(|e| (e.ends_at - e.starts_at) / 60),
        "stale_save": mac.save_edit(&copy_id, &was, &stale),
    })
}

/// `CALENBEAR_GOOGLE_MOVE_TEST=<file>`: on each signed-in account's own main
/// calendar, makes an event with no guests at 3 am three weeks from now,
/// moves it as a drag does, checks a move from where it no longer is gets
/// refused, moves it back as Undo does, and deletes it, reading Google again
/// after each. Writes what happened, and whether any were left behind.
pub fn move_test(out: &Path) {
    let settings = Settings::load();
    let report = match Source::from_env(&settings.google_accounts) {
        Source::Mac(mac) => settings
            .google_accounts
            .iter()
            .map(|email| match run_move_test(&mac, email) {
                Ok(report) => report,
                Err(error) => json!({ "error": error }),
            })
            .collect(),
        Source::Demo => json!({ "error": "demo data" }),
    };
    let _ = std::fs::write(out, report.to_string());
}

fn run_move_test(mac: &Arc<MacSource>, email: &str) -> Result<Value, String> {
    let source = Source::Mac(mac.clone());
    let calendar = source
        .list_calendars(has_store_access())?
        .calendars
        .into_iter()
        // A main calendar's Google id is the address.
        .find(|c| c.owned && c.id.starts_with("google|") && c.id.ends_with(&format!("|{email}")))
        .ok_or("no main calendar of yours")?;
    let starts_at = Local::now()
        .date_naive()
        .checked_add_days(chrono::Days::new(21))
        .map(|date| get_local_midnight(date, &Local) + 3 * 3600)
        .ok_or("no such date")?;
    let span = (starts_at, starts_at + 1800);
    let moved = (starts_at + 5400, starts_at + 7200);
    // A quick undo of making it.
    let first = mac.create_event(&calendar, "Calenbear test, being deleted", span)?;
    let undone = mac.delete_created(&first);
    let made = mac.create_event(&calendar, "Calenbear test, being deleted", span)?;
    let id = made.event.id.clone();
    let read = || {
        mac.read_for_editing(&id)
            .map(|read| (read.draft.starts_at, read.draft.ends_at))
    };
    let try_move = |was, now| match mac.move_event(&id, was, now, &[]) {
        MoveOutcome::Saved => json!("saved"),
        MoveOutcome::HasGuests(_) => json!("has guests"),
        MoveOutcome::Failed(reason) => json!({ "failed": reason }),
    };
    let is_made = read() == Ok(span);
    let moving = try_move(span, moved);
    let is_moved = read() == Ok(moved);
    let stale_move = try_move(span, moved);
    let moving_back = try_move(moved, span);
    let is_back = read() == Ok(span);
    // It's changed since it was made, so the undo of making it won't do.
    let stale_delete = mac.delete_created(&made);
    let deleted = match (&stale_delete, mac.read_for_editing(&id)) {
        (Ok(()), _) => Ok(()),
        (_, Ok(now)) => mac.delete_created(&made.as_read(&now)),
        (_, Err(error)) => Err(error),
    };
    let left = source
        .list_events(
            starts_at - 3600,
            starts_at + 6 * 3600,
            &Default::default(),
            false,
        )?
        .events
        .iter()
        .filter(|e| e.id == id || e.id == first.event.id)
        .count();
    Ok(json!({
        "made_then_undone": undone,
        "made": is_made,
        "move": moving,
        "is_moved": is_moved,
        "move_from_an_old_place": stale_move,
        "undo": moving_back,
        "is_back": is_back,
        "delete_after_changes": stale_delete,
        "deleted": deleted,
        "left_behind": left,
    }))
}
