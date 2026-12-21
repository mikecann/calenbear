//! `CALENBEAR_NOTES_CHECK=<file>`: reads every event from 90 days back to 90
//! days ahead, draws its notes and place as Details would, and writes how
//! many links came out and what went wrong to `<file>` as JSON, then quits.
//! Counts only, never a title or a word of the notes, so an agent can check
//! real invites read right without seeing them (see CLAUDE.md). Launch it
//! through `open` so it runs as Calenbear, with its calendar access.

use std::io::Write as _;

use calenbear_core::{
    find_link_host, find_note_problems, find_shown_link, is_call_link, list_guests, list_html_tags,
    list_note_links, list_visible_events, notes_to_html, parse_notes, GuestAnswer, NoteProblems,
    Participation, COPY_SCHEME,
};
use calenbear_eventkit::{read_access_status, AccessStatus};

use crate::settings::Settings;
use crate::source::Source;

const DAYS_EACH_WAY: i64 = 90;

pub fn run(out: &std::path::Path) {
    let report = match build_report() {
        Ok(report) => report,
        Err(error) => serde_json::json!({ "error": error }),
    };
    let written = std::fs::write(out, report.to_string());
    if let Err(error) = written {
        let _ = writeln!(
            std::io::stderr(),
            "couldn't write {}: {error}",
            out.display()
        );
    }
}

fn build_report() -> Result<serde_json::Value, String> {
    if read_access_status() != AccessStatus::Granted {
        return Err("no calendar access".into());
    }
    let now = chrono::Utc::now().timestamp();
    let span = DAYS_EACH_WAY * 24 * 3600;
    // As the window reads them: Google accounts from Google, the rest from
    // the Mac's calendar store.
    let settings = Settings::load();
    let source = Source::from_env(&settings.google_accounts);
    source.list_calendars(true)?;
    let events = source
        .list_events(now - span, now + span, &settings.hidden_calendar_ids, true)?
        .events;
    let mut total = NoteProblems::default();
    let mut with_notes = 0;
    let mut with_addresses_but_no_links = 0;
    let mut with_problems = 0;
    // Notes whose HTML for the text view has a stray tag, or lost a link or ⧉.
    let mut markdown_mismatches = 0;
    for event in &events {
        let texts: Vec<&str> = [event.notes.as_deref(), event.location.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if texts.is_empty() {
            continue;
        }
        with_notes += 1;
        let mut problems = NoteProblems::default();
        for text in &texts {
            let lines = parse_notes(text);
            let found = find_note_problems(&lines);
            // The HTML for the text view: only its own tags, and a link for
            // every link the notes have, plus at least one ⧉ if any codes.
            let html = notes_to_html(&lines);
            let tags_ok = list_html_tags(&html).iter().all(|tag| {
                [
                    "p", "/p", "br", "b", "/b", "code", "/code", "a", "/a", "ul", "/ul", "li",
                    "/li",
                ]
                .contains(tag)
            });
            let copy_links = html.matches(&format!("href=\"{COPY_SCHEME}")).count();
            let other_links = html.matches("<a ").count() - copy_links;
            let has_codes = lines.iter().flat_map(|l| &l.spans).any(|s| s.code);
            if !tags_ok || other_links != found.links || has_codes != (copy_links > 0) {
                markdown_mismatches += 1;
            }
            problems.links += found.links;
            problems.unlinked_addresses += found.unlinked_addresses;
            problems.leftover_tags += found.leftover_tags;
            problems.leftover_entities += found.leftover_entities;
        }
        let has_address = texts
            .iter()
            .any(|t| t.contains("http://") || t.contains("https://"));
        if has_address && problems.links == 0 {
            with_addresses_but_no_links += 1;
        }
        if problems.unlinked_addresses + problems.leftover_tags + problems.leftover_entities > 0 {
            with_problems += 1;
        }
        total.links += problems.links;
        total.unlinked_addresses += problems.unlinked_addresses;
        total.leftover_tags += problems.leftover_tags;
        total.leftover_entities += problems.leftover_entities;
    }
    // Guest lists, as Details shows them (merged, then listed).
    let mut guests = GuestCheck::default();
    for event in &events {
        let listed = list_guests(&event.guests);
        if listed.is_empty() {
            continue;
        }
        guests.events_with_guests += 1;
        guests.guests += listed.len();
        guests.answered += listed
            .iter()
            .filter(|g| g.answer != GuestAnswer::Pending)
            .count();
        guests.unnamed += listed
            .iter()
            .filter(|g| g.name.is_none() && g.email.is_none())
            .count();
        guests.address_only += listed.iter().filter(|g| g.name.is_none()).count();
        if listed.iter().any(|g| g.organizer) {
            guests.with_organizer += 1;
        }
        if event.participation != Participation::NotInvited && !listed.iter().any(|g| g.is_me) {
            guests.invited_but_me_missing += 1;
        }
    }
    // What Details offers: Edit on your own events, and an invite you
    // were sent should never be one of them.
    let (mut editable, mut editable_invites) = (0, 0);
    // Join: events with any link on a call service's site, and how many of
    // those Upcoming would offer Join on (a meeting's link, not its
    // download page), so a stricter call-link rule can be checked.
    let (mut on_call_sites, mut joinable) = (0, 0);
    for event in list_visible_events(events.clone()) {
        if has_call_site_link(&event.shown) {
            on_call_sites += 1;
            if find_shown_link(&event.shown).is_some_and(|link| is_call_link(&link)) {
                joinable += 1;
            }
        }
        if event.shown.guests.iter().filter(|g| g.is_me).count() > 1 {
            guests.shown_with_both_addresses_marked += 1;
        }
        if event.editable_id.is_some() {
            editable += 1;
            let sent_to_you = event.shown.guests.iter().any(|g| g.organizer && !g.is_me)
                && event.copy_ids.len() == 1;
            if sent_to_you {
                editable_invites += 1;
            }
        }
    }
    Ok(serde_json::json!({
        "events_with_guests": guests.events_with_guests,
        "guests": guests.guests,
        "guests_answered": guests.answered,
        "guests_without_name_or_address": guests.unnamed,
        "guests_shown_by_address": guests.address_only,
        "events_with_an_organizer": guests.with_organizer,
        "events_invited_but_not_on_guest_list": guests.invited_but_me_missing,
        "double_invites_marking_both_your_addresses": guests.shown_with_both_addresses_marked,
        "events": events.len(),
        "shown_events_you_can_edit": editable,
        "editable_but_organised_by_someone_else": editable_invites,
        "events_with_notes_or_place": with_notes,
        "links": total.links,
        "unlinked_addresses": total.unlinked_addresses,
        "leftover_tags": total.leftover_tags,
        "leftover_entities": total.leftover_entities,
        "events_with_problems": with_problems,
        "events_with_addresses_but_no_links": with_addresses_but_no_links,
        "events_whose_html_is_off": markdown_mismatches,
        "events_with_a_call_site_link": on_call_sites,
        "of_those_offering_join": joinable,
    }))
}

/// Whether any of the event's links (its URL, place or notes) is on a video
/// call service's site, meeting or not.
fn has_call_site_link(event: &calenbear_core::CalendarEvent) -> bool {
    let notes = event.notes.as_deref().map(parse_notes).unwrap_or_default();
    let mut links: Vec<String> = list_note_links(&notes).map(str::to_string).collect();
    links.extend(event.url.iter().chain(&event.location).cloned());
    links.iter().any(|link| {
        let host = find_link_host(link).to_ascii_lowercase();
        [
            "zoom.us",
            "meet.google.com",
            "teams.microsoft.com",
            "teams.live.com",
            "whereby.com",
            "webex.com",
        ]
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
    })
}

#[derive(Default)]
struct GuestCheck {
    events_with_guests: usize,
    guests: usize,
    answered: usize,
    unnamed: usize,
    address_only: usize,
    with_organizer: usize,
    invited_but_me_missing: usize,
    shown_with_both_addresses_marked: usize,
}
