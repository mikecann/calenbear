//! Which link an event opens, and whether it's a video call: for the
//! Details link, Upcoming's Join button, and which details a merged event
//! may borrow from its other copies (`merge.rs`).

use crate::model::CalendarEvent;
use crate::notes::{list_note_links, parse_notes};

/// A video call service Calenbear knows the links of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallService {
    Zoom,
    GoogleMeet,
    Teams,
    Whereby,
}

/// Whether `text` is a web address and nothing else.
pub fn is_web_address(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// The event's link to open: its own URL or location if it's a web address,
/// or else a video call link in its notes (Google Meet invites, some Zoom
/// ones): the first that looks like a meeting's (`is_meeting_link`), else
/// the first on a call service at all. `note_links` are the links in its
/// notes, as `list_note_links` finds them.
pub fn find_event_link<'a>(
    event: &CalendarEvent,
    note_links: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    [&event.url, &event.location]
        .into_iter()
        .flatten()
        .find(|text| is_web_address(text))
        .cloned()
        .or_else(|| {
            let calls: Vec<&str> = note_links
                .into_iter()
                .filter(|link| is_call_link(link))
                .collect();
            calls
                .iter()
                .find(|link| is_meeting_link(link))
                .or(calls.first())
                .map(|link| link.to_string())
        })
}

/// `find_event_link`, reading the event's notes itself.
pub fn find_shown_link(event: &CalendarEvent) -> Option<String> {
    let lines = event.notes.as_deref().map(parse_notes).unwrap_or_default();
    find_event_link(event, list_note_links(&lines))
}

/// The link's host as a URL parser reads it (so `https://evil.example?zoom.us`
/// is evil.example), without "www.". The text itself if it isn't a URL.
pub fn find_link_host(url: &str) -> String {
    match url::Url::parse(url.trim()) {
        Ok(parsed) => parsed
            .host_str()
            .unwrap_or_default()
            .trim_start_matches("www.")
            .to_string(),
        Err(_) => url.to_string(),
    }
}

/// The call service a link is to, by its real host, unless it's plainly
/// one of the site's own pages rather than a meeting: its home page, or
/// one like `zoom.us/download`. Meeting links come in too many shapes
/// (Zoom's `/j/`, `/wc/`, `/webinar/register/`, Teams' launcher) to list.
pub fn find_call_service(url: &str) -> Option<CallService> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.");
    // The services' help pages and blogs.
    let site = host.to_ascii_lowercase();
    if ["support.", "blog.", "help."]
        .iter()
        .any(|prefix| site.starts_with(prefix))
    {
        return None;
    }
    let (service, site_pages): (CallService, &[&str]) = if is_on_domain(host, "zoom.us") {
        (
            CallService::Zoom,
            &[
                "test",
                "download",
                "pricing",
                "signin",
                "signup",
                "support",
                "contact",
                "about",
                "plans",
                "product",
                "products",
                "resources",
                "blog",
            ],
        )
    } else if host.eq_ignore_ascii_case("meet.google.com") {
        (CallService::GoogleMeet, &[])
    } else if is_on_domain(host, "teams.microsoft.com") {
        (CallService::Teams, &["download", "downloads"])
    } else if is_on_domain(host, "whereby.com") {
        (
            CallService::Whereby,
            &[
                "download",
                "information",
                "pricing",
                "login",
                "signup",
                "user",
                "blog",
            ],
        )
    } else {
        return None;
    };
    let first = parsed
        .path_segments()
        .and_then(|mut segments| segments.find(|segment| !segment.is_empty()))?
        .to_ascii_lowercase();
    (!site_pages.contains(&first.as_str())).then_some(service)
}

/// Whether a link is a video call, for the Join button in Upcoming.
pub fn is_call_link(url: &str) -> bool {
    find_call_service(url).is_some()
}

/// Whether a call link has the shape of a meeting's own link (Zoom's
/// `/j/<id>`, a Meet code, a Teams `meetup-join`), rather than merely
/// being on a call service, to pick it over other pages there.
fn is_meeting_link(url: &str) -> bool {
    let Some(service) = find_call_service(url) else {
        return false;
    };
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return false;
    };
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|segment| !segment.is_empty()).collect())
        .unwrap_or_default();
    match service {
        CallService::Zoom => matches!(segments.as_slice(), [kind, _, ..]
            if ["j", "s", "w", "my", "wc", "webinar", "meeting", "ev"].contains(kind)),
        CallService::GoogleMeet => match segments.as_slice() {
            [code] => is_meet_code(code),
            ["lookup", _] => true,
            _ => false,
        },
        CallService::Teams => {
            matches!(
                segments.as_slice(),
                ["l", "meetup-join", _, ..] | ["meet", _, ..]
            ) || parsed
                .query_pairs()
                .any(|(key, value)| key == "url" && value.contains("meetup-join"))
        }
        // Any page on Whereby but its own is a room.
        CallService::Whereby => true,
    }
}

/// A Google Meet code: "abc-defg-hij".
fn is_meet_code(code: &str) -> bool {
    let parts: Vec<&str> = code.split('-').collect();
    parts.iter().map(|p| p.len()).eq([3, 4, 3])
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Whether `host` is `domain` or one of its subdomains.
fn is_on_domain(host: &str, domain: &str) -> bool {
    host.eq_ignore_ascii_case(domain) || host.to_ascii_lowercase().ends_with(&format!(".{domain}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_events_link_is_a_meeting_too() {
        assert!(is_meeting_link("https://events.zoom.us/ev/abc123"));
    }

    #[test]
    fn call_links_are_known_by_their_host() {
        assert!(is_call_link("https://meet.google.com/abc-defg-hij"));
        assert!(is_call_link("https://us02web.zoom.us/j/1?pwd=x"));
        assert!(!is_call_link("https://example.com/"));
        assert_eq!(
            find_call_service("https://example.zoom.us/j/1"),
            Some(CallService::Zoom)
        );
    }

    #[test]
    fn a_call_host_hidden_in_the_rest_of_a_link_is_not_a_call() {
        for link in [
            "https://evil.example?zoom.us",
            "https://evil.example#meet.google.com",
            "https://evil.example/zoom.us",
            "https://zoom.us@evil.example/j/1",
            "https://notzoom.us/j/1",
        ] {
            assert!(!is_call_link(link), "{link}");
        }
        assert_eq!(
            find_link_host("https://evil.example?zoom.us"),
            "evil.example"
        );
    }

    #[test]
    fn any_link_to_a_call_service_but_its_own_pages_is_a_call() {
        for link in [
            "https://zoom.us/j/123456789",
            "https://example.zoom.us/s/123?pwd=x",
            "https://zoom.us/my/sam.rivera",
            "https://zoom.us/wc/123456789/join",
            "https://zoom.us/wc/join/123456789",
            "https://example.zoom.us/webinar/register/WN_abc",
            "https://example.zoom.us/meeting/register/tZabc",
            "https://meet.google.com/abc-defg-hij?authuser=0",
            "https://meet.google.com/new",
            "https://meet.google.com/lookup/abcdef",
            "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y",
            "https://teams.microsoft.com/dl/launcher/launcher.html?url=%2F_%23%2Fl%2Fmeetup-join%2F19%3Ameeting_x",
            "https://whereby.com/sams-room",
        ] {
            assert!(is_call_link(link), "{link}");
        }
        for link in [
            "https://zoom.us",
            "https://zoom.us/",
            "https://zoom.us/download",
            "https://www.zoom.us/Pricing",
            "https://meet.google.com/",
            "https://teams.microsoft.com/downloads",
            "https://whereby.com/",
            "https://whereby.com/pricing",
        ] {
            assert!(!is_call_link(link), "{link}");
        }
    }

    #[test]
    fn a_meetings_link_in_the_notes_beats_other_pages_on_the_service() {
        let join = "https://zoom.us/j/123456789";
        for other in [
            "https://zoom.us/test",
            "https://support.zoom.us/hc/en-us/articles/1",
            "https://blog.zoom.us/some-post",
            "https://zoom.us/profile",
        ] {
            let links = [other, join];
            assert_eq!(
                find_event_link(&event_with_notes(None), links).as_deref(),
                Some(join),
                "{other}"
            );
        }
        // With no meeting-shaped link, the first call link still opens.
        assert_eq!(
            find_event_link(&event_with_notes(None), ["https://zoom.us/profile"]).as_deref(),
            Some("https://zoom.us/profile")
        );
        assert!(is_meeting_link(
            "https://teams.microsoft.com/dl/launcher/launcher.html?url=%2F_%23%2Fl%2Fmeetup-join%2F19%3Ameeting_x"
        ));
        assert!(!is_call_link("https://help.zoom.us/x"));
    }

    fn event_with_notes(notes: Option<&str>) -> CalendarEvent {
        CalendarEvent {
            id: "e".into(),
            invite_uid: None,
            calendar_id: "c".into(),
            title: "Sync".into(),
            starts_at: 0,
            ends_at: 60,
            all_day: false,
            location: None,
            notes: notes.map(str::to_string),
            url: None,
            participation: crate::model::Participation::Accepted,
            guests: Vec::new(),
            editable: false,
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
            repeats: false,
        }
    }

    #[test]
    fn a_download_link_in_the_notes_isnt_the_link_to_open() {
        let event = CalendarEvent {
            id: "e".into(),
            invite_uid: None,
            calendar_id: "c".into(),
            title: "Sync".into(),
            starts_at: 0,
            ends_at: 60,
            all_day: false,
            location: None,
            notes: Some("Install Zoom: https://zoom.us/download".into()),
            url: None,
            participation: crate::model::Participation::Accepted,
            guests: Vec::new(),
            editable: false,
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
            repeats: false,
        };
        assert_eq!(find_shown_link(&event), None);
    }
}
