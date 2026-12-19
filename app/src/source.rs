//! Where the calendars come from. On the Mac: your Google accounts straight
//! from Google (so you can answer invites), and everything else (iCloud,
//! subscriptions, Birthdays) from the Mac's calendar store, with the store's
//! copies of the Google accounts left out. Or made-up demo data
//! (`CALENBEAR_DEMO=1`) for screenshots and checks, so nobody but you ever
//! sees your real events, agents included.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

use calenbear_core::{CalendarEvent, CalendarInfo};
use calenbear_google::{Answer, ClientFile, GoogleAccount, GoogleError};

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

pub fn load_client() -> Option<ClientFile> {
    ClientFile::load(&client_file_path()?)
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
        let Some(client) = load_client() else { return };
        let loaded: Vec<Arc<GoogleAccount>> = emails
            .iter()
            .filter_map(|email| GoogleAccount::load(&client, email))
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

    /// The addresses of the accounts read from Google, lowercased.
    fn google_emails(&self) -> HashSet<String> {
        self.accounts()
            .iter()
            .map(|a| a.email.to_lowercase())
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
        let google_emails = self.google_emails();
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
        let (replaced, kept): (Vec<CalendarInfo>, Vec<CalendarInfo>) = mac
            .into_iter()
            .partition(|c| google_emails.contains(&c.account.to_lowercase()));
        let took_over = google
            .iter()
            .filter_map(|new| {
                let old = replaced.iter().find(|old| {
                    old.account.eq_ignore_ascii_case(&new.account) && old.title == new.title
                })?;
                Some((old.id.clone(), new.id.clone()))
            })
            .collect();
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
        let google_emails = self.google_emails();
        let mut events =
            calenbear_eventkit::list_events(starts_at, ends_at).map_err(|e| e.to_string())?;
        if !google_emails.is_empty() {
            let replaced: HashSet<String> = calenbear_eventkit::list_calendars()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|c| google_emails.contains(&c.account.to_lowercase()))
                .map(|c| c.id)
                .collect();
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
                account.answer(id, answer).map_err(|e| e.to_string())?;
                answered += 1;
            }
        }
        Ok(answered)
    }
}
