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
/// or else the first video call link in its notes (Google Meet invites,
/// some Zoom ones). `note_links` are the links in its notes, as
/// `list_note_links` finds them.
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
            note_links
                .into_iter()
                .find(|link| is_call_link(link))
                .map(str::to_string)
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
    let (service, site_pages): (CallService, &[&str]) = if is_on_domain(host, "zoom.us") {
        (
            CallService::Zoom,
            &[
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

/// Whether `host` is `domain` or one of its subdomains.
fn is_on_domain(host: &str, domain: &str) -> bool {
    host.eq_ignore_ascii_case(domain) || host.to_ascii_lowercase().ends_with(&format!(".{domain}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        assert_eq!(find_shown_link(&event), None);
    }
}
