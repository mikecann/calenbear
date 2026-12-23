//! Google's Calendar API over HTTPS: tokens, the calendar list, events and
//! answering invites. Errors say what went wrong, never what an event holds.

use std::sync::Mutex;
use std::time::{Duration, SystemTime};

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
    /// Google said no: the status and its reason code ("rateLimitExceeded"),
    /// never its free-text message, which can quote what was sent.
    Refused { status: u16, reason: String },
    /// The sign-in was revoked or expired: sign in again.
    SignedOut,
    /// An id from another account was given to this one.
    NotThisAccount,
    /// The event changed in Google after it was read, so a change made to
    /// what was read would undo someone else's.
    ChangedSince,
    /// It isn't yours to change (any more): someone else organises it, or
    /// it's on a colleague's calendar.
    NotYours,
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
            GoogleError::NotYours => write!(f, "it isn't yours to change"),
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
    /// Back to not answered, to undo an answer.
    NotYet,
}

impl Answer {
    fn as_google(self) -> &'static str {
        match self {
            Answer::Yes => "accepted",
            Answer::Maybe => "tentative",
            Answer::No => "declined",
            Answer::NotYet => "needsAction",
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

/// One connection pool for a session's calls (or a one-off's).
fn create_agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(CALL_TIMEOUT).build()
}

/// A failed call as a `GoogleError`, keeping only Google's reason code.
fn to_error(error: ureq::Error) -> GoogleError {
    match error {
        ureq::Error::Status(status, response) => {
            let body: Value = response.into_json().unwrap_or(Value::Null);
            to_refusal(status, &body)
        }
        // Not the whole error: it names the URL, and so the calendar.
        ureq::Error::Transport(transport) => GoogleError::Network(match transport.message() {
            Some(message) => format!("{}: {message}", transport.kind()),
            None => transport.kind().to_string(),
        }),
    }
}

/// Google's error body as a `GoogleError`: the Calendar API's reason code
/// (`error.errors[0].reason`, or `error.status`), or OAuth's error code.
fn to_refusal(status: u16, body: &Value) -> GoogleError {
    if body["error"].as_str() == Some("invalid_grant") {
        return GoogleError::SignedOut;
    }
    if status == 412 {
        return GoogleError::ChangedSince;
    }
    let reason = body["error"]["errors"][0]["reason"]
        .as_str()
        .or_else(|| body["error"]["status"].as_str())
        .or_else(|| body["error"].as_str())
        .unwrap_or("no reason given")
        .to_string();
    GoogleError::Refused { status, reason }
}

fn post_token(agent: &ureq::Agent, form: &[(&str, &str)]) -> Result<Tokens, GoogleError> {
    let answer: TokenAnswer = agent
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
    post_token(
        &create_agent(),
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ],
    )
}

/// The account's address: its primary calendar's id is the address, which
/// saves asking for the email scope.
pub(crate) fn read_primary_calendar_id(access_token: &str) -> Result<String, GoogleError> {
    let answer: Value = get(
        &create_agent(),
        access_token,
        &format!("{CALENDAR}/calendars/primary"),
        &[],
    )?;
    answer["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| GoogleError::BadAnswer("no primary calendar".into()))
}

fn get(
    agent: &ureq::Agent,
    access_token: &str,
    url: &str,
    query: &[(&str, &str)],
) -> Result<Value, GoogleError> {
    let mut request = agent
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

/// Where a session's access token is up to.
enum Access {
    /// None got yet, or the last one was refused.
    None,
    /// Good until `expires_at`, by the wall clock: a monotonic clock stops
    /// while the Mac sleeps, so a token would look fresh for an hour after
    /// waking while Google refuses it.
    Valid {
        token: String,
        expires_at: SystemTime,
    },
    /// Google refused the refresh token: the account has to sign in again.
    /// Kept so every call doesn't ask again.
    SignedOut,
}

/// One account's tokens: the refresh token from the keychain, and an access
/// token got from it when needed and kept until it nearly expires. One
/// connection pool for all its calls.
pub(crate) struct Session {
    client: ClientFile,
    refresh_token: String,
    agent: ureq::Agent,
    access: Mutex<Access>,
}

impl Session {
    pub fn new(client: ClientFile, refresh_token: String) -> Self {
        Self {
            client,
            refresh_token,
            agent: create_agent(),
            access: Mutex::new(Access::None),
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client.client_id
    }

    fn access_token(&self) -> Result<String, GoogleError> {
        let mut access = self
            .access
            .lock()
            .map_err(|_| GoogleError::BadAnswer("token lock poisoned".into()))?;
        match &*access {
            Access::Valid { token, expires_at } if SystemTime::now() < *expires_at => {
                return Ok(token.clone())
            }
            Access::SignedOut => return Err(GoogleError::SignedOut),
            Access::Valid { .. } | Access::None => {}
        }
        let tokens = match post_token(
            &self.agent,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &self.refresh_token),
                ("client_id", &self.client.client_id),
                ("client_secret", &self.client.client_secret),
            ],
        ) {
            Ok(tokens) => tokens,
            Err(GoogleError::SignedOut) => {
                *access = Access::SignedOut;
                return Err(GoogleError::SignedOut);
            }
            Err(error) => return Err(error),
        };
        let lasts = Duration::from_secs(tokens.expires_in.max(60)).saturating_sub(EXPIRY_MARGIN);
        *access = Access::Valid {
            token: tokens.access_token.clone(),
            expires_at: SystemTime::now() + lasts,
        };
        Ok(tokens.access_token)
    }

    /// Forgets `token` if it's still the one kept, so the next call gets
    /// another.
    fn drop_access_token(&self, token: &str) {
        if let Ok(mut access) = self.access.lock() {
            if matches!(&*access, Access::Valid { token: kept, .. } if kept == token) {
                *access = Access::None;
            }
        }
    }

    /// Runs `call` with an access token. When Google says the token's no
    /// good (401: revoked, or expired early), gets a fresh one and tries
    /// once more.
    fn with_token<T>(
        &self,
        call: impl Fn(&str) -> Result<T, GoogleError>,
    ) -> Result<T, GoogleError> {
        let token = self.access_token()?;
        match call(&token) {
            Err(GoogleError::Refused { status: 401, .. }) => {
                self.drop_access_token(&token);
                call(&self.access_token()?)
            }
            result => result,
        }
    }

    /// Every page of a list call's `items`.
    fn list_all(&self, url: &str, query: &[(&str, &str)]) -> Result<Vec<Value>, GoogleError> {
        self.with_token(|token| {
            let mut items = Vec::new();
            let mut page: Option<String> = None;
            loop {
                let mut query = query.to_vec();
                if let Some(page) = &page {
                    query.push(("pageToken", page));
                }
                let mut answer = get(&self.agent, token, url, &query)?;
                if let Value::Array(found) = answer["items"].take() {
                    items.extend(found);
                }
                match answer["nextPageToken"].as_str() {
                    Some(next) => page = Some(next.to_string()),
                    None => return Ok(items),
                }
            }
        })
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

    /// Sets `email`'s answer on the invite and tells the organizer, only if
    /// the event hasn't changed since it was read (its etag). `false` when
    /// `email` isn't a guest in this copy, or organised it, so there's
    /// nothing to answer.
    pub fn answer(
        &self,
        calendar_id: &str,
        event_id: &str,
        email: &str,
        answer: Answer,
    ) -> Result<bool, GoogleError> {
        let url = event_url(calendar_id, event_id);
        self.with_token(|token| {
            let event = get(&self.agent, token, &url, &[])?;
            let own_calendar = crate::convert::is_primary_calendar(email, calendar_id);
            let Some(body) = build_answer(&event, email, own_calendar, answer) else {
                return Ok(false);
            };
            let etag = event["etag"].as_str().unwrap_or("");
            let mut request = self
                .agent
                .request("PATCH", &url)
                .set("Authorization", &format!("Bearer {token}"))
                .query("sendUpdates", "all");
            if !etag.is_empty() {
                request = request.set("If-Match", etag);
            }
            request.send_json(body).map_err(to_error)?;
            Ok(true)
        })
    }

    /// The account's entry for one calendar in its list (with its
    /// `accessRole`).
    pub fn get_calendar(&self, calendar_id: &str) -> Result<Value, GoogleError> {
        let url = format!("{CALENDAR}/users/me/calendarList/{}", segment(calendar_id));
        self.with_token(|token| get(&self.agent, token, &url, &[]))
    }

    pub fn get_event(&self, calendar_id: &str, event_id: &str) -> Result<Value, GoogleError> {
        let url = event_url(calendar_id, event_id);
        self.with_token(|token| get(&self.agent, token, &url, &[]))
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
        // Without it Google would take the change whatever's there now.
        if etag.is_empty() {
            return Err(GoogleError::BadAnswer("no version".into()));
        }
        let url = event_url(calendar_id, event_id);
        self.with_token(|token| {
            self.agent
                .request("PATCH", &url)
                .set("Authorization", &format!("Bearer {token}"))
                .set("If-Match", etag)
                .query("sendUpdates", if tell_guests { "all" } else { "none" })
                .send_json(changes)
                .map_err(to_error)?;
            Ok(())
        })
    }

    /// Adds an event with no guests, returning it as Google made it.
    pub fn insert_event(&self, calendar_id: &str, event: &Value) -> Result<Value, GoogleError> {
        let url = format!("{CALENDAR}/calendars/{}/events", segment(calendar_id));
        self.with_token(|token| {
            self.agent
                .request("POST", &url)
                .set("Authorization", &format!("Bearer {token}"))
                .query("sendUpdates", "none")
                .send_json(event)
                .map_err(to_error)?
                .into_json()
                .map_err(|e| GoogleError::BadAnswer(e.to_string()))
        })
    }

    /// Deletes an event, only if it's still as it was made (`etag`).
    pub fn delete_event(
        &self,
        calendar_id: &str,
        event_id: &str,
        etag: &str,
    ) -> Result<(), GoogleError> {
        // Without it Google would take the change whatever's there now.
        if etag.is_empty() {
            return Err(GoogleError::BadAnswer("no version".into()));
        }
        let url = event_url(calendar_id, event_id);
        self.with_token(|token| {
            self.agent
                .request("DELETE", &url)
                .set("Authorization", &format!("Bearer {token}"))
                .set("If-Match", etag)
                .query("sendUpdates", "none")
                .call()
                .map_err(to_error)?;
            Ok(())
        })
    }
}

/// The PATCH body that sets your answer on `event` (as Google sent it, read
/// by `email`, from your own calendar when `own_calendar`), or `None` when
/// you aren't a guest, or are the organizer. Your entry is found as the
/// window found it: your address, or Google's `self` on your own calendar
/// (an invite to a Workspace alias). The whole
/// guest list goes back with only that answer changed; when Google left the
/// list out (too long to send), just your entry goes, marked as such, so
/// Google doesn't take it as the whole list.
pub(crate) fn build_answer(
    event: &Value,
    email: &str,
    own_calendar: bool,
    answer: Answer,
) -> Option<Value> {
    let mut attendees = event["attendees"].as_array().cloned().unwrap_or_default();
    let me = attendees.iter_mut().find(|a| {
        crate::convert::is_you(email, own_calendar, a) && a["organizer"].as_bool() != Some(true)
    })?;
    me["responseStatus"] = Value::from(answer.as_google());
    if event["attendeesOmitted"].as_bool() == Some(true) {
        let mine = me.clone();
        return Some(serde_json::json!({ "attendees": [mine], "attendeesOmitted": true }));
    }
    Some(serde_json::json!({ "attendees": attendees }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ME: &str = "me@work.example";

    #[test]
    fn an_answer_changes_only_your_entry() {
        let event = json!({"attendees": [
            {"email": "boss@work.example", "organizer": true, "responseStatus": "accepted"},
            {"email": "Me@Work.example", "responseStatus": "needsAction"},
            {"email": "sam@x.example", "self": true, "responseStatus": "needsAction"}
        ]});
        let body = build_answer(&event, ME, false, Answer::Yes).unwrap();
        let answers: Vec<&str> = body["attendees"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["responseStatus"].as_str().unwrap())
            .collect();
        assert_eq!(answers, ["accepted", "accepted", "needsAction"]);
        assert!(body.get("attendeesOmitted").is_none());
    }

    #[test]
    fn an_invite_to_your_alias_is_answered_on_your_own_calendar() {
        let event = json!({"attendees": [
            {"email": "boss@work.example", "organizer": true, "responseStatus": "accepted"},
            {"email": "alias@work.example", "self": true, "responseStatus": "needsAction"}
        ]});
        let body = build_answer(&event, ME, true, Answer::Maybe).unwrap();
        assert_eq!(body["attendees"][1]["responseStatus"], "tentative");
        assert_eq!(build_answer(&event, ME, false, Answer::Maybe), None);
    }

    #[test]
    fn a_long_guest_list_sends_your_entry_marked_as_partial() {
        let event = json!({"attendeesOmitted": true, "attendees": [
            {"email": ME, "self": true, "responseStatus": "needsAction"}
        ]});
        let body = build_answer(&event, ME, true, Answer::No).unwrap();
        assert_eq!(
            body,
            json!({"attendees": [{"email": ME, "self": true, "responseStatus": "declined"}],
                   "attendeesOmitted": true})
        );
    }

    #[test]
    fn nothing_to_answer_when_you_arent_a_guest_or_organised_it() {
        // `self` alone is whoever owns the calendar, not you.
        let theirs = json!({"attendees": [
            {"email": "boss@work.example", "self": true, "responseStatus": "needsAction"}
        ]});
        assert_eq!(build_answer(&theirs, ME, false, Answer::Yes), None);
        let yours = json!({"attendees": [
            {"email": ME, "self": true, "organizer": true, "responseStatus": "accepted"}
        ]});
        assert_eq!(build_answer(&yours, ME, true, Answer::No), None);
    }

    #[test]
    fn refusals_keep_the_reason_code_not_the_message() {
        let body = json!({"error": {"code": 403, "message": "Quota for \"Secret meeting\"",
            "status": "PERMISSION_DENIED",
            "errors": [{"reason": "rateLimitExceeded", "message": "Secret meeting"}]}});
        match to_refusal(403, &body) {
            GoogleError::Refused { status, reason } => {
                assert_eq!((status, reason.as_str()), (403, "rateLimitExceeded"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            to_refusal(400, &json!({"error": "invalid_grant"})),
            GoogleError::SignedOut
        ));
        assert!(matches!(
            to_refusal(412, &json!({})),
            GoogleError::ChangedSince
        ));
    }
}
