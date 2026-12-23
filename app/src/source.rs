//! Where the calendars come from. On the Mac: your Google accounts straight
//! from Google (so you can answer invites), and everything else (iCloud,
//! subscriptions, Birthdays) from the Mac's calendar store, with the store's
//! copies of the Google accounts left out. Or made-up demo data
//! (`CALENBEAR_DEMO=1`) for screenshots and checks, so nobody but you ever
//! sees your real events, agents included.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use calenbear_core::{AccountKind, CalendarEvent, CalendarInfo, EventDraft};
use calenbear_google::{
    Answer, ClientFile, ClientFileProblem, CreatedEvent, EditableEvent, GoogleAccount, GoogleError,
};

use crate::demo;
use crate::settings::find_settings_folder;

/// The most Google calendars read at once for one read of the calendars or
/// a month, so a poll doesn't start a thread per calendar per month.
const GOOGLE_READS_AT_ONCE: usize = 4;

#[derive(Clone)]
pub enum Source {
    Mac(Arc<MacSource>),
    Demo,
}

/// The calendars, and which Mac calendars a Google one took over from (old
/// id, new id), so hiding one carries over.
pub struct CalendarRead {
    pub calendars: Vec<CalendarInfo>,
    pub took_over: Vec<(String, String)>,
}

/// One read of events. A Google calendar that couldn't be read is named
/// rather than failing the read, so one account's trouble doesn't blank the
/// rest, and what was read of it last time can stay.
#[derive(Debug, Default)]
pub struct EventRead {
    pub events: Vec<CalendarEvent>,
    /// Calendars whose events this read lacks because reading them failed.
    pub unread_calendar_ids: BTreeSet<String>,
}

/// What's wrong reading one Google account, as the sidebar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountProblem {
    pub message: String,
    /// Its sign-in has to be done again.
    pub signed_out: bool,
}

/// What a problem is with, so it's cleared only when that reads again.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ProblemScope {
    /// The keychain had no sign-in for it.
    SignIn,
    CalendarList,
    /// One calendar's events for the month starting at `month_starts_at`:
    /// another month reading fine says nothing about this one.
    Calendar {
        id: String,
        month_starts_at: i64,
    },
}

/// How answering an invite's copies went: each is answered on its own, so
/// one failing doesn't undo the others.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AnswerOutcome {
    pub answered: Vec<String>,
    /// Copies that weren't answered, and why.
    pub failed: Vec<(String, String)>,
}

impl AnswerOutcome {
    /// What to tell you when some or all copies weren't answered.
    pub fn describe_failure(&self) -> Option<String> {
        let (_, first) = self.failed.first()?;
        if self.answered.is_empty() {
            return Some(first.clone());
        }
        let total = self.answered.len() + self.failed.len();
        Some(format!(
            "{} of {total} copies weren't answered: {first}",
            self.failed.len()
        ))
    }
}

/// How moving an event went.
#[derive(Debug, PartialEq, Eq)]
pub enum MoveOutcome {
    Saved,
    /// Not sent: it has guests you haven't said yes to emailing. All of
    /// them, by address.
    HasGuests(Vec<String>),
    Failed(String),
}

#[derive(Default)]
pub struct MacSource {
    accounts: Mutex<Vec<Arc<GoogleAccount>>>,
    /// Each account's calendars as last read, for reading their events.
    google_calendars: Mutex<BTreeMap<String, Vec<CalendarInfo>>>,
    /// What's wrong with each account, by what failed, each cleared when
    /// that reads again.
    problems: Mutex<BTreeMap<String, BTreeMap<ProblemScope, AccountProblem>>>,
}

/// Where the Google sign-in's OAuth client lives (see `ClientFile`).
pub fn client_file_path() -> Option<std::path::PathBuf> {
    Some(find_settings_folder()?.join("google-client.json"))
}

/// The OAuth clients to sign in with: one per Google Cloud project
/// (personal, and Convex's, whose Workspace only takes its own apps).
pub fn load_clients() -> Result<Vec<ClientFile>, ClientFileProblem> {
    ClientFile::load_all(&client_file_path().ok_or(ClientFileProblem::Missing)?)
}

impl Source {
    pub fn from_env(google_accounts: &[String]) -> Self {
        match std::env::var("CALENBEAR_DEMO").as_deref() {
            Ok("1") => Source::Demo,
            _ => {
                let source = MacSource::default();
                source.sign_in_accounts(google_accounts);
                Source::Mac(Arc::new(source))
            }
        }
    }

    pub fn is_mac(&self) -> bool {
        matches!(self, Source::Mac(_))
    }

    /// Every calendar: Google's, and the Mac store's when `store_access`
    /// (Calenbear may read it).
    pub fn list_calendars(&self, store_access: bool) -> Result<CalendarRead, String> {
        match self {
            Source::Mac(mac) => mac.list_calendars(store_access),
            Source::Demo => Ok(CalendarRead {
                calendars: demo::list_demo_calendars(),
                took_over: Vec::new(),
            }),
        }
    }

    /// Events in `[starts_at, ends_at)`. Google calendars in `hidden` aren't
    /// asked for; the Mac store is read only when `store_access`. Fails only
    /// when the Mac store can't be read.
    pub fn list_events(
        &self,
        starts_at: i64,
        ends_at: i64,
        hidden: &BTreeSet<String>,
        store_access: bool,
    ) -> Result<EventRead, String> {
        match self {
            Source::Mac(mac) => mac.list_events(starts_at, ends_at, hidden, store_access),
            Source::Demo => Ok(EventRead {
                events: demo::list_demo_events(starts_at, ends_at),
                unread_calendar_ids: BTreeSet::new(),
            }),
        }
    }
}

impl MacSource {
    /// Loads these accounts' sign-ins from the keychain, replacing any
    /// signed in before. One with no sign-in there is noted as signed out,
    /// so it still shows, with a way to sign in again.
    pub fn sign_in_accounts(&self, emails: &[String]) {
        let clients = load_clients().unwrap_or_default();
        let mut loaded = Vec::new();
        for email in emails {
            let account = GoogleAccount::load(&clients, email);
            let result = match &account {
                Some(_) => Ok(()),
                None => Err(AccountProblem {
                    message: "not signed in on this Mac".into(),
                    signed_out: true,
                }),
            };
            self.note_problem(email, ProblemScope::SignIn, result);
            loaded.extend(account.map(Arc::new));
        }
        if let Ok(mut accounts) = self.accounts.lock() {
            *accounts = loaded;
        }
        if let Ok(mut calendars) = self.google_calendars.lock() {
            calendars.retain(|email, _| emails.contains(email));
        }
        if let Ok(mut problems) = self.problems.lock() {
            problems.retain(|email, _| emails.contains(email));
        }
    }

    fn accounts(&self) -> Vec<Arc<GoogleAccount>> {
        self.accounts.lock().map(|a| a.clone()).unwrap_or_default()
    }

    /// The OAuth client `email` signed in with, to sign in with again.
    pub fn find_client_id(&self, email: &str) -> Option<String> {
        self.accounts()
            .iter()
            .find(|account| account.email == email)
            .map(|account| account.client_id().to_string())
    }

    /// The Mac store's calendars for the accounts read from Google, which
    /// are left out (`find_google_groups` finds them).
    fn list_replaced(&self, mac: &[CalendarInfo]) -> Vec<CalendarInfo> {
        let google = self
            .google_calendars
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let groups = find_google_groups(mac, &google);
        mac.iter()
            .filter_map(|c| {
                // Named after the address it is, for matching by title.
                let email = groups.get(&c.account_id)?;
                let mut c = c.clone();
                c.account = email.clone();
                Some(c)
            })
            .collect()
    }

    /// One problem per account with any: a lapsed sign-in first, as signing
    /// in again fixes the rest.
    pub fn problems(&self) -> Vec<(String, AccountProblem)> {
        let Ok(problems) = self.problems.lock() else {
            return Vec::new();
        };
        problems
            .iter()
            .filter_map(|(email, scopes)| {
                let problem = scopes
                    .values()
                    .find(|p| p.signed_out)
                    .or_else(|| scopes.values().next())?;
                Some((email.clone(), problem.clone()))
            })
            .collect()
    }

    fn note_problem(&self, email: &str, scope: ProblemScope, result: Result<(), AccountProblem>) {
        let Ok(mut problems) = self.problems.lock() else {
            return;
        };
        let scopes = problems.entry(email.to_string()).or_default();
        match result {
            Ok(()) => {
                scopes.remove(&scope);
            }
            Err(problem) => {
                scopes.insert(scope, problem);
            }
        }
        if scopes.is_empty() {
            problems.remove(email);
        }
    }

    /// Notes how reading `scope` of `email` went; `what` names it in the
    /// message (a calendar's title).
    fn note_result<T>(
        &self,
        email: &str,
        scope: ProblemScope,
        what: Option<&str>,
        result: &Result<T, GoogleError>,
    ) {
        let problem = match result {
            Ok(_) => Ok(()),
            Err(error) => Err(AccountProblem {
                message: match what {
                    Some(what) => format!("{what}: {error}"),
                    None => error.to_string(),
                },
                signed_out: matches!(error, GoogleError::SignedOut),
            }),
        };
        self.note_problem(email, scope, problem);
    }

    /// Forgets problems with months no panel shows any more (each month's
    /// start), which won't be read again to clear them.
    pub fn forget_problems_for_months_except(&self, month_starts: &BTreeSet<i64>) {
        let Ok(mut problems) = self.problems.lock() else {
            return;
        };
        for scopes in problems.values_mut() {
            scopes.retain(|scope, _| match scope {
                ProblemScope::Calendar {
                    month_starts_at, ..
                } => month_starts.contains(month_starts_at),
                ProblemScope::SignIn | ProblemScope::CalendarList => true,
            });
        }
        problems.retain(|_, scopes| !scopes.is_empty());
    }

    /// Forgets problems with calendars no longer read (hidden, or gone), so
    /// they don't stay up with nothing to clear them.
    fn forget_problems_outside(&self, read: &[(Arc<GoogleAccount>, CalendarInfo)]) {
        let Ok(mut problems) = self.problems.lock() else {
            return;
        };
        for scopes in problems.values_mut() {
            scopes.retain(|scope, _| match scope {
                ProblemScope::Calendar { id, .. } => read.iter().any(|(_, c)| c.id == *id),
                ProblemScope::SignIn | ProblemScope::CalendarList => true,
            });
        }
        problems.retain(|_, scopes| !scopes.is_empty());
    }

    fn list_calendars(&self, store_access: bool) -> Result<CalendarRead, String> {
        let mac = if store_access {
            calenbear_eventkit::list_calendars().map_err(|e| e.to_string())?
        } else {
            Vec::new()
        };
        let accounts = self.accounts();
        let read = run_bounded(&accounts, GOOGLE_READS_AT_ONCE, |account| {
            account.list_calendars()
        });
        let mut google = Vec::new();
        for (account, result) in accounts.iter().zip(read) {
            let email = account.email.clone();
            self.note_result(&email, ProblemScope::CalendarList, None, &result);
            let calendars = match result {
                Ok(calendars) => {
                    if let Ok(mut cache) = self.google_calendars.lock() {
                        cache.insert(email, calendars.clone());
                    }
                    calendars
                }
                // Offline: keep the list read last time.
                Err(_) => self
                    .google_calendars
                    .lock()
                    .ok()
                    .and_then(|cache| cache.get(&email).cloned())
                    .unwrap_or_default(),
            };
            google.extend(calendars);
        }
        let replaced = self.list_replaced(&mac);
        let kept: Vec<CalendarInfo> = mac
            .into_iter()
            .filter(|c| !replaced.iter().any(|r| r.id == c.id))
            .collect();
        let took_over: Vec<(String, String)> = google
            .iter()
            .filter_map(|new| {
                let old = replaced.iter().find(|old| {
                    old.account.eq_ignore_ascii_case(&new.account) && old.title == new.title
                })?;
                Some((old.id.clone(), new.id.clone()))
            })
            .collect();
        // An account the Mac had: a calendar it didn't sync (a colleague's
        // added in Google) starts hidden, so nothing new floods the week.
        for calendar in &mut google {
            let account_was_on_the_mac = replaced
                .iter()
                .any(|old| old.account.eq_ignore_ascii_case(&calendar.account));
            // A primary calendar's Google id is the address.
            let is_primary = calendar
                .id
                .to_lowercase()
                .ends_with(&format!("|{}", calendar.account.to_lowercase()));
            if account_was_on_the_mac
                && !is_primary
                && !took_over.iter().any(|(_, new)| *new == calendar.id)
            {
                calendar.starts_hidden = true;
            }
        }
        let mut calendars = kept;
        calendars.extend(google);
        Ok(CalendarRead {
            calendars,
            took_over,
        })
    }

    fn list_events(
        &self,
        starts_at: i64,
        ends_at: i64,
        hidden: &BTreeSet<String>,
        store_access: bool,
    ) -> Result<EventRead, String> {
        let mut events = Vec::new();
        if store_access {
            events =
                calenbear_eventkit::list_events(starts_at, ends_at).map_err(|e| e.to_string())?;
            if !self.accounts().is_empty() {
                let mac = calenbear_eventkit::list_calendars().map_err(|e| e.to_string())?;
                let replaced: HashSet<String> =
                    self.list_replaced(&mac).into_iter().map(|c| c.id).collect();
                events.retain(|e| !replaced.contains(&e.calendar_id));
            }
        }
        let accounts = self.accounts();
        let calendars = self
            .google_calendars
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let jobs: Vec<(Arc<GoogleAccount>, CalendarInfo)> = accounts
            .iter()
            .flat_map(|account| {
                calendars
                    .get(&account.email)
                    .into_iter()
                    .flatten()
                    .filter(|c| !hidden.contains(&c.id))
                    .map(|c| (account.clone(), c.clone()))
            })
            .collect();
        self.forget_problems_outside(&jobs);
        let read = run_bounded(&jobs, GOOGLE_READS_AT_ONCE, |(account, calendar)| {
            account.list_events(calendar, starts_at, ends_at)
        });
        let mut unread_calendar_ids = BTreeSet::new();
        for ((account, calendar), result) in jobs.iter().zip(read) {
            let month = chrono::DateTime::from_timestamp(starts_at, 0)
                .map(|at| at.with_timezone(&chrono::Local).format("%B").to_string())
                .unwrap_or_default();
            self.note_result(
                &account.email,
                ProblemScope::Calendar {
                    id: calendar.id.clone(),
                    month_starts_at: starts_at,
                },
                Some(&format!("{} ({month})", calendar.title)),
                &result,
            );
            match result {
                Ok(found) => events.extend(found),
                Err(_) => {
                    unread_calendar_ids.insert(calendar.id.clone());
                }
            }
        }
        Ok(EventRead {
            events,
            unread_calendar_ids,
        })
    }

    /// Answers the invite as you in each of `copy_ids`
    /// (`MergedEvent::answer_ids`), every one tried whatever the others do.
    pub fn answer(&self, copy_ids: &[String], answer: Answer) -> AnswerOutcome {
        let mut outcome = AnswerOutcome::default();
        for id in copy_ids {
            let result = match self.find_account(id) {
                Err(reason) => Err(reason),
                Ok(account) => match account.answer(id, answer) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err("you're not on its guest list any more".to_string()),
                    Err(error) => Err(error.to_string()),
                },
            };
            match result {
                Ok(()) => outcome.answered.push(id.clone()),
                Err(reason) => outcome.failed.push((id.clone(), reason)),
            }
        }
        outcome
    }

    fn find_account(&self, copy_id: &str) -> Result<Arc<GoogleAccount>, String> {
        self.accounts()
            .into_iter()
            .find(|account| calenbear_google::is_from_account(&account.email, copy_id))
            .ok_or_else(|| "its Google account isn't signed in".to_string())
    }

    /// The copy `copy_id` as it is in Google now, for the edit form.
    pub fn read_for_editing(&self, copy_id: &str) -> Result<EditableEvent, String> {
        self.find_account(copy_id)?
            .read_for_editing(copy_id)
            .map_err(|e| e.to_string())
    }

    /// Moves the copy `copy_id` from `was` to `now` (start and end), if
    /// it's still at `was` in Google. When it turns out to have guests besides
    /// `may_email`, who Google would email, it's left alone.
    pub fn move_event(
        &self,
        copy_id: &str,
        was: (i64, i64),
        now: (i64, i64),
        may_email: &[String],
    ) -> MoveOutcome {
        let read = match self.read_for_editing(copy_id) {
            Ok(read) => read,
            Err(reason) => return MoveOutcome::Failed(reason),
        };
        if (read.draft.starts_at, read.draft.ends_at) != was {
            return MoveOutcome::Failed("someone moved it in Google first".into());
        }
        let is_agreed = |guest: &String| may_email.iter().any(|g| g.eq_ignore_ascii_case(guest));
        if !read.guests.iter().all(is_agreed) {
            return MoveOutcome::HasGuests(read.guests);
        }
        let draft = EventDraft {
            starts_at: now.0,
            ends_at: now.1,
            ..read.draft.clone()
        };
        match self.save_edit(copy_id, &read, &draft) {
            Ok(()) => MoveOutcome::Saved,
            Err(reason) => MoveOutcome::Failed(reason),
        }
    }

    /// Adds an event to `calendar`, a Google one of yours.
    pub fn create_event(
        &self,
        calendar: &CalendarInfo,
        title: &str,
        span: (i64, i64),
    ) -> Result<CreatedEvent, String> {
        self.find_account(&calendar.id)?
            .create_event(calendar, title, span.0, span.1)
            .map_err(|e| e.to_string())
    }

    /// Takes back an event just made here.
    pub fn delete_created(&self, created: &CreatedEvent) -> Result<(), String> {
        self.find_account(&created.event.id)?
            .delete_created(created)
            .map_err(|e| e.to_string())
    }

    /// Saves the form's changes to the copy `copy_id`.
    pub fn save_edit(
        &self,
        copy_id: &str,
        was: &EditableEvent,
        now: &EventDraft,
    ) -> Result<(), String> {
        self.find_account(copy_id)?
            .save_edit(copy_id, was, now)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// `work` on each of `jobs`, at most `limit` at once, the results in the
/// jobs' order.
fn run_bounded<J: Sync, R: Send>(
    jobs: &[J],
    limit: usize,
    work: impl Fn(&J) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let workers = limit.clamp(1, jobs.len().max(1));
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(job) = jobs.get(index) else {
                            return done;
                        };
                        done.push((index, work(job)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Which of the Mac store's accounts (by EventKit's id for them,
/// `CalendarInfo::account_id`) is which signed-in Google account: a CalDAV
/// account (as the Mac adds Google ones) named after the address. Nothing
/// weaker counts: an account taken for Google wrongly is hidden whole,
/// while one missed only shows its events twice, and the merge folds most
/// of those. So a Google account the Mac calls "Google" is left showing, as
/// are Fastmail, Nextcloud and iCloud with calendars named like Google's,
/// and any other kind of account that happens to share the address's name.
pub fn find_google_groups(
    mac: &[CalendarInfo],
    google: &BTreeMap<String, Vec<CalendarInfo>>,
) -> BTreeMap<String, String> {
    mac.iter()
        .filter(|calendar| {
            calendar.account_kind == Some(AccountKind::CalDav) && !calendar.account_id.is_empty()
        })
        .filter_map(|calendar| {
            let email = google
                .keys()
                .find(|email| calendar.account.eq_ignore_ascii_case(email))?;
            Some((calendar.account_id.clone(), email.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use calenbear_core::CalendarKind;

    fn calendar(id: &str, title: &str, account: &str) -> CalendarInfo {
        CalendarInfo {
            id: id.into(),
            title: title.into(),
            account: account.into(),
            color: 0,
            kind: CalendarKind::Regular,
            starts_hidden: false,
            writable: false,
            owned: false,
            account_kind: Some(AccountKind::CalDav),
            account_id: format!("source-{account}"),
        }
    }

    #[test]
    fn an_account_is_only_taken_for_google_when_named_after_its_address() {
        // A Google account the Mac calls "Google", and others whose
        // calendars are named like Google's: all left showing.
        let mut fastmail = calendar("x", "Calendar", "Fastmail");
        fastmail.account_kind = Some(AccountKind::CalDav);
        let mac = [
            calendar("a", "mike cann", "Google"),
            calendar("b", "Family", "Google"),
            calendar("d", "Family", "iCloud"),
            fastmail,
            calendar("f", "Calendar", "Me@Home.example"),
        ];
        let google = BTreeMap::from([(
            "me@home.example".to_string(),
            vec![
                calendar("g1", "mike cann", "me@home.example"),
                calendar("g2", "Family", "me@home.example"),
                calendar("g3", "Calendar", "me@home.example"),
            ],
        )]);
        assert_eq!(
            find_google_groups(&mac, &google),
            BTreeMap::from([(
                "source-Me@Home.example".to_string(),
                "me@home.example".to_string()
            )])
        );
    }

    #[test]
    fn only_the_google_account_itself_is_taken_not_others_named_alike() {
        // An Exchange account the Mac also names after the address.
        let mut exchange = calendar("x", "Calendar", "me@home.example");
        exchange.account_kind = Some(AccountKind::Exchange);
        exchange.account_id = "source-exchange".into();
        let mac = [calendar("f", "Calendar", "me@home.example"), exchange];
        let google = BTreeMap::from([(
            "me@home.example".to_string(),
            vec![calendar("g", "Calendar", "me@home.example")],
        )]);
        assert_eq!(
            find_google_groups(&mac, &google),
            BTreeMap::from([(
                "source-me@home.example".to_string(),
                "me@home.example".to_string()
            )])
        );
    }

    #[test]
    fn an_account_named_after_the_address_is_found_even_with_other_titles() {
        let mac = [calendar("f", "Calendar", "me@work.example")];
        let google = BTreeMap::from([(
            "me@work.example".to_string(),
            vec![calendar("g", "me@work.example", "me@work.example")],
        )]);
        assert_eq!(find_google_groups(&mac, &google).len(), 1);
    }

    #[test]
    fn icloud_and_other_kinds_of_account_are_never_taken_for_google() {
        let mut exchange = calendar("x", "Family", "Work");
        exchange.account_kind = Some(AccountKind::Exchange);
        let mac = [
            calendar("a", "Family", "iCloud"),
            calendar("b", "Calendar", "iCloud"),
            exchange,
        ];
        let google = BTreeMap::from([(
            "me@home.example".to_string(),
            vec![
                calendar("g1", "Family", "me@home.example"),
                calendar("g2", "Calendar", "me@home.example"),
            ],
        )]);
        assert!(find_google_groups(&mac, &google).is_empty());
    }

    #[test]
    fn bounded_work_runs_every_job_in_order_a_few_at_a_time() {
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let jobs: Vec<u32> = (0..20).collect();
        let results = run_bounded(&jobs, 4, |job| {
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            running.fetch_sub(1, Ordering::SeqCst);
            job * 2
        });
        assert_eq!(results, (0..20).map(|j| j * 2).collect::<Vec<_>>());
        assert!(most.load(Ordering::SeqCst) <= 4);
        assert!(run_bounded(&Vec::<u32>::new(), 4, |j| *j).is_empty());
    }

    #[test]
    fn a_partly_failed_answer_says_how_many_failed() {
        let all_good = AnswerOutcome {
            answered: vec!["a".into()],
            failed: Vec::new(),
        };
        assert_eq!(all_good.describe_failure(), None);
        let half = AnswerOutcome {
            answered: vec!["a".into()],
            failed: vec![("b".into(), "offline".into())],
        };
        assert_eq!(
            half.describe_failure().as_deref(),
            Some("1 of 2 copies weren't answered: offline")
        );
        let none = AnswerOutcome {
            answered: Vec::new(),
            failed: vec![("b".into(), "offline".into())],
        };
        assert_eq!(none.describe_failure().as_deref(), Some("offline"));
    }

    #[test]
    fn a_calendars_problem_stays_until_that_calendar_reads() {
        let source = MacSource::default();
        let failed: Result<(), GoogleError> = Err(GoogleError::Network("offline".into()));
        let worked: Result<(), GoogleError> = Ok(());
        let scope = |id: &str, month_starts_at: i64| ProblemScope::Calendar {
            id: id.into(),
            month_starts_at,
        };
        let team = scope("team", 1);
        let other = scope("other", 1);
        // The same calendar reading fine for another month clears nothing.
        source.note_result("me@x", team.clone(), Some("Team"), &failed);
        source.note_result("me@x", scope("team", 2), Some("Team"), &worked);
        assert_eq!(source.problems().len(), 1);
        source.note_result("me@x", team.clone(), Some("Team"), &failed);
        source.note_result("me@x", other, Some("Other"), &worked);
        assert_eq!(
            source.problems()[0].1.message,
            "Team: couldn't reach Google: offline"
        );
        source.note_result("me@x", team, Some("Team"), &worked);
        assert!(source.problems().is_empty());
        // A lapsed sign-in comes first.
        source.note_result("me@x", scope("a", 1), Some("A"), &failed);
        source.note_result(
            "me@x",
            ProblemScope::CalendarList,
            None,
            &Err::<(), _>(GoogleError::SignedOut),
        );
        assert!(source.problems()[0].1.signed_out);
    }

    #[test]
    fn problems_with_months_no_longer_shown_are_forgotten() {
        let source = MacSource::default();
        let failed: Result<(), GoogleError> = Err(GoogleError::Network("offline".into()));
        let january = ProblemScope::Calendar {
            id: "team".into(),
            month_starts_at: 1,
        };
        source.note_result("me@x", january, Some("Team"), &failed);
        source.forget_problems_for_months_except(&BTreeSet::from([1]));
        assert_eq!(source.problems().len(), 1);
        source.forget_problems_for_months_except(&BTreeSet::from([2]));
        assert!(source.problems().is_empty());
    }
}
