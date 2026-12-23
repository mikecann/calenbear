//! Changing your own events: the event as read for the edit form, and the
//! PATCH body for what the form changed, nothing more, so fields Calenbear
//! doesn't show (reminders, colour, attachments) stay as they are.

use calenbear_core::{notes_to_text, EventDraft};
use chrono::TimeZone;
use serde_json::{json, Map, Value};

use crate::api::{rfc3339, GoogleError};
use crate::convert::read_time;

/// An event as read for editing: what the form starts from, and what's
/// needed to save it safely.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditableEvent {
    pub draft: EventDraft,
    /// Who else is invited, by address: saving emails them the change.
    /// One starting with `UNLISTED_GUESTS` stands for any Google didn't name,
    /// as of this version: a yes to those isn't a yes to any added since.
    pub guests: Vec<String>,
    /// Google's version of it when read: saving fails if it has changed
    /// since, rather than undoing someone else's change.
    pub(crate) etag: String,
    /// The zones its start and end were made in (a flight's can differ),
    /// kept so a repeating event's times don't drift when one occurrence is
    /// moved.
    start_time_zone: Option<String>,
    end_time_zone: Option<String>,
}

/// How an entry of `EditableEvent::guests` starts that isn't an address: a
/// guest list too long for Google to send, or a guest without one.
pub const UNLISTED_GUESTS: &str = "*";

impl EditableEvent {
    pub fn has_guests(&self) -> bool {
        !self.guests.is_empty()
    }

    pub(crate) fn etag(&self) -> &str {
        &self.etag
    }
}

/// `event` as Google sent it, read by the account `email`. `None` without a
/// start and end, or a version (its etag) to check a save against.
pub(crate) fn to_editable(event: &Value, email: &str) -> Option<EditableEvent> {
    let (starts_at, all_day) = read_time(&event["start"])?;
    let (ends_at, _) = read_time(&event["end"])?;
    let text = |key: &str| event[key].as_str().unwrap_or_default().to_string();
    let is_you = |guest: &Value| {
        guest["self"].as_bool() == Some(true)
            || guest["email"]
                .as_str()
                .is_some_and(|address| address.eq_ignore_ascii_case(email))
    };
    // A guest list too long for Google to send has guests, whoever's in it.
    let etag = event["etag"].as_str().filter(|etag| !etag.is_empty())?;
    let unlisted = format!("{UNLISTED_GUESTS}{etag}");
    let mut guests: Vec<String> = event["attendees"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|g| !is_you(g) && g["resource"].as_bool() != Some(true))
        .map(|g| {
            g["email"]
                .as_str()
                .map_or(unlisted.clone(), str::to_lowercase)
        })
        .collect();
    if event["attendeesOmitted"].as_bool() == Some(true) {
        guests.push(unlisted);
    }
    Some(EditableEvent {
        draft: EventDraft {
            title: text("summary"),
            place: text("location"),
            notes: notes_to_text(&text("description")),
            starts_at,
            ends_at,
            all_day,
        },
        guests,
        etag: etag.to_string(),
        start_time_zone: event["start"]["timeZone"].as_str().map(str::to_string),
        end_time_zone: event["end"]["timeZone"].as_str().map(str::to_string),
    })
}

/// The fields `now` changes from `was`, as a PATCH body, in `zone` for a
/// whole-day event's dates. `None` when nothing changed.
pub(crate) fn to_changes<Tz: TimeZone>(
    was: &EditableEvent,
    now: &EventDraft,
    zone: &Tz,
) -> Option<Value> {
    let old = &was.draft;
    let mut changes = Map::new();
    if now.title.trim() != old.title.trim() {
        changes.insert("summary".into(), json!(now.title.trim()));
    }
    if now.place.trim() != old.place.trim() {
        changes.insert("location".into(), json!(now.place.trim()));
    }
    if now.notes.trim_end() != old.notes.trim_end() {
        changes.insert("description".into(), json!(now.notes.trim_end()));
    }
    // Each end on its own, in its own zone: a flight's start and end
    // zones differ, and moving one mustn't put the other in its zone.
    let time = |unix: i64, time_zone: &Option<String>| -> Option<Value> {
        if old.all_day {
            let date = zone.timestamp_opt(unix, 0).earliest()?.date_naive();
            return Some(json!({ "date": date.format("%Y-%m-%d").to_string() }));
        }
        let mut time = json!({ "dateTime": rfc3339(unix).ok()? });
        if let Some(zone) = time_zone {
            time["timeZone"] = json!(zone);
        }
        Some(time)
    };
    if now.starts_at != old.starts_at {
        changes.insert("start".into(), time(now.starts_at, &was.start_time_zone)?);
    }
    if now.ends_at != old.ends_at {
        changes.insert("end".into(), time(now.ends_at, &was.end_time_zone)?);
    }
    (!changes.is_empty()).then_some(Value::Object(changes))
}

/// A new event with a title and times, and nothing else.
pub(crate) fn to_new_event(
    title: &str,
    starts_at: i64,
    ends_at: i64,
) -> Result<Value, GoogleError> {
    Ok(json!({
        "summary": title.trim(),
        "start": { "dateTime": rfc3339(starts_at)? },
        "end": { "dateTime": rfc3339(ends_at)? },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const ME: &str = "me@x.example";

    fn perth() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).unwrap()
    }

    fn event() -> Value {
        json!({
            "etag": "\"3\"",
            "summary": "Squash",
            "location": "Club",
            "description": "<p>Bring <a href=\"https://x.example/r\">racquet</a></p>",
            "start": {"dateTime": "2026-12-17T16:00:00+08:00", "timeZone": "Australia/Perth"},
            "end": {"dateTime": "2026-12-17T17:00:00+08:00", "timeZone": "Australia/Perth"},
            "organizer": {"email": "me@x.example", "self": true},
            "attendees": [
                {"email": "me@x.example", "self": true, "organizer": true},
                {"email": "sam@x.example"}
            ]
        })
    }

    #[test]
    fn an_event_reads_into_the_form() {
        let editable = to_editable(&event(), ME).unwrap();
        assert_eq!(editable.draft.title, "Squash");
        assert_eq!(editable.draft.notes, "Bring racquet (https://x.example/r)");
        assert_eq!(editable.draft.ends_at - editable.draft.starts_at, 3600);
        assert!(editable.has_guests());
        assert_eq!(editable.etag(), "\"3\"");
    }

    #[test]
    fn an_event_whose_guests_google_left_out_has_guests() {
        let mut big = event();
        big["attendees"] = json!([{"email": ME, "self": true}]);
        assert!(!to_editable(&big, ME).unwrap().has_guests());
        big["attendeesOmitted"] = json!(true);
        let guests = to_editable(&big, ME).unwrap().guests;
        assert!(guests[0].starts_with(UNLISTED_GUESTS));
        // Changed since: who's left out may have too.
        big["etag"] = json!("\"4\"");
        assert_ne!(to_editable(&big, ME).unwrap().guests, guests);
    }

    #[test]
    fn an_event_with_no_version_to_check_isnt_editable() {
        let mut unversioned = event();
        unversioned["etag"] = json!("");
        assert_eq!(to_editable(&unversioned, ME), None);
    }

    #[test]
    fn only_what_changed_is_sent() {
        let was = to_editable(&event(), ME).unwrap();
        assert_eq!(to_changes(&was, &was.draft, &perth()), None);
        let now = EventDraft {
            title: "Squash with Sam ".into(),
            starts_at: was.draft.starts_at + 1800,
            ends_at: was.draft.ends_at + 1800,
            ..was.draft.clone()
        };
        assert_eq!(
            to_changes(&was, &now, &perth()),
            Some(json!({
                "summary": "Squash with Sam",
                "start": {"dateTime": "2026-12-17T08:30:00Z", "timeZone": "Australia/Perth"},
                "end": {"dateTime": "2026-12-17T09:30:00Z", "timeZone": "Australia/Perth"},
            }))
        );
    }

    #[test]
    fn a_new_event_has_a_title_and_times() {
        assert_eq!(
            to_new_event(" Squash ", 1_797_580_800, 1_797_584_400).unwrap(),
            json!({
                "summary": "Squash",
                "start": {"dateTime": "2026-12-18T08:00:00Z"},
                "end": {"dateTime": "2026-12-18T09:00:00Z"},
            })
        );
    }

    #[test]
    fn only_the_end_moved_keeps_the_start_and_its_own_zone() {
        let mut flight = event();
        flight["end"] =
            json!({"dateTime": "2026-12-17T20:00:00+11:00", "timeZone": "Australia/Sydney"});
        let was = to_editable(&flight, ME).unwrap();
        let now = EventDraft {
            ends_at: was.draft.ends_at + 1800,
            ..was.draft.clone()
        };
        assert_eq!(
            to_changes(&was, &now, &perth()),
            Some(json!({
                "end": {"dateTime": "2026-12-17T09:30:00Z", "timeZone": "Australia/Sydney"},
            }))
        );
    }

    #[test]
    fn a_whole_day_event_moves_by_dates() {
        let mut whole_day = event();
        whole_day["start"] = json!({"date": "2026-12-21"});
        whole_day["end"] = json!({"date": "2026-12-22"});
        // The draft's midnights are local; the test reads them in Perth.
        let was = to_editable(&whole_day, ME).unwrap();
        let day = 24 * 3600;
        let starts = perth()
            .with_ymd_and_hms(2026, 12, 24, 0, 0, 0)
            .unwrap()
            .timestamp();
        let now = EventDraft {
            starts_at: starts,
            ends_at: starts + 2 * day,
            ..was.draft.clone()
        };
        assert_eq!(
            to_changes(&was, &now, &perth()),
            Some(json!({"start": {"date": "2026-12-24"}, "end": {"date": "2026-12-26"}}))
        );
    }
}
