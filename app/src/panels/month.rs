//! The Month panel: the month's weeks as rows, all-day and multi-day events
//! as bars across their days, timed ones as lines, "+N more" where a day is
//! full. Clicking a day shows its week in a Week panel.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use calenbear_core::{
    find_day_progress, find_finished_to_hide, find_next_up, fit_row, format_starts_in,
    get_local_midnight, list_month_weeks, list_week_days, place_in_lanes, DaySpan, MergedEvent,
    RowSpan,
};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::motion::{Actor, Closeness, Cue, Feel, FrameClock, Glide, Manner, Spot, Stage};
use crate::panels::{panel_root, PanelActions};
use crate::store::CalendarStore;
use crate::theme::{self, faded, lifted, solid};
use crate::ui::{
    format_clock, measure, DateHeader, EventTip, TitleSlide, Whereabouts, DATE_HEADER_HEIGHT,
};

const WEEKDAYS_HEIGHT: f32 = 26.;
/// The day's number at the top of its square.
const DATE_LINE_HEIGHT: f32 = 24.;
const LINE_HEIGHT: f32 = 19.;
const DAY_SECONDS: i64 = 24 * 3600;
/// Day columns narrower than this leave the start time off timed events.
const MIN_WIDTH_WITH_TIME: f32 = 96.;
/// Narrower than this, the next event's "in 42m" would squeeze out its title.
const MIN_WIDTH_WITH_STARTS_IN: f32 = 150.;

/// Tells a line apart from frame to frame: its event, the week's row, and
/// the month it's drawn in (a week over a month's end is in both).
type LineKey = (String, NaiveDate, i64);

pub struct MonthPanel {
    store: Entity<CalendarStore>,
    /// The month shown, or being slid to, by number (`find_month_number`).
    month: i64,
    /// Where between months the panel's looking, in months.
    camera: Glide,
    /// The months in view, worked out.
    views: BTreeMap<i64, Rc<MonthView>>,
    is_stale: bool,
    lines: Stage<LineKey, Rc<Line>>,
    hovered: Option<LineKey>,
    title: TitleSlide,
    clock: FrameClock,
    size: Size<Pixels>,
    focus: FocusHandle,
    _store_changed: Subscription,
}

/// One month worked out: its weeks as rows.
struct MonthView {
    rows: Vec<Row>,
    lines: Vec<(LineKey, Rc<Line>)>,
}

/// One week's row.
struct Row {
    days: Vec<DaySpan>,
    /// By each day, the colour of its first event, when there's no room
    /// for lines.
    dots: Vec<Option<u32>>,
    /// How many of each day's events there's no room for.
    more: Vec<usize>,
}

/// An event drawn in a week's row.
struct Line {
    event: MergedEvent,
    color: u32,
    is_bar: bool,
    timing: Timing,
    /// In days across the week and pixels down the row.
    spot: Spot,
}

/// Something to go in a week's row.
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

/// A month by number, so months can be counted and slid between.
fn find_month_number(date: NaiveDate) -> i64 {
    i64::from(date.year()) * 12 + i64::from(date.month0())
}

/// The 1st of the month `number`.
fn find_first(number: i64) -> NaiveDate {
    i32::try_from(number.div_euclid(12))
        .ok()
        .and_then(|year| NaiveDate::from_ymd_opt(year, number.rem_euclid(12) as u32 + 1, 1))
        .unwrap_or_default()
}

fn format_title(month: i64) -> String {
    find_first(month).format("%B %Y").to_string()
}

impl MonthPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let month = find_month_number(Local::now().date_naive());
        let store_changed = cx.observe(&store, |panel, _, cx| {
            panel.is_stale = true;
            cx.notify();
        });
        let mut panel = Self {
            store,
            month,
            camera: Glide::at_rest(month as f64),
            views: BTreeMap::new(),
            is_stale: true,
            lines: Stage::new(Closeness {
                across: 0.002,
                down: 0.3,
            }),
            hovered: None,
            title: TitleSlide::new(format_title(month)),
            clock: FrameClock::default(),
            size: Size::default(),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        };
        panel.want_month(cx);
        panel
    }

    fn want_month(&mut self, cx: &mut Context<Self>) {
        let (starts_at, ends_at) = find_grid_bounds(self.month);
        let viewer = cx.entity_id();
        self.store.update(cx, |store, cx| {
            store.want_dates(viewer, starts_at, ends_at, cx)
        });
    }

    /// Slides to a month. One far off comes in as if it were next door.
    fn slide_to(&mut self, month: i64, cx: &mut Context<Self>) {
        if month == self.month {
            return;
        }
        let turn = (month - self.month).signum();
        if (month as f64 - self.camera.at()).abs() > 2. {
            self.camera
                .hold(month as f64 - turn as f64, self.camera.speed());
        }
        self.month = month;
        self.camera.aim(month as f64);
        self.title.show(format_title(month), turn as f32);
        self.want_month(cx);
        cx.notify();
    }

    fn row_height(&self, rows: usize) -> f32 {
        (f32::from(self.size.height) - DATE_HEADER_HEIGHT - WEEKDAYS_HEIGHT) / rows.max(1) as f32
    }

    /// Works out the months in view, and sends every line to where it
    /// should be.
    fn arrange(&mut self, is_still: bool, cx: &App) {
        let (first, last) = (self.camera.at().floor(), self.camera.at().ceil());
        let months: Vec<i64> = (first as i64..=last as i64).collect();
        let is_same = self.views.keys().copied().eq(months.iter().copied());
        if is_same && !self.is_stale {
            return;
        }
        let store = self.store.read(cx);
        if self.is_stale {
            self.views.clear();
            self.is_stale = false;
        }
        self.views.retain(|month, _| months.contains(month));
        for month in &months {
            if !self.views.contains_key(month) {
                let row_height = self.row_height(list_month_weeks(find_first(*month)).len());
                let view = MonthView::build(store, *month, row_height);
                self.views.insert(*month, Rc::new(view));
            }
        }
        let cues = self
            .views
            .iter()
            .flat_map(|(month, view)| {
                view.lines.iter().map(|(key, line)| Cue {
                    key: key.clone(),
                    spot: line.spot,
                    scene: *month,
                    manner: if store.is_unfolding(&line.event.shown.calendar_id) {
                        Manner::Fold
                    } else {
                        Manner::Drop
                    },
                    item: line.clone(),
                })
            })
            .collect();
        self.lines.cue(cues, &months, is_still, |line| {
            if store.is_hidden(&line.event.shown.calendar_id) {
                Manner::Fold
            } else {
                Manner::Drop
            }
        });
    }

    fn hover(&mut self, key: &LineKey, is_over: bool, cx: &mut Context<Self>) {
        // Leaving one after going onto another leaves the other be.
        if is_over || self.hovered.as_ref() == Some(key) {
            self.hovered = is_over.then(|| key.clone());
            cx.notify();
        }
    }
}

/// The days a month's grid covers, in unix seconds.
fn find_grid_bounds(month: i64) -> (i64, i64) {
    let weeks = list_month_weeks(find_first(month));
    let (Some(first), Some(last)) = (weeks.first(), weeks.last()) else {
        return (0, 0);
    };
    let end = last.checked_add_days(Days::new(7)).unwrap_or(*last);
    (
        get_local_midnight(*first, &Local),
        get_local_midnight(end, &Local),
    )
}

impl PanelActions for MonthPanel {
    fn step(&mut self, step: i32, cx: &mut Context<Self>) {
        let month = match step {
            0 => find_month_number(Local::now().date_naive()),
            step => self.month + i64::from(step.signum()),
        };
        self.slide_to(month, cx);
    }
}

impl Focusable for MonthPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MonthPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Closed and opened again: it shows its dates again.
        if !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.want_month(cx);
        }
        let is_still = cx.reduce_motion();
        // With Reduce Motion everything has long since arrived.
        let seconds = if is_still {
            60.
        } else {
            self.clock.tick(Instant::now())
        };
        let mut moving = self.camera.step(Feel::SLIDE, seconds, 0.0005);
        moving |= self.title.step(seconds);
        self.arrange(is_still, cx);
        let store = self.store.read(cx);
        let hovered = &self.hovered;
        self.lines.lift(|key, line| {
            if store.is_picked(&line.event.shown.id) {
                1.
            } else if hovered.as_ref() == Some(key) {
                0.5
            } else {
                0.
            }
        });
        moving |= self.lines.step(seconds, |_| false);
        if moving {
            window.request_animation_frame();
        }

        let (starts_at, ends_at) = find_grid_bounds(self.month);
        let is_reading = store.is_reading_between(starts_at, ends_at);
        let failure = store
            .find_failure_between(starts_at, ends_at)
            .map(str::to_string);
        let this = cx.entity().downgrade();
        let header = DateHeader {
            title: &self.title,
            is_reading,
            period: "month",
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
                .child(format!("Couldn't read this month: {message}"))
                .into_any_element(),
            None => {
                let months: Vec<AnyElement> = self
                    .views
                    .iter()
                    .map(|(month, view)| self.render_month(*month, view, cx).into_any_element())
                    .collect();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(render_weekdays())
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .children(months),
                    )
                    .into_any_element()
            }
        };
        let this = cx.entity().downgrade();
        panel_root(&self.focus, "month-panel")
            .child(measure(move |bounds, cx| {
                let _ = this.update(cx, |panel, cx| {
                    if panel.size != bounds.size {
                        panel.size = bounds.size;
                        panel.is_stale = true;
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

impl MonthView {
    fn build(store: &CalendarStore, month: i64, row_height: f32) -> Self {
        let (starts_at, ends_at) = find_grid_bounds(month);
        let visible = store.list_visible_between(starts_at, ends_at);
        let room = ((row_height - DATE_LINE_HEIGHT - 2.) / LINE_HEIGHT)
            .floor()
            .max(0.) as usize;
        let mut view = Self {
            rows: Vec::new(),
            lines: Vec::new(),
        };
        for week in list_month_weeks(find_first(month)) {
            view.add_row(store, month, week, &visible, room);
        }
        view
    }

    fn add_row(
        &mut self,
        store: &CalendarStore,
        month: i64,
        week: NaiveDate,
        visible: &[MergedEvent],
        room: usize,
    ) {
        let days = list_week_days(week, &Local);
        let now = Local::now();
        let (today, now) = (now.date_naive(), now.timestamp());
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
        let dots = (0..days.len())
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
        let drawn = items
            .iter()
            .enumerate()
            .zip(&lanes)
            .zip(&fitted.shown)
            .filter(|(_, shown)| **shown && !is_compact);
        for (((index, item), lane), _) in drawn {
            let shown = &item.event.shown;
            let timing = if Some(index) == next_up {
                Timing::NextUp(format_starts_in(shown.starts_at, now))
            } else if shown.ends_at <= now {
                Timing::Done
            } else {
                Timing::Later
            };
            let line = Line {
                event: item.event.clone(),
                color: store.find_color(&shown.calendar_id),
                is_bar: item.is_bar,
                timing,
                spot: Spot {
                    left: item.span.first_day as f64,
                    top: f64::from(DATE_LINE_HEIGHT + *lane as f32 * LINE_HEIGHT),
                    width: (item.span.last_day + 1 - item.span.first_day) as f64,
                    height: f64::from(LINE_HEIGHT - 2.),
                },
            };
            let key = (store.find_box_id(item.event), week, month);
            self.lines.push((key, Rc::new(line)));
        }
        self.rows.push(Row {
            more: fitted
                .more
                .into_iter()
                .map(|count| if is_compact { 0 } else { count })
                .collect(),
            days,
            dots,
        });
    }
}

impl MonthPanel {
    fn render_month(
        &self,
        month: i64,
        view: &MonthView,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = Local::now();
        let (today, now) = (now.date_naive(), now.timestamp());
        let row_height = self.row_height(view.rows.len());
        let room = ((row_height - DATE_LINE_HEIGHT - 2.) / LINE_HEIGHT)
            .floor()
            .max(0.) as usize;
        let mut rows: Vec<AnyElement> = Vec::new();
        for row in &view.rows {
            let Some(week) = row.days.first().map(|day| day.date) else {
                continue;
            };
            let squares: Vec<AnyElement> = row
                .days
                .iter()
                .zip(&row.dots)
                .map(|(day, dot)| {
                    let progress = (day.date == today).then(|| find_day_progress(day, now));
                    self.render_day_square(day.date, month, today, *dot, progress)
                        .into_any_element()
                })
                .collect();
            let mut lines: Vec<AnyElement> = Vec::new();
            for (key, actor) in self.lines.list(month, |_, _| false) {
                if key.1 == week {
                    lines.push(self.render_line(key, actor, cx).into_any_element());
                }
            }
            let more: Vec<AnyElement> = row
                .days
                .iter()
                .zip(&row.more)
                .enumerate()
                .filter(|(_, (_, count))| **count > 0)
                .map(|(index, (day, count))| {
                    self.render_more(day.date, index, *count, room)
                        .into_any_element()
                })
                .collect();
            rows.push(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_b_1()
                    .border_color(solid(theme::LINE))
                    .overflow_hidden()
                    .children(squares)
                    .children(lines)
                    .children(more)
                    .into_any_element(),
            );
        }
        let across = (month as f64 - self.camera.at()) as f32;
        div()
            .id(("month", month as u64))
            .absolute()
            .top_0()
            .left(relative(across))
            .size_full()
            .flex()
            .flex_col()
            .children(rows)
    }

    fn render_day_square(
        &self,
        date: NaiveDate,
        month: i64,
        today: NaiveDate,
        dot: Option<u32>,
        progress: Option<f32>,
    ) -> impl IntoElement {
        let is_today = date == today;
        let is_this_month = find_month_number(date) == month;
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

    fn render_line(
        &self,
        key: &LineKey,
        actor: &Actor<Rc<Line>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let item = actor.item.clone();
        let event = &item.event;
        let (color, lift) = (item.color, actor.lift.at() as f32);
        let is_done = matches!(item.timing, Timing::Done);
        let is_picked = self.store.read(cx).is_picked(&event.shown.id);
        let here = actor.presence.at().max(0.) as f32;
        let day_width = f32::from(self.size.width) / 7.;
        let whole = actor.width.at() as f32 * day_width;
        let (width, drop) = match actor.manner {
            Manner::Fold => (10. + (whole - 10.) * here, 0.),
            _ => (whole, (here - 1.) * 8.),
        };
        let picked = event.clone();
        let tip = event.shown.clone();
        let hover_key = key.clone();
        let store = self.store.clone();
        let seen = Whereabouts::default();
        let line = div()
            .id(SharedString::from(format!("month-{}-{}", key.0, key.1)))
            .absolute()
            .top(px(actor.top.at() as f32 + drop))
            .left(px(actor.left.at() as f32 * day_width))
            .w(px(width.max(2.)))
            .h(px(LINE_HEIGHT - 2.))
            .px(px(3.))
            .overflow_hidden()
            .opacity(actor.opacity())
            .cursor_pointer()
            .child(seen.track())
            .on_hover(cx.listener(move |panel, is_over: &bool, _, cx| {
                panel.hover(&hover_key, *is_over, cx);
            }))
            .tooltip(move |_, cx| cx.new(|_| EventTip::new(&tip)).into())
            .on_click(move |_, _, cx| {
                let from = seen.get();
                store.update(cx, |store, cx| store.pick(Some(picked.clone()), from, cx));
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
                    .bg(faded(color, 0x40 + (64. * lift.clamp(0., 1.)) as u8))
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
            let is_next = matches!(item.timing, Timing::NextUp(_));
            let shows_starts_in = f32::from(self.size.width) / 7. >= MIN_WIDTH_WITH_STARTS_IN;
            let starts_in = match &item.timing {
                Timing::NextUp(label) => shows_starts_in.then(|| label.clone()),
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
                    .when(lift > 0., |l| {
                        let hover = faded(0xFFFFFF, (0x18 as f32 * lift * 2.).min(24.) as u8);
                        l.bg(if is_picked {
                            faded(color, (0x50 as f32 * lift.clamp(0., 1.)) as u8)
                        } else {
                            hover
                        })
                    })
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

#[cfg(test)]
mod tests {
    use super::{find_first, find_month_number};
    use chrono::NaiveDate;

    #[test]
    fn months_are_numbered_across_years() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let december = find_month_number(date(2026, 12, 23));
        assert_eq!(find_first(december), date(2026, 12, 1));
        assert_eq!(find_first(december + 1), date(2027, 1, 1));
        assert_eq!(find_first(december - 12), date(2025, 12, 1));
    }
}
