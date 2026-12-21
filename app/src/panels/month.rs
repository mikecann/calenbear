//! The Month panel: the month's weeks as rows, all-day and multi-day events
//! as bars across their days, timed ones as lines, "+N more" where a day is
//! full. Clicking a day shows its week in a Week panel.

use calenbear_core::{
    find_day_progress, find_finished_to_hide, find_next_up, fit_row, format_starts_in,
    get_local_midnight, list_month_weeks, list_week_days, place_in_lanes, DaySpan, MergedEvent,
    RowSpan,
};
use chrono::{Datelike, Days, Local, Months, NaiveDate, TimeZone};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::panels::{panel_root, PanelActions};
use crate::store::CalendarStore;
use crate::theme::{self, faded, lifted, solid};
use crate::ui::{format_clock, measure, DateHeader, DATE_HEADER_HEIGHT};

const WEEKDAYS_HEIGHT: f32 = 26.;
/// The day's number at the top of its square.
const DATE_LINE_HEIGHT: f32 = 24.;
const LINE_HEIGHT: f32 = 19.;
const DAY_SECONDS: i64 = 24 * 3600;
/// Day columns narrower than this leave the start time off timed events.
const MIN_WIDTH_WITH_TIME: f32 = 96.;
/// Narrower than this, the next event's "in 42m" would squeeze out its title.
const MIN_WIDTH_WITH_STARTS_IN: f32 = 150.;

pub struct MonthPanel {
    store: Entity<CalendarStore>,
    /// The 1st of the month shown.
    month: NaiveDate,
    weeks: Vec<NaiveDate>,
    size: Size<Pixels>,
    focus: FocusHandle,
    _store_changed: Subscription,
}

/// Something drawn in a week's row.
struct RowItem<'a> {
    event: &'a MergedEvent,
    span: RowSpan,
    /// A bar across its days (all-day or a day or more long), not a line.
    is_bar: bool,
}

/// Where an event stands against the clock.
enum Timing {
    Done,
    /// Today's next event (or the one going now), with "in 42m" or "now".
    NextUp(String),
    Later,
}

impl MonthPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let month = first_of_month(Local::now().date_naive());
        let store_changed = cx.observe(&store, |_, _, cx| cx.notify());
        let mut panel = Self {
            store,
            month,
            weeks: list_month_weeks(month),
            size: Size::default(),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        };
        panel.want_month(cx);
        panel
    }

    fn bounds(&self) -> (i64, i64) {
        let (Some(first), Some(last)) = (self.weeks.first(), self.weeks.last()) else {
            return (0, 0);
        };
        let end = last.checked_add_days(Days::new(7)).unwrap_or(*last);
        (
            get_local_midnight(*first, &Local),
            get_local_midnight(end, &Local),
        )
    }

    fn want_month(&mut self, cx: &mut Context<Self>) {
        let (starts_at, ends_at) = self.bounds();
        let viewer = cx.entity_id();
        self.store.update(cx, |store, cx| {
            store.want_dates(viewer, starts_at, ends_at, cx)
        });
    }

    fn show_month(&mut self, month: NaiveDate, cx: &mut Context<Self>) {
        let month = first_of_month(month);
        if month == self.month {
            return;
        }
        self.month = month;
        self.weeks = list_month_weeks(month);
        self.want_month(cx);
        cx.notify();
    }
}

impl PanelActions for MonthPanel {
    fn step(&mut self, step: i32, cx: &mut Context<Self>) {
        let month = match step {
            0 => Local::now().date_naive(),
            s if s < 0 => self
                .month
                .checked_sub_months(Months::new(1))
                .unwrap_or(self.month),
            _ => self
                .month
                .checked_add_months(Months::new(1))
                .unwrap_or(self.month),
        };
        self.show_month(month, cx);
    }
}

impl Focusable for MonthPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MonthPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Closed and opened again: it shows its dates again.
        if !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.want_month(cx);
        }
        let (starts_at, ends_at) = self.bounds();
        let store = self.store.read(cx);
        let visible = store.list_visible_between(starts_at, ends_at);
        let is_reading = store.is_reading_between(starts_at, ends_at);
        let failure = store
            .find_failure_between(starts_at, ends_at)
            .map(str::to_string);
        let this = cx.entity().downgrade();
        let header = DateHeader {
            title: self.month.format("%B %Y").to_string(),
            is_reading,
            period: "month",
        }
        .render(move |step, _, cx| {
            let _ = this.update(cx, |panel, cx| panel.step(step, cx));
        });
        let rows = self.weeks.len().max(1) as f32;
        let row_height =
            (f32::from(self.size.height) - DATE_HEADER_HEIGHT - WEEKDAYS_HEIGHT) / rows;
        let room = ((row_height - DATE_LINE_HEIGHT - 2.) / LINE_HEIGHT)
            .floor()
            .max(0.) as usize;
        let body = match failure {
            Some(message) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(solid(theme::MUTED))
                .child(format!("Couldn't read this month: {message}"))
                .into_any_element(),
            None => {
                let today = Local::now().date_naive();
                let weeks: Vec<AnyElement> = self
                    .weeks
                    .clone()
                    .into_iter()
                    .map(|week| {
                        self.render_week_row(week, &visible, room, today, cx)
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(render_weekdays())
                    .children(weeks)
                    .into_any_element()
            }
        };
        let this = cx.entity().downgrade();
        panel_root(&self.focus, "month-panel")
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

fn render_weekdays() -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .h(px(WEEKDAYS_HEIGHT))
        .border_b_1()
        .border_color(solid(theme::LINE))
        .children(
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(|day| {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(solid(theme::MUTED))
                    .child(day)
            }),
        )
}

impl MonthPanel {
    fn render_week_row(
        &self,
        week: NaiveDate,
        visible: &[MergedEvent],
        room: usize,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let days = list_week_days(week, &Local);
        let now = Local::now().timestamp();
        let today_index = days.iter().position(|day| day.date == today);
        let mut items = list_row_items(visible, &days);
        // On a full today, finished events make way for what's still to come.
        if let Some(today_index) = today_index {
            let spans: Vec<RowSpan> = items.iter().map(|item| item.span).collect();
            let finished: Vec<bool> = items
                .iter()
                .map(|item| !item.is_bar && item.event.shown.ends_at <= now)
                .collect();
            let mut hidden =
                find_finished_to_hide(&spans, &finished, today_index, room).into_iter();
            items.retain(|_| !hidden.next().unwrap_or(false));
        }
        let spans: Vec<RowSpan> = items.iter().map(|item| item.span).collect();
        let lanes = place_in_lanes(&spans);
        let fitted = fit_row(&spans, &lanes, room);
        // Too short for even one line: a dot by each date that has something
        // on, in the colour of its first event, as in a mini calendar.
        let is_compact = room == 0;
        let store = self.store.read(cx);
        let dots: Vec<Option<u32>> = (0..days.len())
            .map(|day| {
                items
                    .iter()
                    .filter(|_| is_compact)
                    .find(|item| (item.span.first_day..=item.span.last_day).contains(&day))
                    .map(|item| store.find_color(&item.event.shown.calendar_id))
            })
            .collect();
        // Today's timed lines, so the next one can be pointed out.
        let todays: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.is_bar && Some(item.span.first_day) == today_index)
            .map(|(index, _)| index)
            .collect();
        let times: Vec<(i64, i64)> = todays
            .iter()
            .map(|index| {
                (
                    items[*index].event.shown.starts_at,
                    items[*index].event.shown.ends_at,
                )
            })
            .collect();
        let next_up = find_next_up(&times, now).and_then(|n| todays.get(n).copied());
        let squares: Vec<AnyElement> = days
            .iter()
            .zip(dots)
            .map(|(day, dot)| {
                let progress = (day.date == today).then(|| find_day_progress(day, now));
                self.render_day_square(day.date, today, dot, progress)
                    .into_any_element()
            })
            .collect();
        let drawn: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .zip(&lanes)
            .zip(&fitted.shown)
            .filter(|(_, shown)| **shown && !is_compact)
            .map(|(((index, item), lane), _)| {
                let shown = &item.event.shown;
                let timing = if Some(index) == next_up {
                    Timing::NextUp(format_starts_in(shown.starts_at, now))
                } else if shown.ends_at <= now {
                    Timing::Done
                } else {
                    Timing::Later
                };
                self.render_item(item, *lane, timing, cx).into_any_element()
            })
            .collect();
        let more: Vec<AnyElement> = fitted
            .more
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0 && !is_compact)
            .filter_map(|(day, count)| {
                let date = days.get(day)?.date;
                Some(self.render_more(date, day, *count, room).into_any_element())
            })
            .collect();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .border_b_1()
            .border_color(solid(theme::LINE))
            .overflow_hidden()
            .children(squares)
            .children(drawn)
            .children(more)
    }

    fn render_day_square(
        &self,
        date: NaiveDate,
        today: NaiveDate,
        dot: Option<u32>,
        progress: Option<f32>,
    ) -> impl IntoElement {
        let is_today = date == today;
        let is_this_month = date.month() == self.month.month();
        let label = if date.day() == 1 {
            date.format("%b %-d").to_string()
        } else {
            date.day().to_string()
        };
        let store = self.store.clone();
        // How far through today it is, as a thin bar along the top.
        let progress_bar = progress.map(|progress| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(2.))
                .bg(faded(0xFFFFFF, 0x0D))
                .child(
                    div()
                        .h_full()
                        .w(relative(progress))
                        .bg(solid(theme::ACCENT)),
                )
        });
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .border_l_1()
            .border_color(solid(theme::LINE))
            .when(is_today, |square| square.bg(faded(0xFFFFFF, 0x06)))
            .children(progress_bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(3.))
                    .px(px(6.))
                    .pt(px(3.))
                    .children(dot.map(|color| {
                        div()
                            .size(px(5.))
                            .flex_none()
                            .rounded_full()
                            .bg(solid(color))
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("day-{date}")))
                            .px(px(6.))
                            .rounded(px(9.))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(solid(if is_this_month {
                                theme::MUTED
                            } else {
                                theme::FAINT
                            }))
                            .when(is_today, |n| {
                                n.bg(solid(theme::ACCENT))
                                    .text_color(solid(0xFFFFFF))
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .hover(|n| n.bg(solid(theme::HOVER)))
                            .on_click(move |_, _, cx| {
                                store.update(cx, |store, cx| store.show_week_of(date, cx));
                            })
                            .child(label),
                    ),
            )
    }

    fn render_item(
        &self,
        item: &RowItem,
        lane: usize,
        timing: Timing,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_done = matches!(timing, Timing::Done);
        let store = self.store.read(cx);
        let event = item.event;
        let color = store.find_color(&event.shown.calendar_id);
        let is_picked = store.is_picked(&event.shown.id);
        let days = (item.span.last_day + 1 - item.span.first_day) as f32;
        let picked = event.clone();
        let store = self.store.clone();
        let line = div()
            .id(SharedString::from(format!(
                "month-{}-{}",
                event.shown.id, item.span.first_day
            )))
            .absolute()
            .top(px(DATE_LINE_HEIGHT + lane as f32 * LINE_HEIGHT))
            .left(relative(item.span.first_day as f32 / 7.))
            .w(relative(days / 7.))
            .h(px(LINE_HEIGHT - 2.))
            .px(px(3.))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.pick(Some(picked.clone()), cx));
            });
        if item.is_bar {
            line.child(
                div()
                    .size_full()
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .when(is_done, |bar| bar.opacity(0.45))
                    .bg(faded(color, if is_picked { 0x80 } else { 0x40 }))
                    .text_xs()
                    .text_color(lifted(color))
                    .child(div().truncate().child(event.shown.title.clone())),
            )
        } else {
            // In narrow columns the title matters more than the time.
            let shows_time = f32::from(self.size.width) / 7. >= MIN_WIDTH_WITH_TIME;
            let time = Local
                .timestamp_opt(event.shown.starts_at, 0)
                .single()
                .map(format_clock)
                .filter(|_| shows_time);
            let is_next = matches!(timing, Timing::NextUp(_));
            let shows_starts_in = f32::from(self.size.width) / 7. >= MIN_WIDTH_WITH_STARTS_IN;
            let starts_in = match timing {
                Timing::NextUp(label) => shows_starts_in.then_some(label),
                Timing::Done | Timing::Later => None,
            };
            line.child(
                div()
                    .size_full()
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(4.))
                    .when(is_next, |l| l.bg(faded(theme::ACCENT, 0x1F)))
                    .when(is_picked, |l| l.bg(faded(color, 0x50)))
                    .hover(|l| l.bg(solid(theme::HOVER)))
                    .text_xs()
                    .when(is_done, |l| l.text_color(solid(theme::FAINT)))
                    .child(
                        // Finished events keep a hollow dot in their colour.
                        div().size(px(7.)).flex_none().rounded_full().map(|dot| {
                            if is_done {
                                dot.border(px(1.5)).border_color(faded(color, 0x88))
                            } else {
                                dot.bg(solid(color))
                            }
                        }),
                    )
                    .children(time.map(|time| {
                        div()
                            .flex_none()
                            .text_color(solid(if is_done { theme::FAINT } else { theme::MUTED }))
                            .child(time)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(is_next, |t| t.font_weight(FontWeight::SEMIBOLD))
                            .child(event.shown.title.clone()),
                    )
                    .children(starts_in.map(|label| {
                        div()
                            .flex_none()
                            .text_size(px(10.))
                            .text_color(solid(theme::ACCENT))
                            .child(label)
                    })),
            )
        }
    }

    fn render_more(
        &self,
        date: NaiveDate,
        day: usize,
        count: usize,
        room: usize,
    ) -> impl IntoElement {
        let store = self.store.clone();
        let lane = room.saturating_sub(1);
        div()
            .id(SharedString::from(format!("more-{date}")))
            .absolute()
            .top(px(DATE_LINE_HEIGHT + lane as f32 * LINE_HEIGHT))
            .left(relative(day as f32 / 7.))
            .w(relative(1. / 7.))
            .h(px(LINE_HEIGHT - 2.))
            .px(px(7.))
            .flex()
            .items_center()
            .text_xs()
            .text_color(solid(theme::MUTED))
            .cursor_pointer()
            .hover(|l| l.text_color(solid(theme::TEXT)))
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.show_week_of(date, cx));
            })
            .child(format!("+{count} more"))
    }
}

/// What a week's row draws, bars first (longest first) so they line up,
/// then each day's timed events by start.
fn list_row_items<'a>(visible: &'a [MergedEvent], days: &[DaySpan]) -> Vec<RowItem<'a>> {
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return Vec::new();
    };
    let find_day = |at: i64| {
        days.iter()
            .position(|d| d.starts_at <= at && at < d.ends_at)
    };
    let mut items: Vec<RowItem> = visible
        .iter()
        .filter(|e| e.shown.starts_at < last.ends_at && e.shown.ends_at > first.starts_at)
        .filter_map(|event| {
            let shown = &event.shown;
            let is_bar = shown.all_day || shown.ends_at - shown.starts_at >= DAY_SECONDS;
            let first_day = find_day(shown.starts_at.max(first.starts_at))?;
            let last_day = if is_bar {
                find_day((shown.ends_at - 1).min(last.ends_at - 1))?
            } else {
                first_day
            };
            // A timed event from last week's Sunday night belongs to that row.
            if !is_bar && shown.starts_at < first.starts_at {
                return None;
            }
            Some(RowItem {
                event,
                span: RowSpan {
                    first_day,
                    last_day: last_day.max(first_day),
                },
                is_bar,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        let key = |item: &RowItem| {
            (
                !item.is_bar,
                item.span.first_day,
                std::cmp::Reverse(item.span.last_day),
                item.event.shown.starts_at,
            )
        };
        key(a).cmp(&key(b))
    });
    items
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}
