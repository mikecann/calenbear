//! Google Calendar, talked to directly: signing in to each Google account,
//! reading its calendars and events, answering invites and changing your
//! own events. This is the only
//! network code in Calenbear, and it only talks to Google's sign-in and
//! Calendar servers: events go from Google to this process and nowhere else.
//!
//! Everything here blocks: call it off the main thread.

mod api;
mod convert;
mod edit;
mod oauth;
mod tokens;

pub use api::{Answer, GoogleError};
pub use edit::{EditableEvent, UNLISTED_GUESTS};
pub use oauth::{start_sign_in, PendingSignIn};
pub use tokens::{forget_account, ClientFile, ClientFileProblem};

use calenbear_core::{CalendarEvent, CalendarInfo, EventDraft};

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
    /// invited in this copy, or it's on a calendar other than your own (a
    /// colleague's, where the entry changed would be theirs).
    pub fn answer(&self, event_id: &str, answer: Answer) -> Result<bool, GoogleError> {
        let (calendar, event) =
            convert::google_event_id(&self.email, event_id).ok_or(GoogleError::NotThisAccount)?;
        if !convert::is_primary_calendar(&self.email, &calendar) {
            return Ok(false);
        }
        self.session.answer(&calendar, &event, &self.email, answer)
    }

    /// The OAuth client it signed in with (`ClientFile::client_id`).
    pub fn client_id(&self) -> &str {
        self.session.client_id()
    }

    /// The event `event_id` (one of this account's) as it is in Google now,
    /// for the edit form.
    pub fn read_for_editing(&self, event_id: &str) -> Result<EditableEvent, GoogleError> {
        let (calendar, event) =
            convert::google_event_id(&self.email, event_id).ok_or(GoogleError::NotThisAccount)?;
        let read = self.session.get_event(&calendar, &event)?;
        // As they are now: its organizer, or your role on the calendar, may
        // have changed since it was listed.
        let owned =
            convert::to_calendar_info(&self.email, &self.session.get_calendar(&calendar)?).owned;
        if !convert::is_yours_to_edit(&self.email, &calendar, owned, &read) {
            return Err(GoogleError::NotYours);
        }
        edit::to_editable(&read, &self.email)
            .ok_or_else(|| GoogleError::BadAnswer("no start, end or version".into()))
    }

    /// Saves what `now` changes from `was` (as `read_for_editing` gave it),
    /// emailing any guests. Fails if the event changed in Google since.
    /// `false` when nothing changed.
    pub fn save_edit(
        &self,
        event_id: &str,
        was: &EditableEvent,
        now: &EventDraft,
    ) -> Result<bool, GoogleError> {
        let (calendar, event) =
            convert::google_event_id(&self.email, event_id).ok_or(GoogleError::NotThisAccount)?;
        let Some(changes) = edit::to_changes(was, now, &chrono::Local) else {
            return Ok(false);
        };
        self.session
            .patch_event(&calendar, &event, was.etag(), &changes, was.has_guests())?;
        Ok(true)
    }

    /// Adds an event called `title` to `calendar` (one of this account's),
    /// with nobody invited.
    pub fn create_event(
        &self,
        calendar: &CalendarInfo,
        title: &str,
        starts_at: i64,
        ends_at: i64,
    ) -> Result<CreatedEvent, GoogleError> {
        let google_id = convert::google_calendar_id(&self.email, &calendar.id)
            .ok_or(GoogleError::NotThisAccount)?;
        let made = self
            .session
            .insert_event(google_id, &edit::to_new_event(title, starts_at, ends_at)?)?;
        let event = convert::to_calendar_event(&self.email, calendar, &made)
            .ok_or_else(|| GoogleError::BadAnswer("no start or end".into()))?;
        Ok(CreatedEvent {
            event,
            etag: made["etag"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Takes back an event `create_event` just made. Fails if it has been
    /// changed since: it's more than what was made here by then.
    pub fn delete_created(&self, created: &CreatedEvent) -> Result<(), GoogleError> {
        let (calendar, event) = convert::google_event_id(&self.email, &created.event.id)
            .ok_or(GoogleError::NotThisAccount)?;
        self.session.delete_event(&calendar, &event, &created.etag)
    }
}

/// An event made here, and Google's version of it as made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedEvent {
    pub event: CalendarEvent,
    etag: String,
}

impl CreatedEvent {
    /// The same event as Google has it now, as `read`, so it can be deleted
    /// though it's changed since it was made.
    pub fn as_read(self, read: &EditableEvent) -> Self {
        Self {
            etag: read.etag.clone(),
            ..self
        }
    }
}

/// Whether a calendar or event id is one of this account's.
pub fn is_from_account(email: &str, id: &str) -> bool {
    convert::is_from_account(email, id)
}
