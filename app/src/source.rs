//! Where the calendars come from. On the Mac: your Google accounts straight
//! from Google (so you can answer invites), and everything else (iCloud,
//! subscriptions, Birthdays) from the Mac's calendar store, with the store's
//! copies of the Google accounts left out. Or made-up demo data
//! (`CALENBEAR_DEMO=1`) for screenshots and checks, so nobody but you ever
//! sees your real events, agents included.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

use calenbear_core::{CalendarEvent, CalendarInfo, EventDraft};
use calenbear_google::{Answer, ClientFile, EditableEvent, GoogleAccount, GoogleError};

use crate::demo;
use crate::settings::find_settings_folder;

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

#[derive(Default)]
pub struct MacSource {
    accounts: Mutex<Vec<Arc<GoogleAccount>>>,
    /// Each account's calendars as last read, for reading their events.
    google_calendars: Mutex<BTreeMap<String, Vec<CalendarInfo>>>,
    /// What last went wrong with each account, cleared when it works again.
    problems: Mutex<BTreeMap<String, String>>,
}

/// Where the Google sign-in's OAuth client lives (see `ClientFile`).
pub fn client_file_path() -> Option<std::path::PathBuf> {
    Some(find_settings_folder()?.join("google-client.json"))
}

/// The OAuth clients to sign in with: one per Google Cloud project
/// (personal, and Convex's, whose Workspace only takes its own apps).
pub fn load_clients() -> Vec<ClientFile> {
    client_file_path()
        .map(|path| ClientFile::load_all(&path))
        .unwrap_or_default()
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

    pub fn list_calendars(&self) -> Result<CalendarRead, String> {
        match self {
            Source::Mac(mac) => mac.list_calendars(),
            Source::Demo => Ok(CalendarRead {
                calendars: demo::list_demo_calendars(),
                took_over: Vec::new(),
            }),
        }
    }

    /// Events in `[starts_at, ends_at)`. Google calendars in `hidden` aren't
    /// asked for.
    pub fn list_events(
        &self,
        starts_at: i64,
        ends_at: i64,
        hidden: &BTreeSet<String>,
    ) -> Result<Vec<CalendarEvent>, String> {
        match self {
            Source::Mac(mac) => mac.list_events(starts_at, ends_at, hidden),
            Source::Demo => Ok(demo::list_demo_events(starts_at, ends_at)),
        }
    }
}

impl MacSource {
    /// Loads these accounts' sign-ins from the keychain, replacing any
    /// signed in before.
    pub fn sign_in_accounts(&self, emails: &[String]) {
        let clients = load_clients();
        let loaded: Vec<Arc<GoogleAccount>> = emails
            .iter()
            .filter_map(|email| GoogleAccount::load(&clients, email))
            .map(Arc::new)
            .collect();
        if let Ok(mut accounts) = self.accounts.lock() {
            *accounts = loaded;
        }
        if let Ok(mut calendars) = self.google_calendars.lock() {
            calendars.retain(|email, _| emails.contains(email));
        }
    }

    fn accounts(&self) -> Vec<Arc<GoogleAccount>> {
        self.accounts.lock().map(|a| a.clone()).unwrap_or_default()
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
            .filter(|c| groups.contains_key(&c.account))
            .map(|c| {
                // Named after the address it is, for matching by title.
                let mut c = c.clone();
                c.account = groups[&c.account].clone();
                c
            })
            .collect()
    }

    pub fn problems(&self) -> Vec<(String, String)> {
        self.problems
            .lock()
            .map(|p| p.iter().map(|(a, b)| (a.clone(), b.clone())).collect())
            .unwrap_or_default()
    }

    fn note_result<T>(&self, email: &str, result: &Result<T, GoogleError>) {
        if let Ok(mut problems) = self.problems.lock() {
            match result {
                Ok(_) => problems.remove(email),
                Err(error) => problems.insert(email.to_string(), error.to_string()),
            };
        }
    }

    fn list_calendars(&self) -> Result<CalendarRead, String> {
        let mac = calenbear_eventkit::list_calendars().map_err(|e| e.to_string())?;
        let accounts = self.accounts();
        let read: Vec<(String, Result<Vec<CalendarInfo>, _>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = accounts
                .iter()
                .map(|account| {
                    scope.spawn(move || (account.email.clone(), account.list_calendars()))
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut google = Vec::new();
        for (email, result) in read {
            self.note_result(&email, &result);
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
    ) -> Result<Vec<CalendarEvent>, String> {
        let mut events =
            calenbear_eventkit::list_events(starts_at, ends_at).map_err(|e| e.to_string())?;
        if !self.accounts().is_empty() {
            let mac = calenbear_eventkit::list_calendars().map_err(|e| e.to_string())?;
            let replaced: HashSet<String> =
                self.list_replaced(&mac).into_iter().map(|c| c.id).collect();
            events.retain(|e| !replaced.contains(&e.calendar_id));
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
        let read: Vec<(String, Result<Vec<CalendarEvent>, _>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .iter()
                .map(|(account, calendar)| {
                    scope.spawn(move || {
                        (
                            account.email.clone(),
                            account.list_events(calendar, starts_at, ends_at),
                        )
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        let mut failed = Vec::new();
        for (email, result) in read {
            self.note_result(&email, &result);
            match result {
                Ok(found) => events.extend(found),
                // One calendar Google won't list (a free/busy-only share)
                // is that calendar's problem; no answer at all is the month's.
                Err(error @ (GoogleError::Network(_) | GoogleError::SignedOut)) => {
                    failed.push(format!("{email}: {error}"))
                }
                Err(_) => {}
            }
        }
        // Half a month is worse than the month as it was: keep it.
        if let Some(first) = failed.first() {
            return Err(first.clone());
        }
        Ok(events)
    }

    /// Answers the invite as you in every copy from a Google account
    /// (`copy_ids` from `MergedEvent`). Returns how many were answered.
    pub fn answer(&self, copy_ids: &[String], answer: Answer) -> Result<usize, String> {
        let mut answered = 0;
        for account in self.accounts() {
            for id in copy_ids
                .iter()
                .filter(|id| calenbear_google::is_from_account(&account.email, id))
            {
                if account.answer(id, answer).map_err(|e| e.to_string())? {
                    answered += 1;
                }
            }
        }
        if answered == 0 {
            return Err("none of its copies is an invite to you".into());
        }
        Ok(answered)
    }

    fn account_of(&self, copy_id: &str) -> Result<Arc<GoogleAccount>, String> {
        self.accounts()
            .into_iter()
            .find(|account| calenbear_google::is_from_account(&account.email, copy_id))
            .ok_or_else(|| "its Google account isn't signed in".to_string())
    }

    /// The copy `copy_id` as it is in Google now, for the edit form.
    pub fn read_for_editing(&self, copy_id: &str) -> Result<EditableEvent, String> {
        self.account_of(copy_id)?
            .read_for_editing(copy_id)
            .map_err(|e| e.to_string())
    }

    /// Saves the form's changes to the copy `copy_id`.
    pub fn save_edit(
        &self,
        copy_id: &str,
        was: &EditableEvent,
        now: &EventDraft,
    ) -> Result<(), String> {
        self.account_of(copy_id)?
            .save_edit(copy_id, was, now)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// Which of the Mac store's accounts (by its name for them) is which Google
/// account. The Mac may name a Google account "Google" rather than its
/// address, so an account is matched by its calendars: the one whose
/// calendar titles are mostly that Google account's, or failing titles,
/// one named after the address.
pub fn find_google_groups(
    mac: &[CalendarInfo],
    google: &BTreeMap<String, Vec<CalendarInfo>>,
) -> BTreeMap<String, String> {
    let mut labels: BTreeMap<&str, Vec<&CalendarInfo>> = BTreeMap::new();
    for calendar in mac {
        labels
            .entry(calendar.account.as_str())
            .or_default()
            .push(calendar);
    }
    let mut found = BTreeMap::new();
    for (email, calendars) in google {
        let titles: HashSet<&str> = calendars.iter().map(|c| c.title.as_str()).collect();
        let best = labels
            .iter()
            .filter(|(label, _)| !found.contains_key(**label))
            .map(|(label, group)| {
                let matched = group
                    .iter()
                    .filter(|c| titles.contains(c.title.as_str()))
                    .count();
                let named = label.eq_ignore_ascii_case(email);
                (label, matched, group.len(), named)
            })
            .filter(|(_, matched, size, named)| *named || *matched * 2 > *size)
            .max_by_key(|(_, matched, _, named)| (*named, *matched));
        if let Some((label, ..)) = best {
            found.insert(label.to_string(), email.clone());
        }
    }
    found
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
        }
    }

    #[test]
    fn a_google_account_the_mac_calls_google_is_found_by_its_calendars() {
        let mac = [
            calendar("a", "mike cann", "Google"),
            calendar("b", "Family", "Google"),
            calendar("c", "Holidays", "Google"),
            calendar("d", "Family", "iCloud"),
            calendar("e", "Home", "iCloud"),
            calendar("f", "Calendar", "me@work.example"),
        ];
        let google = BTreeMap::from([(
            "me@home.example".to_string(),
            vec![
                calendar("g1", "mike cann", "me@home.example"),
                calendar("g2", "Family", "me@home.example"),
                calendar("g3", "Holidays", "me@home.example"),
                calendar("g4", "Someone else", "me@home.example"),
            ],
        )]);
        let groups = find_google_groups(&mac, &google);
        assert_eq!(
            groups,
            BTreeMap::from([("Google".to_string(), "me@home.example".to_string())])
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
}
