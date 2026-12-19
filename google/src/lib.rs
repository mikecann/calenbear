//! Google Calendar, talked to directly: signing in to each Google account,
//! reading its calendars and events, and answering invites. This is the only
//! network code in Calenbear, and it only talks to Google's sign-in and
//! Calendar servers: events go from Google to this process and nowhere else.
//!
//! Everything here blocks: call it off the main thread.

mod api;
mod convert;
mod oauth;
mod tokens;

pub use api::{Answer, GoogleError};
pub use oauth::{start_sign_in, PendingSignIn};
pub use tokens::{forget_account, ClientFile};

use calenbear_core::{CalendarEvent, CalendarInfo};

/// A signed-in Google account: its address, and what's needed to get a
/// fresh access token for it.
pub struct GoogleAccount {
    pub email: String,
    session: api::Session,
}

impl GoogleAccount {
    /// The account as signed in before, from the keychain, with the client
    /// (of `clients`) it signed in with. `None` when it isn't there (signed
    /// out, another Mac, or its client's gone).
    pub fn load(clients: &[ClientFile], email: &str) -> Option<Self> {
        let saved = tokens::read_sign_in(email)?;
        let client = match saved.client_id.as_str() {
            "" => clients.first()?,
            id => clients.iter().find(|c| c.client_id == id)?,
        };
        Some(Self {
            email: email.to_string(),
            session: api::Session::new(client.clone(), saved.refresh_token),
        })
    }

    /// The account's calendars, each id prefixed so it can't clash with
    /// another account's or the Mac's.
    pub fn list_calendars(&self) -> Result<Vec<CalendarInfo>, GoogleError> {
        let listed = self.session.list_calendars()?;
        Ok(listed
            .iter()
            .map(|calendar| convert::to_calendar_info(&self.email, calendar))
            .collect())
    }

    /// Every occurrence overlapping `[starts_at, ends_at)` in `calendar`, one
    /// of this account's (`CalendarInfo::id` from `list_calendars`).
    pub fn list_events(
        &self,
        calendar: &CalendarInfo,
        starts_at: i64,
        ends_at: i64,
    ) -> Result<Vec<CalendarEvent>, GoogleError> {
        let google_id = convert::google_calendar_id(&self.email, &calendar.id)
            .ok_or(GoogleError::NotThisAccount)?;
        let listed = self.session.list_events(google_id, starts_at, ends_at)?;
        Ok(listed
            .iter()
            .filter_map(|event| convert::to_calendar_event(&self.email, calendar, event))
            .collect())
    }

    /// For checks: each occurrence's start and Google's kind for it
    /// ("default", "outOfOffice", "focusTime", "birthday", ...), nothing else.
    pub fn list_event_kinds(
        &self,
        calendar: &CalendarInfo,
        starts_at: i64,
        ends_at: i64,
    ) -> Result<Vec<(i64, String)>, GoogleError> {
        let google_id = convert::google_calendar_id(&self.email, &calendar.id)
            .ok_or(GoogleError::NotThisAccount)?;
        let listed = self.session.list_events(google_id, starts_at, ends_at)?;
        Ok(listed
            .iter()
            .filter_map(|event| {
                let converted = convert::to_calendar_event(&self.email, calendar, event)?;
                let kind = event["eventType"].as_str().unwrap_or("default").to_string();
                Some((converted.starts_at, kind))
            })
            .collect())
    }

    /// Answers the invite `event_id` (a `CalendarEvent::id` from this
    /// account) as you, and tells the organizer. `false` when you aren't
    /// invited in this copy.
    pub fn answer(&self, event_id: &str, answer: Answer) -> Result<bool, GoogleError> {
        let (calendar, event) =
            convert::google_event_id(&self.email, event_id).ok_or(GoogleError::NotThisAccount)?;
        self.session.answer(&calendar, &event, answer)
    }
}

/// Whether a calendar or event id is one of this account's.
pub fn is_from_account(email: &str, id: &str) -> bool {
    convert::is_from_account(email, id)
}
