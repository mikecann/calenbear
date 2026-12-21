//! The Upcoming panel: the next two weeks as a list, by day, with how long
//! until each thing and a Join button for calls.

use calenbear_core::{
    list_days, list_note_links, list_upcoming, parse_notes, DaySpan, MergedEvent,
};
use chrono::{Local, NaiveDate, TimeZone};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::panels::{panel_root, render_empty_state, PanelActions};
use crate::store::CalendarStore;
use crate::theme::{self, faded, solid};
use crate::ui::{
    find_event_link, format_clock, format_clock_with_half, format_wait, is_call_link,
    is_web_address,
};

const DAYS_AHEAD: u64 = 14;

pub struct UpcomingPanel {
    store: Entity<CalendarStore>,
    /// The first day of the dates last asked of the store.
    wanted_from: Option<NaiveDate>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _store_changed: Subscription,
}

impl UpcomingPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let store_changed = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            wanted_from: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        }
    }
}

impl PanelActions for UpcomingPanel {
    fn step(&mut self, step: i32, cx: &mut Context<Self>) {
        if step == 0 {
            self.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        }
    }
}

impl Focusable for UpcomingPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UpcomingPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Local::now();
        let today = now.date_naive();
        let days = list_days(today, DAYS_AHEAD, &Local);
        let (Some(first), Some(last)) = (days.first().copied(), days.last().copied()) else {
            return panel_root(&self.focus, "upcoming-panel");
        };
        // The dates move on at midnight; and closed and opened again, it
        // shows them again.
        if self.wanted_from != Some(today) || !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.wanted_from = Some(today);
            let viewer = cx.entity_id();
            self.store.update(cx, |store, cx| {
                store.want_dates(viewer, first.starts_at, last.ends_at, cx)
            });
        }
        let store = self.store.read(cx);
        let visible = store.list_visible_between(first.starts_at, last.ends_at);
        let is_reading = store.is_reading_between(first.starts_at, last.ends_at);
        let grouped = list_upcoming(&visible, &days, now.timestamp());
        // The next thing today that hasn't started: what to be ready for.
        let next_id = grouped
            .first()
            .filter(|group| group.day == 0)
            .and_then(|group| {
                group
                    .events
                    .iter()
                    .map(|i| &visible[*i])
                    .find(|e| !e.shown.all_day && e.shown.starts_at > now.timestamp())
            })
            .map(|e| e.shown.id.clone());
        let root = panel_root(&self.focus, "upcoming-panel");
        if grouped.is_empty() {
            let message = if is_reading {
                "Reading…"
            } else {
                "Nothing in the next two weeks."
            };
            return root.child(render_empty_state(message));
        }
        let sections: Vec<AnyElement> = grouped
            .iter()
            .filter_map(|group| {
                let day = days.get(group.day)?;
                let rows: Vec<AnyElement> = group
                    .events
                    .iter()
                    .map(|i| {
                        let event = &visible[*i];
                        let is_next = next_id.as_deref() == Some(event.shown.id.as_str());
                        self.render_row(event, day, now.timestamp(), is_next, cx)
                            .into_any_element()
                    })
                    .collect();
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .child(render_day_heading(day.date, group.day))
                        .children(rows)
                        .into_any_element(),
                )
            })
            .collect();
        root.child(
            div()
                .id("upcoming-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .pb(px(12.))
                .children(sections),
        )
    }
}

fn render_day_heading(date: NaiveDate, offset: usize) -> impl IntoElement {
    let day = date.format("%a %-d %b").to_string();
    let (label, color) = match offset {
        0 => (format!("Today · {day}"), theme::ACCENT),
        1 => (format!("Tomorrow · {day}"), theme::MUTED),
        _ => (day, theme::MUTED),
    };
    div()
        .px(px(14.))
        .pt(px(12.))
        .pb(px(4.))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(solid(color))
        .child(label)
}

impl UpcomingPanel {
    fn render_row(
        &self,
        event: &MergedEvent,
        day: &DaySpan,
        now: i64,
        is_next: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.read(cx);
        let shown = &event.shown;
        let color = store.find_color(&shown.calendar_id);
        let is_picked = store.is_picked(&shown.id);
        let at = |seconds: i64| Local.timestamp_opt(seconds, 0).single();
        let (time, until) = if shown.all_day {
            ("all day".to_string(), None)
        } else if shown.starts_at < day.starts_at {
            (
                "now".to_string(),
                at(shown.ends_at).map(format_clock_with_half),
            )
        } else {
            (
                at(shown.starts_at).map(format_clock).unwrap_or_default(),
                at(shown.ends_at).map(format_clock_with_half),
            )
        };
        let notes = shown.notes.as_deref().map(parse_notes).unwrap_or_default();
        let link = find_event_link(shown, list_note_links(&notes)).filter(|url| is_call_link(url));
        let place = shown
            .location
            .clone()
            .filter(|l| !l.trim().is_empty() && !is_web_address(l));
        let is_on = shown.starts_at <= now && now < shown.ends_at;
        let note = if shown.all_day {
            let last_day = at(shown.ends_at - 1).map(|d| d.date_naive());
            last_day
                .filter(|last| *last > day.date)
                .map(|last| format!("until {}", last.format("%a %-d %b")))
                .or(place)
        } else if is_on {
            Some(format!("now · ends {}", format_wait(shown.ends_at - now)))
        } else if shown.starts_at - now < 24 * 3600 {
            Some(match place {
                Some(place) => format!("{} · {place}", format_wait(shown.starts_at - now)),
                None => format_wait(shown.starts_at - now),
            })
        } else {
            place
        };
        let picked = event.clone();
        let store = self.store.clone();
        div()
            .id(SharedString::from(format!("upcoming-{}", shown.id)))
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(14.))
            .py(px(6.))
            .border_l_2()
            .border_color(if is_next {
                solid(theme::ACCENT)
            } else {
                faded(0, 0)
            })
            .when(is_next, |row| row.bg(faded(theme::ACCENT, 0x12)))
            .when(is_picked, |row| row.bg(faded(color, 0x30)))
            .cursor_pointer()
            .hover(|row| row.bg(solid(theme::HOVER)))
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.pick(Some(picked.clone()), cx));
            })
            .child(
                div()
                    .w(px(56.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(div().text_sm().text_color(solid(theme::MUTED)).child(time))
                    .children(
                        until.map(|until| {
                            div().text_xs().text_color(solid(theme::FAINT)).child(until)
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(3.))
                    .flex_none()
                    .self_stretch()
                    .rounded(px(2.))
                    .bg(solid(color)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(shown.title.clone()),
                    )
                    .children(note.map(|note| {
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(solid(theme::MUTED))
                            .child(note)
                    })),
            )
            .children(link.map(|url| {
                div()
                    .id(SharedString::from(format!("join-{}", shown.id)))
                    .flex_none()
                    .mt(px(1.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(solid(0x2B4FA8))
                    .hover(|b| b.bg(solid(0x3460C4)))
                    .text_xs()
                    .text_color(solid(0xFFFFFF))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    })
                    .child("Join")
            }))
    }
}
