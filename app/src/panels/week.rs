//! The Week panel: seven days by the hour, all-day events along the top.

use calenbear_core::{
    find_week_start, layout_day, list_week_days, DaySpan, MergedEvent, Participation,
};
use chrono::{Datelike, Days, Local, NaiveDate, Timelike};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::panels::PanelActions;
use crate::store::CalendarStore;
use crate::theme::{self, faded, lifted, solid, tinted};
use crate::ui::{format_hour, format_time_range, measure, DateHeader};

const HOUR_HEIGHT: f32 = 48.;
const GUTTER_WIDTH: f32 = 52.;
const ALL_DAY_ROW_HEIGHT: f32 = 22.;
/// One line of text in an event box.
const EVENT_LINE_HEIGHT: f32 = 15.;
/// Narrower than this, an event's title stays on one line: wrapping would
/// break its words.
const MIN_WRAPPING_WIDTH: f32 = 64.;
/// The shortest an event is drawn, so it's still readable and clickable.
const MIN_EVENT_MINUTES: u32 = 20;
/// The hour the week opens scrolled to.
const MORNING_HOUR: f32 = 7.;
/// Narrower day columns than this put the weekday above the date.
const STACKED_HEADING_WIDTH: f32 = 84.;
/// Narrower than this, the weekday is a single letter.
const SINGLE_LETTER_WIDTH: f32 = 30.;

/// How big an event's box is drawn, in pixels.
#[derive(Clone, Copy)]
struct BoxShape {
    height: f32,
    width: f32,
    /// Whether it has the day to itself, nothing beside or over it.
    is_full_width: bool,
}

pub struct WeekPanel {
    store: Entity<CalendarStore>,
    week_start: NaiveDate,
    days: Vec<DaySpan>,
    hours_scroll: ScrollHandle,
    scrolled_to_morning: bool,
    size: Size<Pixels>,
    focus: FocusHandle,
    _store_changed: Subscription,
}

impl WeekPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let week_start = find_week_start(Local::now().date_naive());
        let store_changed = cx.observe(&store, |_, _, cx| cx.notify());
        let mut panel = Self {
            store,
            week_start,
            days: list_week_days(week_start, &Local),
            hours_scroll: ScrollHandle::new(),
            scrolled_to_morning: false,
            size: Size::default(),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        };
        panel.want_week(cx);
        panel
    }

    fn want_week(&mut self, cx: &mut Context<Self>) {
        let (starts_at, ends_at) = self.bounds();
        let viewer = cx.entity_id();
        self.store.update(cx, |store, cx| {
            store.want_dates(viewer, starts_at, ends_at, cx)
        });
    }

    fn bounds(&self) -> (i64, i64) {
        match (self.days.first(), self.days.last()) {
            (Some(first), Some(last)) => (first.starts_at, last.ends_at),
            _ => (0, 0),
        }
    }

    pub fn show_week_of(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        let week_start = find_week_start(date);
        if week_start == self.week_start {
            return;
        }
        self.week_start = week_start;
        self.days = list_week_days(week_start, &Local);
        self.want_week(cx);
        cx.notify();
    }

    fn title(&self) -> String {
        let first = self.week_start;
        let last = first.checked_add_days(Days::new(6)).unwrap_or(first);
        if first.month() == last.month() {
            first.format("%B %Y").to_string()
        } else if first.year() == last.year() {
            format!("{} – {}", first.format("%b"), last.format("%b %Y"))
        } else {
            format!("{} – {}", first.format("%b %Y"), last.format("%b %Y"))
        }
    }
}

impl PanelActions for WeekPanel {
    fn step(&mut self, step: i32, cx: &mut Context<Self>) {
        let date = match step {
            0 => Local::now().date_naive(),
            s if s < 0 => self
                .week_start
                .checked_sub_days(Days::new(7))
                .unwrap_or(self.week_start),
            _ => self
                .week_start
                .checked_add_days(Days::new(7))
                .unwrap_or(self.week_start),
        };
        self.show_week_of(date, cx);
    }
}

impl Focusable for WeekPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WeekPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Closed and opened again: it shows its dates again.
        if !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.want_week(cx);
        }
        let (starts_at, ends_at) = self.bounds();
        let store = self.store.read(cx);
        let visible = store.list_visible_between(starts_at, ends_at);
        let is_reading = store.is_reading_between(starts_at, ends_at);
        let failure = store
            .find_failure_between(starts_at, ends_at)
            .map(str::to_string);
        if !self.scrolled_to_morning && self.size.height > px(0.) {
            self.scrolled_to_morning = true;
            self.hours_scroll
                .set_offset(point(px(0.), px(-(MORNING_HOUR * HOUR_HEIGHT - 8.))));
        }
        let day_width = (f32::from(self.size.width) - GUTTER_WIDTH) / 7.;
        let this = cx.entity().downgrade();
        let header = DateHeader {
            title: self.title(),
            is_reading,
            period: "week",
        }
        .render(move |step, _, cx| {
            let _ = this.update(cx, |panel, cx| panel.step(step, cx));
        });
        let body = match failure {
            Some(message) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(solid(theme::MUTED))
                .child(format!("Couldn't read this week: {message}"))
                .into_any_element(),
            None => {
                let today = Local::now().date_naive();
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_headings(today, day_width))
                    .children(self.render_all_day_row(&visible, cx))
                    .child(self.render_hours(&visible, today, day_width, cx))
                    .into_any_element()
            }
        };
        let this = cx.entity().downgrade();
        crate::panels::panel_root(&self.focus, "week-panel")
            .child(measure(move |size, cx| {
                let _ = this.update(cx, |panel, cx| {
                    if panel.size != size {
                        panel.size = size;
                        cx.notify();
                    }
                });
            }))
            .child(header)
            .child(body)
    }
}

impl WeekPanel {
    /// "Mon 14" side by side, or stacked when the panel is too narrow for that.
    fn render_headings(&self, today: NaiveDate, day_width: f32) -> impl IntoElement {
        let is_stacked = day_width < STACKED_HEADING_WIDTH;
        div()
            .flex()
            .flex_none()
            .h(px(36.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(div().w(px(GUTTER_WIDTH)).flex_none())
            .children(self.days.iter().map(|day| {
                let is_today = day.date == today;
                let weekday = if day_width < SINGLE_LETTER_WIDTH {
                    day.date.format("%a").to_string().chars().take(1).collect()
                } else {
                    day.date.format("%a").to_string()
                };
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .when(is_stacked, |d| d.flex_col().text_xs().line_height(px(14.)))
                    .items_center()
                    .justify_center()
                    .gap(px(if is_stacked { 1. } else { 6. }))
                    .border_l_1()
                    .border_color(solid(theme::LINE))
                    .text_color(solid(if is_today { theme::TEXT } else { theme::MUTED }))
                    .child(weekday)
                    .child(
                        div()
                            .px(px(if is_stacked { 5. } else { 6. }))
                            .py(px(if is_stacked { 0. } else { 1. }))
                            .rounded(px(10.))
                            .when(is_today, |d| {
                                d.bg(solid(theme::ACCENT)).text_color(solid(0xFFFFFF))
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(day.date.day().to_string()),
                    )
            }))
    }

    fn render_all_day_row(
        &self,
        visible: &[MergedEvent],
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let per_day: Vec<Vec<&MergedEvent>> = self
            .days
            .iter()
            .map(|day| {
                visible
                    .iter()
                    .filter(|e| {
                        e.shown.all_day
                            && e.shown.starts_at < day.ends_at
                            && e.shown.ends_at > day.starts_at
                    })
                    .collect()
            })
            .collect();
        let most = per_day.iter().map(Vec::len).max().unwrap_or(0);
        if most == 0 {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_none()
                .h(px(most as f32 * ALL_DAY_ROW_HEIGHT + 6.))
                .border_b_1()
                .border_color(solid(theme::LINE))
                .child(
                    div()
                        .w(px(GUTTER_WIDTH))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .pr(px(8.))
                        .pt(px(4.))
                        .text_xs()
                        .text_color(solid(theme::FAINT))
                        .child("all day"),
                )
                .children(per_day.into_iter().map(|events| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .p(px(2.))
                        .border_l_1()
                        .border_color(solid(theme::LINE))
                        .children(
                            events
                                .into_iter()
                                .map(|event| self.render_all_day_chip(event, cx)),
                        )
                })),
        )
    }

    fn render_all_day_chip(&self, event: &MergedEvent, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let color = store.find_color(&event.shown.calendar_id);
        let is_picked = store.is_picked(&event.shown.id);
        let picked = event.clone();
        let store = self.store.clone();
        div()
            .id(SharedString::from(format!("all-day-{}", event.shown.id)))
            .h(px(ALL_DAY_ROW_HEIGHT - 2.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(4.))
            .bg(faded(color, if is_picked { 0x80 } else { 0x40 }))
            .text_xs()
            .text_color(lifted(color))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.pick(Some(picked.clone()), cx));
            })
            .child(div().truncate().child(event.shown.title.clone()))
    }

    fn render_hours(
        &self,
        visible: &[MergedEvent],
        today: NaiveDate,
        day_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let gutter = div()
            .relative()
            .w(px(GUTTER_WIDTH))
            .flex_none()
            .h_full()
            .children((1..24).map(|hour| {
                div()
                    .absolute()
                    .top(px(hour as f32 * HOUR_HEIGHT - 7.))
                    .right(px(8.))
                    .text_xs()
                    .text_color(solid(theme::FAINT))
                    .child(format_hour(hour))
            }));
        let columns: Vec<AnyElement> = self
            .days
            .iter()
            .map(|day| {
                self.render_day_column(visible, day, day.date == today, day_width, cx)
                    .into_any_element()
            })
            .collect();
        div()
            .id("hours")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.hours_scroll)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .h(px(24. * HOUR_HEIGHT))
                    .child(gutter)
                    .children(columns),
            )
    }

    fn render_day_column(
        &self,
        visible: &[MergedEvent],
        day: &DaySpan,
        is_today: bool,
        day_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let timed: Vec<&MergedEvent> = visible.iter().filter(|e| !e.shown.all_day).collect();
        let spans: Vec<(i64, i64)> = timed
            .iter()
            .map(|e| (e.shown.starts_at, e.shown.ends_at))
            .collect();
        let placed = layout_day(&spans, day, &Local, MIN_EVENT_MINUTES);
        let hour_lines = (1..24).map(|hour| {
            div()
                .absolute()
                .top(px(hour as f32 * HOUR_HEIGHT))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(solid(theme::HOUR_LINE))
        });
        let boxes: Vec<AnyElement> = placed
            .into_iter()
            .map(|p| {
                let event = timed[p.index];
                let top = p.start_minute as f32 / 60. * HOUR_HEIGHT;
                let height = (p.end_minute - p.start_minute) as f32 / 60. * HOUR_HEIGHT;
                let shape = BoxShape {
                    height,
                    width: p.width * day_width - 2.,
                    is_full_width: p.width > 0.99,
                };
                // A frame in the window's colour keeps stacked boxes apart.
                div()
                    .absolute()
                    .top(px(top))
                    .h(px(height))
                    .left(relative(p.left))
                    .w(relative(p.width))
                    .p(px(1.))
                    .rounded(px(6.))
                    .bg(solid(theme::WINDOW))
                    .child(self.render_event_box(event, shape, cx))
                    .into_any_element()
            })
            .collect();
        let now_line = is_today.then(|| {
            let now = Local::now();
            let minutes = now.hour() as f32 * 60. + now.minute() as f32;
            div()
                .absolute()
                .top(px(minutes / 60. * HOUR_HEIGHT - 1.))
                .left_0()
                .right_0()
                .h(px(2.))
                .bg(solid(theme::ACCENT))
        });
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(solid(theme::LINE))
            .when(is_today, |c| c.bg(faded(0xFFFFFF, 0x05)))
            .children(hour_lines)
            .children(boxes)
            .children(now_line)
    }

    fn render_event_box(
        &self,
        event: &MergedEvent,
        shape: BoxShape,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.read(cx);
        let color = store.find_color(&event.shown.calendar_id);
        let is_picked = store.is_picked(&event.shown.id);
        let is_unanswered = matches!(
            event.participation,
            Participation::Pending | Participation::Tentative
        );
        let is_done = event.shown.ends_at <= Local::now().timestamp();
        let fill = match (is_picked, is_unanswered) {
            (true, _) => 0x80,
            (false, true) => 0x24,
            (false, false) => 0x40,
        };
        let other_calendars: Vec<u32> = event
            .calendar_ids
            .iter()
            .skip(1)
            .map(|id| store.find_color(id))
            .collect();
        // Titles wrap rather than shrinking to "Desi…", unless the box is
        // too narrow for whole words. The time goes underneath when there's
        // a line to spare, and a box sharing its hour gives that line to
        // the title first.
        let lines = ((shape.height - 6.) / EVENT_LINE_HEIGHT).floor().max(1.) as usize;
        let wraps = shape.width >= MIN_WRAPPING_WIDTH;
        let shows_time = lines >= 3 || (lines == 2 && (shape.is_full_width || !wraps));
        let title_lines = if shows_time { lines - 1 } else { lines };
        let title_row = div()
            .flex()
            .items_start()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(EVENT_LINE_HEIGHT))
                    .map(|title| {
                        if wraps && title_lines > 1 {
                            title.line_clamp(title_lines)
                        } else {
                            title.truncate()
                        }
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(event.shown.title.clone()),
            )
            .children(other_calendars.into_iter().map(|c| {
                div()
                    .mt(px(4.))
                    .size(px(6.))
                    .flex_none()
                    .rounded_full()
                    .bg(solid(c))
            }));
        let picked = event.clone();
        let store = self.store.clone();
        div()
            .id(SharedString::from(format!("event-{}", event.shown.id)))
            .size_full()
            .overflow_hidden()
            .rounded(px(5.))
            .border_l(px(3.))
            .border_color(solid(color))
            .bg(tinted(color, fill))
            .px(px(5.))
            .py(px(2.))
            .text_xs()
            .text_color(lifted(color))
            .cursor_pointer()
            // Finished events fade, so what's left of the day stands out.
            .when(is_done && !is_picked, |b| b.opacity(0.45))
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.pick(Some(picked.clone()), cx));
            })
            .child(title_row)
            .when(shows_time, |b| {
                b.child(
                    div()
                        .opacity(0.8)
                        .line_height(px(EVENT_LINE_HEIGHT))
                        .truncate()
                        .child(format_time_range(&event.shown)),
                )
            })
    }
}
