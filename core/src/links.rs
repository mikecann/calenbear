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

/// The call service a link is to, by its real host.
pub fn find_call_service(url: &str) -> Option<CallService> {
    let host = find_link_host(url);
    if is_on_domain(&host, "zoom.us") {
        Some(CallService::Zoom)
    } else if host.eq_ignore_ascii_case("meet.google.com") {
        Some(CallService::GoogleMeet)
    } else if is_on_domain(&host, "teams.microsoft.com") {
        Some(CallService::Teams)
    } else if is_on_domain(&host, "whereby.com") {
        Some(CallService::Whereby)
    } else {
        None
    }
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
        assert!(is_call_link("https://meet.google.com/abc"));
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
}
