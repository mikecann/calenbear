//! Google's Calendar API over HTTPS: tokens, the calendar list, events and
//! answering invites. Errors say what went wrong, never what an event holds.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::tokens::ClientFile;

const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CALENDAR: &str = "https://www.googleapis.com/calendar/v3";
/// Gives up on a call after this; the next read tries again.
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
/// Refreshes a little before Google's expiry, so a call never starts with a
/// token about to lapse.
const EXPIRY_MARGIN: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub enum GoogleError {
    /// No answer from Google: offline, or it timed out.
    Network(String),
    /// Google said no: the status and its own short reason.
    Refused { status: u16, reason: String },
    /// The sign-in was revoked or expired: sign in again.
    SignedOut,
    /// An id from another account was given to this one.
    NotThisAccount,
    /// The event changed in Google after it was read, so a change made to
    /// what was read would undo someone else's.
    ChangedSince,
    /// The answer wasn't what Google documents.
    BadAnswer(String),
}

impl std::fmt::Display for GoogleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GoogleError::Network(e) => write!(f, "couldn't reach Google: {e}"),
            GoogleError::Refused { status, reason } => {
                write!(f, "Google refused ({status}): {reason}")
            }
            GoogleError::SignedOut => write!(f, "signed out of Google: sign in again"),
            GoogleError::NotThisAccount => write!(f, "that's another account's"),
            GoogleError::ChangedSince => {
                write!(f, "it changed in Google since you opened it: open it again")
            }
            GoogleError::BadAnswer(e) => write!(f, "couldn't read Google's answer: {e}"),
        }
    }
}

/// How you answer an invite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Maybe,
    No,
}

impl Answer {
    fn as_google(self) -> &'static str {
        match self {
            Answer::Yes => "accepted",
            Answer::Maybe => "tentative",
            Answer::No => "declined",
        }
    }
}

pub(crate) struct Tokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    #[serde(default)]
    expires_in: u64,
    refresh_token: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(CALL_TIMEOUT).build()
}

/// A failed call as a `GoogleError`, keeping only Google's short reason.
fn to_error(error: ureq::Error) -> GoogleError {
    match error {
        ureq::Error::Status(status, response) => {
            let body: Value = response.into_json().unwrap_or(Value::Null);
            let reason = body["error"]["message"]
                .as_str()
                .or_else(|| body["error_description"].as_str())
                .or_else(|| body["error"].as_str())
                .unwrap_or("no reason given")
                .to_string();
            if body["error"].as_str() == Some("invalid_grant") {
                return GoogleError::SignedOut;
            }
            if status == 412 {
                return GoogleError::ChangedSince;
            }
            GoogleError::Refused { status, reason }
        }
        ureq::Error::Transport(transport) => GoogleError::Network(transport.to_string()),
    }
}

fn post_token(form: &[(&str, &str)]) -> Result<Tokens, GoogleError> {
    let answer: TokenAnswer = agent()
        .post(TOKEN)
        .send_form(form)
        .map_err(to_error)?
        .into_json()
        .map_err(|e| GoogleError::BadAnswer(e.to_string()))?;
    Ok(Tokens {
        access_token: answer.access_token,
        expires_in: answer.expires_in,
        refresh_token: answer.refresh_token,
    })
}

pub(crate) fn exchange_code(
    client: &ClientFile,
    code: &str,
    redirect: &str,
    verifier: &str,
) -> Result<Tokens, GoogleError> {
    post_token(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("client_id", &client.client_id),
        ("client_secret", &client.client_secret),
        ("redirect_uri", redirect),
        ("code_verifier", verifier),
    ])
}

/// The account's address: its primary calendar's id is the address, which
/// saves asking for the email scope.
pub(crate) fn read_primary_calendar_id(access_token: &str) -> Result<String, GoogleError> {
    let answer: Value = get(access_token, &format!("{CALENDAR}/calendars/primary"), &[])?;
    answer["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| GoogleError::BadAnswer("no primary calendar".into()))
}

fn get(access_token: &str, url: &str, query: &[(&str, &str)]) -> Result<Value, GoogleError> {
    let mut request = agent()
        .get(url)
        .set("Authorization", &format!("Bearer {access_token}"));
    for (key, value) in query {
        request = request.query(key, value);
    }
    request
        .call()
        .map_err(to_error)?
        .into_json()
        .map_err(|e| GoogleError::BadAnswer(e.to_string()))
}

/// Path segments are percent-encoded: calendar ids hold `@` and `#`.
fn segment(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// One account's tokens: the refresh token from the keychain, and an access
/// token got from it when needed and kept until it nearly expires.
pub(crate) struct Session {
    client: ClientFile,
    refresh_token: String,
    access: Mutex<Option<(String, Instant)>>,
}

impl Session {
    pub fn new(client: ClientFile, refresh_token: String) -> Self {
        Self {
            client,
            refresh_token,
            access: Mutex::new(None),
        }
    }

    fn access_token(&self) -> Result<String, GoogleError> {
        let mut access = self
            .access
            .lock()
            .map_err(|_| GoogleError::BadAnswer("token lock poisoned".into()))?;
        if let Some((token, until)) = access.as_ref() {
            if Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let tokens = post_token(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &self.refresh_token),
            ("client_id", &self.client.client_id),
            ("client_secret", &self.client.client_secret),
        ])?;
        let lasts = Duration::from_secs(tokens.expires_in.max(60)).saturating_sub(EXPIRY_MARGIN);
        *access = Some((tokens.access_token.clone(), Instant::now() + lasts));
        Ok(tokens.access_token)
    }

    /// Every page of a list call's `items`.
    fn list_all(&self, url: &str, query: &[(&str, &str)]) -> Result<Vec<Value>, GoogleError> {
        let token = self.access_token()?;
        let mut items = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = query.to_vec();
            if let Some(page) = &page {
                query.push(("pageToken", page));
            }
            let mut answer = get(&token, url, &query)?;
            if let Value::Array(found) = answer["items"].take() {
                items.extend(found);
            }
            match answer["nextPageToken"].as_str() {
                Some(next) => page = Some(next.to_string()),
                None => return Ok(items),
            }
        }
    }

    pub fn list_calendars(&self) -> Result<Vec<Value>, GoogleError> {
        self.list_all(
            &format!("{CALENDAR}/users/me/calendarList"),
            &[("maxResults", "250")],
        )
    }

    /// Each occurrence on its own (Google works out repeats), in
    /// `[starts_at, ends_at)`.
    pub fn list_events(
        &self,
        calendar_id: &str,
        starts_at: i64,
        ends_at: i64,
    ) -> Result<Vec<Value>, GoogleError> {
        let (from, to) = (rfc3339(starts_at)?, rfc3339(ends_at)?);
        self.list_all(
            &format!("{CALENDAR}/calendars/{}/events", segment(calendar_id)),
            &[
                ("timeMin", &from),
                ("timeMax", &to),
                ("singleEvents", "true"),
                ("maxResults", "2500"),
            ],
        )
    }

    /// Sets your answer on the invite and tells the organizer. Sends the
    /// whole guest list back with only your answer changed, and only if the
    /// event hasn't changed since it was read (its etag). `false` when this
    /// copy isn't one you're invited to (the organizer's own, a shared
    /// calendar's), so there's nothing to answer in it.
    pub fn answer(
        &self,
        calendar_id: &str,
        event_id: &str,
        answer: Answer,
    ) -> Result<bool, GoogleError> {
        let token = self.access_token()?;
        let url = event_url(calendar_id, event_id);
        let event = get(&token, &url, &[])?;
        let etag = event["etag"].as_str().unwrap_or("").to_string();
        let mut attendees = event["attendees"].as_array().cloned().unwrap_or_default();
        let Some(me) = attendees
            .iter_mut()
            .find(|a| a["self"].as_bool() == Some(true) && a["organizer"].as_bool() != Some(true))
        else {
            return Ok(false);
        };
        me["responseStatus"] = Value::from(answer.as_google());
        // With a guest list too long for Google to send, it takes your own
        // entry alone.
        if event["attendeesOmitted"].as_bool() == Some(true) {
            let mine = me.clone();
            attendees = vec![mine];
        }
        let mut request = agent()
            .request("PATCH", &url)
            .set("Authorization", &format!("Bearer {token}"))
            .query("sendUpdates", "all");
        if !etag.is_empty() {
            request = request.set("If-Match", &etag);
        }
        request
            .send_json(serde_json::json!({ "attendees": attendees }))
            .map_err(to_error)?;
        Ok(true)
    }

    pub fn get_event(&self, calendar_id: &str, event_id: &str) -> Result<Value, GoogleError> {
        get(
            &self.access_token()?,
            &event_url(calendar_id, event_id),
            &[],
        )
    }

    /// Changes the fields in `changes`, only if the event is still as it
    /// was read (`etag`), and emails the guests about it when `tell_guests`.
    pub fn patch_event(
        &self,
        calendar_id: &str,
        event_id: &str,
        etag: &str,
        changes: &Value,
        tell_guests: bool,
    ) -> Result<(), GoogleError> {
        let token = self.access_token()?;
        let mut request = agent()
            .request("PATCH", &event_url(calendar_id, event_id))
            .set("Authorization", &format!("Bearer {token}"))
            .query("sendUpdates", if tell_guests { "all" } else { "none" });
        if !etag.is_empty() {
            request = request.set("If-Match", etag);
        }
        request.send_json(changes).map_err(to_error)?;
        Ok(())
    }
}

fn event_url(calendar_id: &str, event_id: &str) -> String {
    format!(
        "{CALENDAR}/calendars/{}/events/{}",
        segment(calendar_id),
        segment(event_id)
    )
}

pub(crate) fn rfc3339(unix: i64) -> Result<String, GoogleError> {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .ok_or_else(|| GoogleError::BadAnswer(format!("no such time: {unix}")))
}
