//! Bits every panel uses: buttons, tips, the date header, measuring a
//! panel, and wording times and links.

use calenbear_core::CalendarEvent;
use chrono::{Local, TimeZone, Timelike};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, solid};

/// The header along the top of a dated panel: what it shows, a note while
/// reading, and ‹ Today ›.
pub struct DateHeader {
    pub title: String,
    pub is_reading: bool,
    pub period: &'static str,
}

pub const DATE_HEADER_HEIGHT: f32 = 40.;

impl DateHeader {
    /// `on_move` gets -1, 0 (today) or 1.
    pub fn render(
        self,
        on_move: impl Fn(i32, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let on_move = std::rc::Rc::new(on_move);
        let button = |id: &'static str, label: &'static str, tip: String, step: i32| {
            let on_move = on_move.clone();
            nav_button(id, label, tip, move |window, cx| on_move(step, window, cx))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(DATE_HEADER_HEIGHT))
            .px(px(14.))
            .gap(px(8.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title),
            )
            .child(div().flex_1())
            .when(self.is_reading, |bar| {
                bar.child(
                    div()
                        .text_xs()
                        .text_color(solid(theme::FAINT))
                        .child("Reading…"),
                )
            })
            .child(button(
                "previous",
                "‹",
                format!("Previous {} (←)", self.period),
                -1,
            ))
            .child(button("today", "Today", "Today (T)".into(), 0))
            .child(button("next", "›", format!("Next {} (→)", self.period), 1))
    }
}

pub fn nav_button(
    id: &'static str,
    label: &'static str,
    tip: String,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        // Its own press, not the panel's drag behind it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .px(px(9.))
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(solid(theme::LINE))
        .text_sm()
        .text_color(solid(theme::TEXT))
        .cursor_pointer()
        .hover(|b| b.bg(solid(theme::HOVER)))
        .tooltip(move |_, cx| cx.new(|_| TipText(tip.clone())).into())
        .on_click(move |_, window, cx| on_press(window, cx))
        .child(label)
}

/// Draws nothing, and tells `on_size` the size it was laid out at, each
/// frame, for panels that lay out by their own width or height.
pub fn measure(on_size: impl Fn(Size<Pixels>, &mut App) + 'static) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| on_size(bounds.size, cx),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub struct TipText(pub String);

impl Render for TipText {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(solid(0x2E3036))
            .border_1()
            .border_color(solid(theme::LINE))
            .text_xs()
            .text_color(solid(theme::TEXT))
            .child(self.0.clone())
    }
}

pub fn is_web_address(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// The event's link to open: its own URL or location if it's a web address,
/// or else the first video call link in its notes (Google Meet invites,
/// some Zoom ones).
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

/// Whether `host` is `domain` or one of its subdomains.
fn is_on_domain(host: &str, domain: &str) -> bool {
    host.eq_ignore_ascii_case(domain) || host.to_ascii_lowercase().ends_with(&format!(".{domain}"))
}

/// Whether a link is a video call, for the Join button in Upcoming.
pub fn is_call_link(url: &str) -> bool {
    let host = find_link_host(url);
    is_on_domain(&host, "zoom.us")
        || host.eq_ignore_ascii_case("meet.google.com")
        || is_on_domain(&host, "teams.microsoft.com")
        || is_on_domain(&host, "whereby.com")
}

pub fn name_link(url: &str) -> String {
    let host = find_link_host(url);
    if is_on_domain(&host, "zoom.us") {
        "Join Zoom meeting".into()
    } else if host.eq_ignore_ascii_case("meet.google.com") {
        "Join Google Meet".into()
    } else if is_on_domain(&host, "teams.microsoft.com") {
        "Join Teams meeting".into()
    } else {
        format!("Open {host}")
    }
}

pub fn format_hour(hour: u32) -> String {
    match hour {
        0 => "12 am".into(),
        12 => "Noon".into(),
        h if h < 12 => format!("{h} am"),
        h => format!("{} pm", h - 12),
    }
}

pub fn format_clock(at: chrono::DateTime<Local>) -> String {
    let hour = match at.hour() % 12 {
        0 => 12,
        h => h,
    };
    format!("{hour}:{:02}", at.minute())
}

/// "3:00 pm".
pub fn format_clock_with_half(at: chrono::DateTime<Local>) -> String {
    let half = if at.hour() < 12 { "am" } else { "pm" };
    format!("{} {half}", format_clock(at))
}

pub fn format_time_range(event: &CalendarEvent) -> String {
    let (Some(start), Some(end)) = (
        Local.timestamp_opt(event.starts_at, 0).single(),
        Local.timestamp_opt(event.ends_at, 0).single(),
    ) else {
        return String::new();
    };
    let suffix = if end.hour() < 12 { "am" } else { "pm" };
    format!("{} – {} {suffix}", format_clock(start), format_clock(end))
}

pub fn format_when(event: &CalendarEvent) -> String {
    let Some(start) = Local.timestamp_opt(event.starts_at, 0).single() else {
        return String::new();
    };
    let day = start.format("%a %-d %b").to_string();
    if event.all_day {
        return format!("{day}, all day");
    }
    format!("{day}, {}", format_time_range(event))
}

/// "in 5 min", "in 2 hr 10 min", "in 3 days".
pub fn format_wait(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match minutes {
        m if m < 60 => format!("in {m} min"),
        m if m < 24 * 60 => match m % 60 {
            0 => format!("in {} hr", m / 60),
            rest => format!("in {} hr {rest} min", m / 60),
        },
        m => format!("in {} days", m / (24 * 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::{format_wait, is_call_link, name_link};

    #[test]
    fn waits_read_naturally() {
        assert_eq!(format_wait(30), "in 1 min");
        assert_eq!(format_wait(17 * 60), "in 17 min");
        assert_eq!(format_wait(2 * 3600), "in 2 hr");
        assert_eq!(format_wait(2 * 3600 + 47 * 60), "in 2 hr 47 min");
        assert_eq!(format_wait(3 * 24 * 3600), "in 3 days");
    }

    #[test]
    fn call_links_are_named() {
        assert_eq!(
            name_link("https://example.zoom.us/j/1"),
            "Join Zoom meeting"
        );
        assert_eq!(name_link("https://meet.google.com/abc"), "Join Google Meet");
        assert_eq!(name_link("https://www.example.com/x"), "Open example.com");
        assert!(is_call_link("https://meet.google.com/abc"));
        assert!(is_call_link("https://us02web.zoom.us/j/1?pwd=x"));
        assert!(!is_call_link("https://example.com/"));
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
            assert_ne!(name_link(link), "Join Zoom meeting", "{link}");
        }
        assert_eq!(
            name_link("https://evil.example?zoom.us"),
            "Open evil.example"
        );
    }
}
