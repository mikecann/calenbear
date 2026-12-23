//! Bits every panel uses: buttons, tips, the date header, measuring a
//! panel, and wording times and links.

use calenbear_core::{
    find_call_service, find_link_host, is_web_address, CalendarEvent, CallService,
};
use chrono::{Local, TimeZone, Timelike};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::motion::{Feel, Glide};
use crate::theme::{self, solid};

/// A dated panel's title, sliding from the last one to this.
pub struct TitleSlide {
    now: String,
    before: Option<String>,
    /// Which way it came: 1 forwards in time, -1 back.
    turn: f32,
    through: Glide,
}

impl TitleSlide {
    /// Pixels a title slides by.
    const TRAVEL: f32 = 26.;

    pub fn new(title: String) -> Self {
        Self {
            now: title,
            before: None,
            turn: 1.,
            through: Glide::at_rest(1.),
        }
    }

    pub fn show(&mut self, title: String, turn: f32) {
        if title == self.now {
            return;
        }
        self.before = Some(std::mem::replace(&mut self.now, title));
        self.turn = turn;
        self.through.put(0.);
        self.through.aim(1.);
    }

    /// Whether it's still sliding.
    pub fn step(&mut self, seconds: f64) -> bool {
        self.through.step(Feel::SLIDE, seconds, 0.004)
    }

    fn render(&self) -> impl IntoElement {
        let through = self.through.at() as f32;
        let line = |text: String, shift: f32, opacity: f32| {
            div()
                .absolute()
                .top_0()
                .left(px(shift))
                .right_0()
                .truncate()
                .opacity(opacity)
                .child(text)
        };
        let before = self
            .before
            .clone()
            .filter(|_| through < 1.)
            .map(|before| line(before, -self.turn * Self::TRAVEL * through, 1. - through));
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .line_height(px(26.))
            .overflow_hidden()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .children(before)
            .child(line(
                self.now.clone(),
                self.turn * Self::TRAVEL * (1. - through),
                through,
            ))
    }
}

/// The header along the top of a dated panel: what it shows, a note while
/// reading, and ‹ Today ›.
pub struct DateHeader<'a> {
    pub title: &'a TitleSlide,
    pub is_reading: bool,
    pub period: &'static str,
}

pub const DATE_HEADER_HEIGHT: f32 = 40.;

impl DateHeader<'_> {
    /// `on_move` gets -1, 0 (today) or 1.
    pub fn render(self, on_move: impl Fn(i32, &mut Window, &mut App) + 'static) -> Div {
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
            .child(self.title.render())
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
        .active(|b| b.bg(solid(0x34363F)))
        .tooltip(move |_, cx| cx.new(|_| TipText(tip.clone())).into())
        .on_click(move |_, window, cx| on_press(window, cx))
        .child(label)
}

/// Draws nothing, and tells `on_bounds` where in the window it was laid
/// out, each frame, for panels that lay out by their own size.
pub fn measure(on_bounds: impl Fn(Bounds<Pixels>, &mut App) + 'static) -> impl IntoElement {
    canvas(move |bounds, _, cx| on_bounds(bounds, cx), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Remembers where in the window something was last drawn, for flying it
/// somewhere else.
#[derive(Clone, Default)]
pub struct Whereabouts(std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>);

impl Whereabouts {
    pub fn get(&self) -> Option<Bounds<Pixels>> {
        self.0.get()
    }

    /// Goes inside what's to be remembered.
    pub fn track(&self) -> impl IntoElement {
        let seen = self.0.clone();
        measure(move |bounds, _| seen.set(Some(bounds)))
    }
}

/// A shadow under something `lift`ed (0 to 1).
pub fn cast_shadow(lift: f32) -> Vec<BoxShadow> {
    if lift < 0.02 {
        return Vec::new();
    }
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.55 * lift),
        offset: point(px(0.), px(2. + 6. * lift)),
        blur_radius: px(6. + 16. * lift),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// An event's whole title, when it is and where, for one squashed small.
pub struct EventTip {
    pub title: String,
    pub when: String,
    pub place: Option<String>,
}

impl EventTip {
    pub fn new(event: &CalendarEvent) -> Self {
        Self {
            title: event.title.clone(),
            when: format_when(event),
            place: event
                .location
                .clone()
                .filter(|place| !place.trim().is_empty() && !is_web_address(place)),
        }
    }
}

impl Render for EventTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(320.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(7.))
            .bg(solid(theme::RAISED))
            .border_1()
            .border_color(solid(0x3B3D45))
            .text_xs()
            .text_color(solid(theme::MUTED))
            .child(
                div()
                    .text_color(solid(theme::TEXT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .child(self.when.clone())
            .children(self.place.clone())
    }
}

pub struct TipText(pub String);

impl Render for TipText {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(420.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(solid(theme::RAISED))
            .border_1()
            .border_color(solid(theme::LINE))
            .text_xs()
            .text_color(solid(theme::TEXT))
            .child(self.0.clone())
    }
}

pub fn name_link(url: &str) -> String {
    match find_call_service(url) {
        Some(CallService::Zoom) => "Join Zoom meeting".into(),
        Some(CallService::GoogleMeet) => "Join Google Meet".into(),
        Some(CallService::Teams) => "Join Teams meeting".into(),
        Some(CallService::Whereby) | None => format!("Open {}", find_link_host(url)),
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

/// "3:00 pm", for a time in unix seconds.
pub fn format_clock_at(unix: i64) -> String {
    Local
        .timestamp_opt(unix, 0)
        .single()
        .map(format_clock_with_half)
        .unwrap_or_default()
}

/// "Thu 3:00 pm".
pub fn format_moment(unix: i64) -> String {
    Local
        .timestamp_opt(unix, 0)
        .single()
        .map(|at| format!("{} {}", at.format("%a"), format_clock_with_half(at)))
        .unwrap_or_default()
}

/// "3:00 – 4:30 pm".
pub fn format_span((starts_at, ends_at): (i64, i64)) -> String {
    let (Some(start), Some(end)) = (
        Local.timestamp_opt(starts_at, 0).single(),
        Local.timestamp_opt(ends_at, 0).single(),
    ) else {
        return String::new();
    };
    let suffix = if end.hour() < 12 { "am" } else { "pm" };
    format!("{} – {} {suffix}", format_clock(start), format_clock(end))
}

/// "3:00 – 4:30": the am or pm left to the hours down the side.
pub fn format_tight_span((starts_at, ends_at): (i64, i64)) -> String {
    match (
        Local.timestamp_opt(starts_at, 0).single(),
        Local.timestamp_opt(ends_at, 0).single(),
    ) {
        (Some(start), Some(end)) => format!("{} – {}", format_clock(start), format_clock(end)),
        _ => String::new(),
    }
}

pub fn format_time_range(event: &CalendarEvent) -> String {
    format_span((event.starts_at, event.ends_at))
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

/// "1 hr 57 min", "2 hr", "20 min".
pub fn format_length(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} hr"),
        (h, m) => format!("{h} hr {m} min"),
    }
}

/// "in 5 min", "in 2 hr 10 min", "in 3 days".
pub fn format_wait(seconds: i64) -> String {
    let minutes = (seconds + 59) / 60;
    match minutes {
        m if m < 24 * 60 => format!("in {}", format_length(seconds)),
        m => format!("in {} days", m / (24 * 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::{format_wait, name_link};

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
        assert_eq!(
            name_link("https://meet.google.com/abc-defg-hij"),
            "Join Google Meet"
        );
        assert_eq!(name_link("https://zoom.us/download"), "Open zoom.us");
        assert_eq!(name_link("https://www.example.com/x"), "Open example.com");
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
            assert_ne!(name_link(link), "Join Zoom meeting", "{link}");
        }
        assert_eq!(
            name_link("https://evil.example?zoom.us"),
            "Open evil.example"
        );
    }
}
