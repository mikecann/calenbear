//! Google's JSON as Calenbear's own types. Ids carry the account and the
//! Google calendar (`google|<address>|<calendar>[|<event>]`) so a reply can
//! find its way back, and so two accounts' ids never clash.

use calenbear_core::{
    CalendarEvent, CalendarInfo, CalendarKind, Guest, GuestAnswer, Participation,
};
use chrono::{Local, NaiveDate};
use serde_json::Value;

const PREFIX: &str = "google";

pub(crate) fn calendar_id(email: &str, google_id: &str) -> String {
    format!("{PREFIX}|{email}|{google_id}")
}

/// The Google calendar id inside one of this account's calendar ids.
pub(crate) fn google_calendar_id<'a>(email: &str, id: &'a str) -> Option<&'a str> {
    let rest = id.strip_prefix(PREFIX)?.strip_prefix('|')?;
    let rest = rest.strip_prefix(email)?.strip_prefix('|')?;
    Some(rest.split('|').next().unwrap_or(rest))
}

/// The Google calendar and event inside one of this account's event ids.
pub(crate) fn google_event_id(email: &str, id: &str) -> Option<(String, String)> {
    let rest = id.strip_prefix(PREFIX)?.strip_prefix('|')?;
    let rest = rest.strip_prefix(email)?.strip_prefix('|')?;
    let (calendar, event) = rest.split_once('|')?;
    Some((calendar.to_string(), event.to_string()))
}

pub(crate) fn is_from_account(email: &str, id: &str) -> bool {
    google_calendar_id(email, id).is_some()
}

/// Whether `google_calendar` is the account's own primary calendar, whose
/// id is its address: the one its invites arrive on.
pub(crate) fn is_primary_calendar(email: &str, google_calendar: &str) -> bool {
    google_calendar.eq_ignore_ascii_case(email)
}

/// Whether `google_calendar` is another person's primary calendar shared
/// with this account (its id is their address), rather than this account's
/// own or a secondary calendar (`...@group.calendar.google.com`) it can see.
fn is_someone_elses_calendar(email: &str, google_calendar: &str) -> bool {
    google_calendar.contains('@')
        && !google_calendar.ends_with(".calendar.google.com")
        && !is_primary_calendar(email, google_calendar)
}

/// Whether a guest list or organizer entry is you. Google's `self` marks
/// whoever owns the calendar the copy was read from, which on a colleague's
/// calendar shared with you is them, so it only counts on your own
/// calendar; anywhere, your address is you.
pub(crate) fn is_you(email: &str, own_calendar: bool, entry: &Value) -> bool {
    entry["email"]
        .as_str()
        .is_some_and(|address| address.eq_ignore_ascii_case(email))
        || (own_calendar && entry["self"].as_bool() == Some(true))
}

pub(crate) fn to_calendar_info(email: &str, calendar: &Value) -> CalendarInfo {
    let google_id = calendar["id"].as_str().unwrap_or_default();
    let title = calendar["summaryOverride"]
        .as_str()
        .or_else(|| calendar["summary"].as_str())
        .unwrap_or(google_id);
    let kind =
        if google_id.contains("#holiday@") || google_id.ends_with("@import.calendar.google.com") {
            CalendarKind::Subscription
        } else if google_id.starts_with("addressbook#contacts@") {
            CalendarKind::Birthdays
        } else {
            CalendarKind::Regular
        };
    CalendarInfo {
        id: calendar_id(email, google_id),
        title: title.to_string(),
        account: email.to_string(),
        color: read_color(calendar["backgroundColor"].as_str()).unwrap_or(0x5B8CFF),
        kind,
        // Shown in Google's own calendar, or not.
        starts_hidden: calendar["selected"].as_bool() != Some(true)
            && calendar["primary"].as_bool() != Some(true),
        writable: matches!(calendar["accessRole"].as_str(), Some("owner" | "writer"))
            && kind == CalendarKind::Regular,
        owned: is_owned(email, google_id, calendar) && kind == CalendarKind::Regular,
        account_kind: None,
        account_id: String::new(),
    }
}

/// Whether a calendar in the account's list is the account's own: its
/// primary, or one it owns that isn't a colleague's primary (who can give
/// you their own calendar's owner role).
fn is_owned(email: &str, google_id: &str, calendar: &Value) -> bool {
    is_primary_calendar(email, google_id)
        || calendar["primary"].as_bool() == Some(true)
        || (calendar["accessRole"].as_str() == Some("owner")
            && !is_someone_elses_calendar(email, google_id))
}

fn read_color(hex: Option<&str>) -> Option<u32> {
    u32::from_str_radix(hex?.strip_prefix('#')?, 16).ok()
}

/// One occurrence, or `None` for what the calendar doesn't show: cancelled
/// occurrences and working-location markers.
pub(crate) fn to_calendar_event(
    email: &str,
    calendar: &CalendarInfo,
    event: &Value,
) -> Option<CalendarEvent> {
    if event["status"].as_str() == Some("cancelled")
        || event["eventType"].as_str() == Some("workingLocation")
    {
        return None;
    }
    let google_calendar = google_calendar_id(email, &calendar.id)?;
    let (starts_at, all_day) = read_time(&event["start"])?;
    let (ends_at, _) = read_time(&event["end"])?;
    let text = |key: &str| {
        event[key]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    // A free/busy-only share (or someone's private event on a calendar you
    // can only read) sends times and nothing else: a shadow of a real event.
    let busy_only = text("summary").is_none() && !calendar.writable;
    let title = text("summary")
        .unwrap_or_else(|| if busy_only { "busy" } else { "(No title)" }.to_string());
    let primary = is_primary_calendar(email, google_calendar);
    let guests = read_guests(email, primary, event);
    let organizer_is_you = is_organizer_you(email, google_calendar, event);
    let participation = match guests.iter().find(|g| g.is_me) {
        None => Participation::NotInvited,
        Some(me) => match me.answer {
            GuestAnswer::Accepted => Participation::Accepted,
            GuestAnswer::Tentative => Participation::Tentative,
            GuestAnswer::Pending => Participation::Pending,
            GuestAnswer::Declined => Participation::Declined,
        },
    };
    // Your own event with only you on it is just your event.
    let participation = match (participation, organizer_is_you) {
        (Participation::Accepted, true) => Participation::NotInvited,
        (answer, _) => answer,
    };
    // Only an invite on your own calendar is yours to answer: on anyone
    // else's, the entry Google would change is theirs.
    let answerable = primary && guests.iter().any(|g| g.is_me && !g.organizer);
    Some(CalendarEvent {
        id: format!(
            "{}|{}",
            calendar_id(email, google_calendar),
            event["id"].as_str()?
        ),
        invite_uid: text("iCalUID"),
        calendar_id: calendar.id.clone(),
        title,
        starts_at,
        ends_at,
        all_day,
        location: text("location"),
        notes: add_call_details(text("description"), event),
        url: read_call_link(event),
        participation,
        guests,
        editable: is_yours_to_edit(email, google_calendar, calendar.owned, event),
        busy_only,
        answerable,
        organised_by_you: is_organisers_copy(email, google_calendar, calendar.owned, event),
        from_google: true,
        repeats: event["recurringEventId"].is_string(),
    })
}

/// Whether the copy of `event` on `google_calendar` (`owned` when it's
/// yours, `CalendarInfo::owned`) is yours to change: it's the organiser's
/// copy on a calendar of yours, and an ordinary event. Not your meeting's
/// copy on a colleague's calendar (changing it there would change it as
/// them), nor a teammate's event on a team calendar you can merely write
/// to, nor the guest's copy on another of your calendars you invited.
pub(crate) fn is_yours_to_edit(
    email: &str,
    google_calendar: &str,
    owned: bool,
    event: &Value,
) -> bool {
    is_organisers_copy(email, google_calendar, owned, event) && is_ordinary(event)
}

/// Whether this is the organiser's own copy of an event you organised:
/// read from a calendar of yours (`owned`) that it was organised from.
/// Google's `organizer.self` says the calendar read is the organiser's (it's
/// about the calendar, not you); your address as organiser on your primary
/// says the same. An event with no organizer is the calendar's own.
fn is_organisers_copy(email: &str, google_calendar: &str, owned: bool, event: &Value) -> bool {
    let organizer = &event["organizer"];
    owned
        && (organizer.is_null()
            || organizer["self"].as_bool() == Some(true)
            || (is_primary_calendar(email, google_calendar)
                && organizer["email"]
                    .as_str()
                    .is_some_and(|address| address.eq_ignore_ascii_case(email))))
}

/// Whether you organised the event: it's your address, or it was organised
/// from the calendar it's on (Google's `organizer.self`, about the calendar,
/// not you) and that calendar is yours or a secondary one rather than a
/// colleague's own. An event with no organizer is the calendar's.
fn is_organizer_you(email: &str, google_calendar: &str, event: &Value) -> bool {
    let organizer = &event["organizer"];
    if organizer["email"]
        .as_str()
        .is_some_and(|address| address.eq_ignore_ascii_case(email))
    {
        return true;
    }
    (organizer.is_null() || organizer["self"].as_bool() == Some(true))
        && !is_someone_elses_calendar(email, google_calendar)
}

/// Whether Calenbear can change this kind of event: an ordinary one rather
/// than a birthday or a status, and not someone else's locked or private
/// copy.
fn is_ordinary(event: &Value) -> bool {
    matches!(event["eventType"].as_str(), None | Some("default"))
        && event["locked"].as_bool() != Some(true)
        && event["privateCopy"].as_bool() != Some(true)
}

/// Unix seconds, and whether it's a whole day. A whole day starts at local
/// midnight, as the Mac's calendar store gives it.
pub(crate) fn read_time(time: &Value) -> Option<(i64, bool)> {
    if let Some(at) = time["dateTime"].as_str() {
        let parsed = chrono::DateTime::parse_from_rfc3339(at).ok()?;
        return Some((parsed.timestamp(), false));
    }
    let date = NaiveDate::parse_from_str(time["date"].as_str()?, "%Y-%m-%d").ok()?;
    Some((calenbear_core::get_local_midnight(date, &Local), true))
}

/// The guest list; `primary` when it was read from the account's own
/// calendar, where Google's `self` is you.
fn read_guests(account: &str, primary: bool, event: &Value) -> Vec<Guest> {
    let organizer = event["organizer"]["email"].as_str();
    event["attendees"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|a| a["resource"].as_bool() != Some(true))
        .map(|a| {
            let email = a["email"].as_str().map(str::to_string);
            Guest {
                name: a["displayName"].as_str().map(str::to_string),
                answer: match a["responseStatus"].as_str() {
                    Some("accepted") => GuestAnswer::Accepted,
                    Some("tentative") => GuestAnswer::Tentative,
                    Some("declined") => GuestAnswer::Declined,
                    _ => GuestAnswer::Pending,
                },
                optional: a["optional"].as_bool() == Some(true),
                organizer: a["organizer"].as_bool() == Some(true)
                    || (organizer.is_some() && email.as_deref() == organizer),
                is_me: is_you(account, primary, a),
                email,
            }
        })
        .collect()
}

/// The call's details (link, dial-in numbers, PINs) after the notes, as
/// the Mac's calendar store had them: Google's API keeps them out of the
/// description, in `conferenceData`.
fn add_call_details(notes: Option<String>, event: &Value) -> Option<String> {
    let Some(points) = event["conferenceData"]["entryPoints"].as_array() else {
        return notes;
    };
    let name = event["conferenceData"]["conferenceSolution"]["name"]
        .as_str()
        .unwrap_or("the call");
    let mut lines = Vec::new();
    for point in points {
        let uri = point["uri"].as_str().unwrap_or_default();
        let label = point["label"].as_str().unwrap_or(uri);
        let pin = point["pin"]
            .as_str()
            .or_else(|| point["passcode"].as_str())
            .or_else(|| point["meetingCode"].as_str());
        match point["entryPointType"].as_str() {
            Some("video") => lines.push(format!("Join with {name}: {uri}")),
            Some("phone") => lines.push(match pin {
                Some(pin) => format!("Or dial: {} PIN: {pin}#", label.trim_start_matches("tel:")),
                None => format!("Or dial: {}", label.trim_start_matches("tel:")),
            }),
            Some("more") => lines.push(format!("More phone numbers: {uri}")),
            _ => {}
        }
    }
    // Some organisers paste the details into the description as well.
    let already = |line: &String| {
        notes.as_deref().is_some_and(|n| {
            line.split_once(": ")
                .is_some_and(|(_, rest)| n.contains(rest))
        })
    };
    lines.retain(|line| !already(line));
    if lines.is_empty() {
        return notes;
    }
    Some(match notes {
        // HTML notes ignore line breaks.
        Some(notes) if notes.contains('<') => format!("{notes}<br><br>{}", lines.join("<br>")),
        Some(notes) => format!("{notes}\n\n{}", lines.join("\n")),
        None => lines.join("\n"),
    })
}

/// Meet's link, or the video link of whatever call the event has.
fn read_call_link(event: &Value) -> Option<String> {
    if let Some(link) = event["hangoutLink"].as_str() {
        return Some(link.to_string());
    }
    event["conferenceData"]["entryPoints"]
        .as_array()?
        .iter()
        .find(|p| p["entryPointType"].as_str() == Some("video"))
        .and_then(|p| p["uri"].as_str())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ME: &str = "me@work.example";

    fn calendar() -> CalendarInfo {
        to_calendar_info(
            ME,
            &json!({"id": ME, "summary": ME, "backgroundColor": "#f0a530", "primary": true}),
        )
    }

    #[test]
    fn ids_find_their_way_back() {
        let id = calendar_id(ME, "team#x@group.calendar.google.com");
        assert_eq!(
            google_calendar_id(ME, &id),
            Some("team#x@group.calendar.google.com")
        );
        assert_eq!(google_calendar_id("other@x", &id), None);
        let event = format!("{id}|abc_20261217T000000Z");
        assert_eq!(
            google_event_id(ME, &event),
            Some((
                "team#x@group.calendar.google.com".into(),
                "abc_20261217T000000Z".into()
            ))
        );
        assert!(is_from_account(ME, &event));
        assert!(!is_from_account(ME, "some-eventkit-uuid"));
    }

    #[test]
    fn only_your_own_events_on_a_calendar_you_can_write_to_are_editable() {
        let mine = to_calendar_info(
            ME,
            &json!({"id": ME, "accessRole": "owner", "primary": true}),
        );
        let shared = to_calendar_info(ME, &json!({"id": "team@x", "accessRole": "reader"}));
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        let own = json!({"id": "a", "start": when, "end": when,
            "organizer": {"email": ME, "self": true}});
        let invite = json!({"id": "b", "start": when, "end": when,
            "organizer": {"email": "boss@x"},
            "attendees": [{"email": ME, "self": true, "responseStatus": "accepted"}]});
        let birthday = json!({"id": "c", "start": when, "end": when, "eventType": "birthday",
            "organizer": {"email": ME, "self": true}});
        let editable = |calendar: &CalendarInfo, event: &Value| {
            to_calendar_event(ME, calendar, event).unwrap().editable
        };
        assert!(editable(&mine, &own));
        assert!(!editable(&mine, &invite));
        assert!(!editable(&mine, &birthday));
        assert!(!editable(&shared, &own));
    }

    #[test]
    fn calendars_get_their_colour_and_kind() {
        let info = calendar();
        assert_eq!(info.color, 0xF0A530);
        assert_eq!(info.account, ME);
        let holidays = to_calendar_info(
            ME,
            &json!({"id": "en.australian#holiday@group.v.calendar.google.com", "summary": "Holidays"}),
        );
        assert_eq!(holidays.kind, CalendarKind::Subscription);
    }

    #[test]
    fn an_invite_becomes_an_event_with_guests_and_your_answer() {
        let event = json!({
            "id": "abc",
            "status": "confirmed",
            "summary": "Interview",
            "description": "<b>Agenda</b>",
            "location": " Room 1 ",
            "iCalUID": "abc@google.com",
            "start": {"dateTime": "2026-12-17T08:00:00+08:00"},
            "end": {"dateTime": "2026-12-17T08:45:00+08:00"},
            "hangoutLink": "https://meet.google.com/abc-defg-hij",
            "organizer": {"email": "boss@work.example"},
            "attendees": [
                {"email": "boss@work.example", "organizer": true, "responseStatus": "accepted"},
                {"email": ME, "self": true, "responseStatus": "tentative"},
                {"email": "room@resource.calendar.google.com", "resource": true, "responseStatus": "accepted"},
                {"email": "sam@x.example", "displayName": "Sam", "optional": true}
            ]
        });
        let converted = to_calendar_event(ME, &calendar(), &event).unwrap();
        assert_eq!(converted.id, format!("google|{ME}|{ME}|abc"));
        assert_eq!(converted.starts_at, 1_797_465_600);
        assert_eq!(converted.ends_at - converted.starts_at, 45 * 60);
        assert_eq!(converted.location.as_deref(), Some("Room 1"));
        assert_eq!(converted.invite_uid.as_deref(), Some("abc@google.com"));
        assert_eq!(
            converted.url.as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(converted.participation, Participation::Tentative);
        assert_eq!(converted.guests.len(), 3, "the room is left out");
        assert!(converted.guests[0].organizer);
        assert!(converted.guests[1].is_me);
        assert!(converted.guests[2].optional);
        assert_eq!(converted.guests[2].answer, GuestAnswer::Pending);
    }

    #[test]
    fn call_details_follow_the_notes() {
        let event = json!({
            "id": "m", "summary": "Sync", "description": "Bring numbers",
            "start": {"dateTime": "2026-12-17T08:00:00Z"}, "end": {"dateTime": "2026-12-17T09:00:00Z"},
            "conferenceData": {
                "conferenceSolution": {"name": "Google Meet"},
                "entryPoints": [
                    {"entryPointType": "video", "uri": "https://meet.google.com/abc-defg-hij"},
                    {"entryPointType": "phone", "uri": "tel:+1-555-0100", "label": "+1 555-0100", "pin": "123456"},
                    {"entryPointType": "more", "uri": "https://tel.meet/abc-defg-hij?pin=1"}
                ]
            }
        });
        let notes = to_calendar_event(ME, &calendar(), &event)
            .unwrap()
            .notes
            .unwrap();
        assert_eq!(
            notes,
            "Bring numbers\n\nJoin with Google Meet: https://meet.google.com/abc-defg-hij\n\
             Or dial: +1 555-0100 PIN: 123456#\nMore phone numbers: https://tel.meet/abc-defg-hij?pin=1"
        );
        let mut pasted = event.clone();
        pasted["description"] = json!("<p>Join: https://meet.google.com/abc-defg-hij</p>");
        let notes = to_calendar_event(ME, &calendar(), &pasted)
            .unwrap()
            .notes
            .unwrap();
        assert!(notes.starts_with("<p>Join"));
        assert_eq!(notes.matches("meet.google.com/abc-defg-hij").count(), 1);
    }

    #[test]
    fn your_own_event_is_not_an_invite() {
        let event = json!({
            "id": "own", "summary": "Gym",
            "start": {"dateTime": "2026-12-17T08:00:00Z"}, "end": {"dateTime": "2026-12-17T09:00:00Z"},
            "organizer": {"email": ME, "self": true},
            "attendees": [{"email": ME, "self": true, "organizer": true, "responseStatus": "accepted"}]
        });
        let converted = to_calendar_event(ME, &calendar(), &event).unwrap();
        assert_eq!(converted.participation, Participation::NotInvited);
    }

    #[test]
    fn whole_days_cancelled_and_location_markers() {
        let all_day = json!({"id": "d", "summary": "Holiday",
            "start": {"date": "2026-12-25"}, "end": {"date": "2026-12-26"}});
        let converted = to_calendar_event(ME, &calendar(), &all_day).unwrap();
        assert!(converted.all_day);
        let midnight = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!(
            converted.starts_at,
            calenbear_core::get_local_midnight(midnight, &Local)
        );
        let cancelled = json!({"id": "c", "status": "cancelled"});
        assert!(to_calendar_event(ME, &calendar(), &cancelled).is_none());
        let marker = json!({"id": "w", "eventType": "workingLocation", "summary": "Home",
            "start": {"date": "2026-12-25"}, "end": {"date": "2026-12-26"}});
        assert!(to_calendar_event(ME, &calendar(), &marker).is_none());
        let busy = json!({"id": "b", "start": {"dateTime": "2026-12-17T08:00:00Z"},
            "end": {"dateTime": "2026-12-17T09:00:00Z"}});
        let shared = to_calendar_info(
            ME,
            &json!({"id": "boss@work.example", "accessRole": "freeBusyReader"}),
        );
        let shadow = to_calendar_event(ME, &shared, &busy).unwrap();
        assert_eq!(shadow.title, "busy");
        assert!(shadow.busy_only);
    }

    #[test]
    fn your_own_untitled_event_is_not_a_shadow() {
        let mine = to_calendar_info(
            ME,
            &json!({"id": ME, "accessRole": "owner", "primary": true}),
        );
        let untitled = json!({"id": "u", "start": {"dateTime": "2026-12-17T08:00:00Z"},
            "end": {"dateTime": "2026-12-17T09:00:00Z"}, "organizer": {"email": ME, "self": true}});
        let converted = to_calendar_event(ME, &mine, &untitled).unwrap();
        assert!(!converted.busy_only);
        assert!(converted.editable);
        assert_eq!(converted.title, "(No title)");
    }

    #[test]
    fn on_a_colleagues_calendar_self_is_them_not_you() {
        const BOSS: &str = "boss@work.example";
        let theirs = to_calendar_info(ME, &json!({"id": BOSS, "accessRole": "writer"}));
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        // Their invite from someone else: Google marks their entry `self`.
        let their_invite = json!({"id": "i", "summary": "1:1", "start": when, "end": when,
        "organizer": {"email": "ceo@work.example"},
        "attendees": [
            {"email": "ceo@work.example", "organizer": true, "responseStatus": "accepted"},
            {"email": BOSS, "self": true, "responseStatus": "declined"}
        ]});
        let converted = to_calendar_event(ME, &theirs, &their_invite).unwrap();
        assert_eq!(converted.participation, Participation::NotInvited);
        assert!(converted.guests.iter().all(|g| !g.is_me));
        assert!(!converted.answerable);
        // Their own meeting, organised from their calendar.
        let their_meeting = json!({"id": "m", "summary": "Review", "start": when, "end": when,
        "organizer": {"email": BOSS, "self": true},
        "attendees": [
            {"email": BOSS, "self": true, "organizer": true, "responseStatus": "accepted"},
            {"email": ME, "responseStatus": "needsAction"}
        ]});
        let converted = to_calendar_event(ME, &theirs, &their_meeting).unwrap();
        assert!(!converted.editable, "their meeting isn't yours to edit");
        // You're on it, so it shows your answer, but it's answered from
        // your own calendar's copy, not theirs.
        assert_eq!(converted.participation, Participation::Pending);
        assert!(!converted.answerable);
        // Your own calendar's copy of it is yours to answer.
        let your_copy = json!({"id": "m", "summary": "Review", "start": when, "end": when,
        "organizer": {"email": BOSS},
        "attendees": [
            {"email": BOSS, "organizer": true, "responseStatus": "accepted"},
            {"email": ME, "self": true, "responseStatus": "needsAction"}
        ]});
        let converted = to_calendar_event(ME, &calendar(), &your_copy).unwrap();
        assert_eq!(converted.participation, Participation::Pending);
        assert!(converted.answerable);
    }

    #[test]
    fn your_meeting_on_a_colleagues_calendar_is_edited_from_your_own() {
        const BOSS: &str = "boss@work.example";
        let theirs = to_calendar_info(ME, &json!({"id": BOSS, "accessRole": "writer"}));
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        let yours = json!({"id": "m", "summary": "Review", "start": when, "end": when,
        "organizer": {"email": ME},
        "attendees": [
            {"email": ME, "organizer": true, "responseStatus": "accepted"},
            {"email": BOSS, "self": true, "responseStatus": "accepted"}
        ]});
        assert!(!to_calendar_event(ME, &theirs, &yours).unwrap().editable);
        let mine = to_calendar_info(ME, &json!({"id": ME, "accessRole": "owner"}));
        assert!(to_calendar_event(ME, &mine, &yours).unwrap().editable);
    }

    #[test]
    fn a_teammates_event_on_a_team_calendar_you_can_write_to_isnt_yours() {
        const TEAM: &str = "team123@group.calendar.google.com";
        let team = to_calendar_info(ME, &json!({"id": TEAM, "accessRole": "writer"}));
        assert!(team.writable && !team.owned);
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        // Organised from the team calendar, so Google marks it `self`.
        let theirs = json!({"id": "t", "summary": "Planning", "start": when, "end": when,
            "organizer": {"email": TEAM, "self": true}});
        let converted = to_calendar_event(ME, &team, &theirs).unwrap();
        assert!(!converted.editable);
        assert!(!converted.organised_by_you);
        assert!(!is_yours_to_edit(ME, TEAM, team.owned, &theirs));
    }

    #[test]
    fn your_meeting_is_edited_from_the_organisers_copy_not_a_calendar_you_invited() {
        const GYM: &str = "gym@group.calendar.google.com";
        let primary = to_calendar_info(
            ME,
            &json!({"id": ME, "accessRole": "owner", "primary": true}),
        );
        let gym = to_calendar_info(ME, &json!({"id": GYM, "accessRole": "owner"}));
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        let organisers = json!({"id": "m", "summary": "Run", "start": when, "end": when,
            "organizer": {"email": ME, "self": true},
            "attendees": [{"email": GYM, "responseStatus": "accepted"}]});
        let invited = json!({"id": "m", "summary": "Run", "start": when, "end": when,
            "organizer": {"email": ME},
            "attendees": [{"email": GYM, "self": true, "responseStatus": "accepted"}]});
        let organisers = to_calendar_event(ME, &primary, &organisers).unwrap();
        assert!(organisers.editable && organisers.organised_by_you);
        let invited = to_calendar_event(ME, &gym, &invited).unwrap();
        assert!(!invited.editable && !invited.organised_by_you);
    }

    #[test]
    fn your_events_on_a_secondary_calendar_are_editable() {
        let gym = to_calendar_info(
            ME,
            &json!({"id": "abc@group.calendar.google.com", "accessRole": "owner"}),
        );
        let when = json!({"dateTime": "2026-12-17T08:00:00+08:00"});
        let event = json!({"id": "g", "summary": "Gym", "start": when, "end": when,
            "organizer": {"email": "abc@group.calendar.google.com", "self": true}});
        assert!(to_calendar_event(ME, &gym, &event).unwrap().editable);
    }
}
