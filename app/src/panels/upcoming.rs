//! The Upcoming panel: the next two weeks as a list, by day, with how long
//! until each thing and a Join button for calls. What's on now fills up as
//! it goes, and the list closes up behind what's over.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use calenbear_core::{
    find_event_link, find_warmth, is_call_link, is_web_address, list_days, list_note_links,
    list_upcoming, parse_notes, DaySpan, MergedEvent,
};
use chrono::{Local, NaiveDate, TimeZone};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::motion::{Actor, Closeness, Cue, FrameClock, Manner, Spot, Stage};
use crate::panels::{panel_root, render_empty_state, PanelActions};
use crate::store::CalendarStore;
use crate::theme::{self, faded, solid};
use crate::ui::{format_clock, format_clock_with_half, format_length, format_wait, Whereabouts};

const DAYS_AHEAD: u64 = 14;
const HEADING_HEIGHT: f64 = 36.;
/// A row with a time under its time, or a note under its title.
const ROW_HEIGHT: f64 = 55.;
const SHORT_ROW_HEIGHT: f64 = 35.;

/// Tells rows apart from frame to frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Day(NaiveDate),
    /// An event, and which of its rows this is.
    Event(String, usize),
}

enum Row {
    Day { label: String, color: u32 },
    Event(Box<EventRow>),
}

struct EventRow {
    event: MergedEvent,
    color: u32,
    time: String,
    until: Option<String>,
    note: Option<String>,
    join: Option<String>,
    /// How close the call is, 0 to 1.
    warmth: f32,
    /// How far through it is, while it's on.
    through: Option<f32>,
    is_next: bool,
}

pub struct UpcomingPanel {
    store: Entity<CalendarStore>,
    /// The first day of the dates last asked of the store.
    wanted_from: Option<NaiveDate>,
    rows: Stage<RowKey, Rc<Row>>,
    /// How tall the whole list is.
    height: f64,
    is_stale: bool,
    is_reading: bool,
    hovered: Option<RowKey>,
    clock: FrameClock,
    scroll: ScrollHandle,
    focus: FocusHandle,
    _store_changed: Subscription,
}

impl UpcomingPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let store_changed = cx.observe(&store, |panel, _, cx| {
            panel.is_stale = true;
            cx.notify();
        });
        Self {
            store,
            wanted_from: None,
            rows: Stage::new(Closeness {
                across: 0.01,
                down: 0.3,
            }),
            height: 0.,
            is_stale: true,
            is_reading: false,
            hovered: None,
            clock: FrameClock::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        }
    }

    /// Works the list out again, and sends every row to where it should be.
    fn arrange(&mut self, days: &[DaySpan], is_still: bool, cx: &App) {
        let (Some(first), Some(last)) = (days.first(), days.last()) else {
            return;
        };
        let store = self.store.read(cx);
        let now = Local::now().timestamp();
        let visible = store.list_visible_between(first.starts_at, last.ends_at);
        self.is_reading = store.is_reading_between(first.starts_at, last.ends_at);
        let mut cues = Vec::new();
        let mut top = 0.;
        let mut seen: HashMap<String, usize> = HashMap::new();
        for (key, row) in list_rows(store, &visible, days, now) {
            let key = match key {
                RowKey::Event(id, _) => {
                    let nth = seen.entry(id.clone()).or_default();
                    *nth += 1;
                    RowKey::Event(id, *nth)
                }
                key => key,
            };
            let height = match &row {
                Row::Day { .. } => HEADING_HEIGHT,
                Row::Event(row) if row.until.is_some() || row.note.is_some() => ROW_HEIGHT,
                Row::Event(_) => SHORT_ROW_HEIGHT,
            };
            cues.push(Cue {
                key,
                item: Rc::new(row),
                spot: Spot {
                    left: 0.,
                    top,
                    width: 1.,
                    height,
                },
                scene: 0,
                manner: Manner::Drop,
            });
            top += height;
        }
        self.height = top;
        self.rows.cue(cues, &[0], is_still, |_| Manner::Drop);
    }

    fn hover(&mut self, key: &RowKey, is_over: bool, cx: &mut Context<Self>) {
        // Leaving one after going onto another leaves the other be.
        if is_over || self.hovered.as_ref() == Some(key) {
            self.hovered = is_over.then(|| key.clone());
            cx.notify();
        }
    }
}

/// The list from top to bottom: each day's heading, then what's on it.
fn list_rows(
    store: &CalendarStore,
    visible: &[MergedEvent],
    days: &[DaySpan],
    now: i64,
) -> Vec<(RowKey, Row)> {
    let grouped = list_upcoming(visible, days, now);
    // The next thing today that hasn't started: what to be ready for.
    let next_id = grouped
        .first()
        .filter(|group| group.day == 0)
        .and_then(|group| {
            group
                .events
                .iter()
                .map(|i| &visible[*i])
                .find(|e| !e.shown.all_day && e.shown.starts_at > now)
        })
        .map(|e| e.shown.id.clone());
    let is_all_done = days.first().is_some_and(|today| {
        let mut todays = visible
            .iter()
            .filter(|e| !e.shown.all_day && e.shown.starts_at < today.ends_at)
            .peekable();
        todays.peek().is_some() && todays.all(|e| e.shown.ends_at <= now)
    });
    let mut rows = Vec::new();
    // Nothing left today at all: say so rather than starting at tomorrow.
    if is_all_done && grouped.first().is_none_or(|group| group.day != 0) {
        rows.extend(days.first().map(|day| create_day_row(day.date, 0, true)));
    }
    for group in grouped {
        let Some(day) = days.get(group.day) else {
            continue;
        };
        rows.push(create_day_row(
            day.date,
            group.day,
            is_all_done && group.day == 0,
        ));
        for index in group.events {
            let event = &visible[index];
            let is_next = next_id.as_deref() == Some(event.shown.id.as_str());
            rows.push((
                RowKey::Event(store.find_box_id(event), 0),
                Row::Event(Box::new(create_event_row(store, event, day, now, is_next))),
            ));
        }
    }
    rows
}

fn create_day_row(date: NaiveDate, offset: usize, is_all_done: bool) -> (RowKey, Row) {
    let day = date.format("%a %-d %b").to_string();
    let (label, color) = match offset {
        0 if is_all_done => (format!("Today · {day} · all done"), theme::ACCENT),
        0 => (format!("Today · {day}"), theme::ACCENT),
        1 => (format!("Tomorrow · {day}"), theme::MUTED),
        _ => (day, theme::MUTED),
    };
    (RowKey::Day(date), Row::Day { label, color })
}

fn create_event_row(
    store: &CalendarStore,
    event: &MergedEvent,
    day: &DaySpan,
    now: i64,
    is_next: bool,
) -> EventRow {
    let shown = &event.shown;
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
    let join = find_event_link(shown, list_note_links(&notes)).filter(|url| is_call_link(url));
    let place = shown
        .location
        .clone()
        .filter(|l| !l.trim().is_empty() && !is_web_address(l));
    let is_on = !shown.all_day && shown.starts_at <= now && now < shown.ends_at;
    let note = if shown.all_day {
        let last_day = at(shown.ends_at - 1).map(|d| d.date_naive());
        last_day
            .filter(|last| *last > day.date)
            .map(|last| format!("until {}", last.format("%a %-d %b")))
            .or(place)
    } else if is_on {
        Some(format!("now · {} left", format_length(shown.ends_at - now)))
    } else if shown.starts_at - now < 24 * 3600 {
        Some(match place {
            Some(place) => format!("{} · {place}", format_wait(shown.starts_at - now)),
            None => format_wait(shown.starts_at - now),
        })
    } else {
        place
    };
    let lasts = (shown.ends_at - shown.starts_at).max(1) as f32;
    EventRow {
        color: store.find_color(&shown.calendar_id),
        time,
        until,
        note,
        warmth: if shown.all_day {
            0.
        } else {
            find_warmth(shown.starts_at, shown.ends_at, now)
        },
        join,
        through: is_on.then(|| (now - shown.starts_at) as f32 / lasts),
        is_next,
        event: event.clone(),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let today = Local::now().date_naive();
        let days = list_days(today, DAYS_AHEAD, &Local);
        // The dates move on at midnight; and closed and opened again, it
        // shows them again.
        if self.wanted_from != Some(today) || !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.wanted_from = Some(today);
            self.is_stale = true;
            let viewer = cx.entity_id();
            if let (Some(first), Some(last)) = (days.first(), days.last()) {
                self.store.update(cx, |store, cx| {
                    store.want_dates(viewer, first.starts_at, last.ends_at, cx)
                });
            }
        }
        let is_still = cx.reduce_motion();
        // With Reduce Motion everything has long since arrived.
        let seconds = if is_still {
            60.
        } else {
            self.clock.tick(Instant::now())
        };
        if self.is_stale {
            self.is_stale = false;
            self.arrange(&days, is_still, cx);
        }
        let store = self.store.read(cx);
        let hovered = &self.hovered;
        self.rows.lift(|key, row| match row.as_ref() {
            Row::Event(row) if store.is_picked(&row.event.shown.id) => 1.,
            Row::Event(_) if hovered.as_ref() == Some(key) => 0.5,
            _ => 0.,
        });
        if self.rows.step(seconds, |_| false) {
            window.request_animation_frame();
        }

        let root = panel_root(&self.focus, "upcoming-panel");
        if self.height == 0. {
            let message = if self.is_reading {
                "Reading…"
            } else {
                "Nothing in the next two weeks."
            };
            return root.child(render_empty_state(message));
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        for (key, actor) in self.rows.list(0, |_, _| false) {
            rows.push(self.render_row(key, actor, cx));
        }
        root.child(
            div()
                .id("upcoming-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(self.height as f32 + 12.))
                        .children(rows),
                ),
        )
    }
}

impl UpcomingPanel {
    fn render_row(
        &self,
        key: &RowKey,
        actor: &Actor<Rc<Row>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let here = actor.presence.at() as f32;
        let place = |row: Stateful<Div>| {
            row.absolute()
                .top(px(actor.top.at() as f32))
                // Comes in from the side it goes off to.
                .left(px((here - 1.) * 18.))
                .w_full()
                .h(px(actor.height.at() as f32))
                .overflow_hidden()
                .opacity(actor.opacity())
        };
        match actor.item.as_ref() {
            Row::Day { label, color } => {
                let id = SharedString::from(format!("upcoming-day-{label}"));
                place(div().id(id))
                    .px(px(14.))
                    .pt(px(12.))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(solid(*color))
                    .child(label.clone())
                    .into_any_element()
            }
            Row::Event(row) => {
                let id = SharedString::from(format!("upcoming-{key:?}"));
                self.fill_event_row(place(div().id(id)), key, row, actor.lift.at() as f32, cx)
                    .into_any_element()
            }
        }
    }

    fn fill_event_row(
        &self,
        place: Stateful<Div>,
        key: &RowKey,
        row: &EventRow,
        lift: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = &row.event.shown;
        let color = row.color;
        let is_picked = self.store.read(cx).is_picked(&shown.id);
        let picked = row.event.clone();
        let hover_key = key.clone();
        let store = self.store.clone();
        let seen = Whereabouts::default();
        place
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(14.))
            .py(px(6.))
            .border_l_2()
            .border_color(if row.is_next {
                solid(theme::ACCENT)
            } else {
                faded(0, 0)
            })
            .when(row.is_next, |r| r.bg(faded(theme::ACCENT, 0x12)))
            .when(lift > 0.02, |r| {
                r.bg(if is_picked {
                    faded(color, (48. * lift.clamp(0., 1.)) as u8)
                } else {
                    faded(0xFFFFFF, (36. * lift.clamp(0., 1.)) as u8)
                })
            })
            .cursor_pointer()
            .child(seen.track())
            .on_hover(cx.listener(move |panel, is_over: &bool, _, cx| {
                panel.hover(&hover_key, *is_over, cx);
            }))
            .on_click(move |_, _, cx| {
                let from = seen.get();
                store.update(cx, |store, cx| {
                    store.pick(Some(picked.clone()), from, cx);
                    store.reveal(&picked, cx);
                });
            })
            .child(
                div()
                    .w(px(56.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(
                        div()
                            .text_sm()
                            .text_color(solid(theme::MUTED))
                            .child(row.time.clone()),
                    )
                    .children(
                        row.until.clone().map(|until| {
                            div().text_xs().text_color(solid(theme::FAINT)).child(until)
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(3. + 3. * lift.clamp(0., 0.7)))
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
                    .children(row.note.clone().map(|note| {
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(solid(theme::MUTED))
                            .child(note)
                    })),
            )
            .children(row.join.clone().map(|url| {
                div()
                    .id("join")
                    .relative()
                    .overflow_hidden()
                    .flex_none()
                    .mt(px(1.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(solid(theme::JOIN))
                    .hover(|b| b.bg(solid(theme::JOIN_HOVER)))
                    .text_xs()
                    .text_color(solid(0xFFFFFF))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    })
                    .child(render_warmth(row.warmth))
                    .child(div().relative().child("Join"))
            }))
            .children(row.through.map(|through| {
                div()
                    .absolute()
                    .left(px(80.))
                    .right(px(14.))
                    .bottom(px(3.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(solid(theme::LINE))
                    .child(
                        div()
                            .h_full()
                            .w(relative(through.clamp(0., 1.)))
                            .rounded_full()
                            .bg(solid(color)),
                    )
            }))
    }
}

/// A Join button filling up as its call gets close (`warmth`, 0 to 1).
pub fn render_warmth(warmth: f32) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(relative(warmth))
        .bg(solid(theme::ACCENT))
}
