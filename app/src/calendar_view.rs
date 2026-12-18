//! The window: calendars on the left, the week in the middle, the picked
//! event's details on the right.

use std::collections::BTreeMap;
use std::time::Duration;

use calenbear_core::{
    find_week_start, layout_day, list_visible_events, list_week_days, notes_to_plain_text,
    CalendarEvent, CalendarInfo, DaySpan, MergedEvent, Participation,
};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone, Timelike};
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::access::{transition_access, Access, AccessEvent};
use crate::settings::Settings;
use crate::source::Source;
use crate::theme::{self, faded, lifted, solid, tinted};

actions!(calenbear, [PreviousWeek, NextWeek, GoToToday, CloseDetails]);

const HOUR_HEIGHT: f32 = 48.;
const GUTTER_WIDTH: f32 = 52.;
/// One line of text in an event box.
const EVENT_LINE_HEIGHT: f32 = 15.;
/// Narrower than this, an event's title stays on one line: wrapping would
/// break its words.
const MIN_WRAPPING_WIDTH: f32 = 64.;

/// How big an event's box is drawn, in pixels.
#[derive(Clone, Copy)]
struct BoxShape {
    height: f32,
    width: f32,
    /// Whether it has the day to itself, nothing beside or over it.
    is_full_width: bool,
}
const SIDEBAR_WIDTH: f32 = 232.;
const DETAILS_WIDTH: f32 = 300.;
/// The bar along the top, under and beside the traffic lights.
const TOP_BAR_HEIGHT: f32 = 52.;
const ALL_DAY_ROW_HEIGHT: f32 = 22.;
/// The shortest an event is drawn, so it's still readable and clickable.
const MIN_EVENT_MINUTES: u32 = 20;
/// The hour the week opens scrolled to.
const MORNING_HOUR: f32 = 7.;
/// Calendar changes come in bursts; one reload per burst.
const CHANGE_SETTLE: Duration = Duration::from_millis(300);

/// Reading one week from the calendars.
enum WeekLoad {
    Loading { generation: u64 },
    Ready,
    Failed { message: String },
}

pub struct CalendarView {
    source: Source,
    access: Access,
    settings: Settings,
    calendars: Vec<CalendarInfo>,
    week_start: NaiveDate,
    days: Vec<DaySpan>,
    load: WeekLoad,
    generation: u64,
    /// Every copy read for the week shown, before hidden calendars are left
    /// out, so turning a calendar on or off needs no new read.
    week_events: Vec<CalendarEvent>,
    visible: Vec<MergedEvent>,
    /// The picked event's shown copy id.
    selected: Option<String>,
    hours_scroll: ScrollHandle,
    opened_at_morning: bool,
    focus: FocusHandle,
    load_task: Option<Task<()>>,
    background_tasks: Vec<Task<()>>,
}

impl CalendarView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = Source::from_env();
        let week_start = find_week_start(Local::now().date_naive());
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut view = Self {
            source,
            access: Access::Checking,
            settings: Settings::load(),
            calendars: Vec::new(),
            week_start,
            days: list_week_days(week_start, &Local),
            load: WeekLoad::Ready,
            generation: 0,
            week_events: Vec::new(),
            visible: Vec::new(),
            selected: None,
            hours_scroll: ScrollHandle::new(),
            opened_at_morning: false,
            focus,
            load_task: None,
            background_tasks: Vec::new(),
        };
        let status = match source {
            Source::Mac => calenbear_eventkit::read_access_status(),
            Source::Demo => calenbear_eventkit::AccessStatus::Granted,
        };
        view.move_access(AccessEvent::StatusRead(status), cx);
        view
    }

    fn move_access(&mut self, event: AccessEvent, cx: &mut Context<Self>) {
        let Ok(next) = transition_access(self.access, event) else {
            return;
        };
        self.access = next;
        if next == Access::Granted {
            self.watch_calendar_changes(cx);
            self.reload_week(cx);
        }
        cx.notify();
    }

    fn ask_for_access(&mut self, cx: &mut Context<Self>) {
        if transition_access(self.access, AccessEvent::AskClicked).is_err() {
            return;
        }
        self.move_access(AccessEvent::AskClicked, cx);
        let (answer_tx, answer_rx) = oneshot::channel();
        calenbear_eventkit::request_access(move |granted| {
            let _ = answer_tx.send(granted);
        });
        let task = cx.spawn(async move |this, cx| {
            let granted = answer_rx.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.move_access(AccessEvent::Answered { granted }, cx)
            });
        });
        self.background_tasks.push(task);
    }

    /// Reads the week again whenever the calendar store changes (a sync, an
    /// edit in another app), once per burst of changes.
    fn watch_calendar_changes(&mut self, cx: &mut Context<Self>) {
        if self.source != Source::Mac {
            return;
        }
        let (changed_tx, mut changed_rx) = mpsc::unbounded::<()>();
        calenbear_eventkit::watch_changes(move || {
            let _ = changed_tx.unbounded_send(());
        });
        let task = cx.spawn(async move |this, cx| {
            while changed_rx.next().await.is_some() {
                cx.background_executor().timer(CHANGE_SETTLE).await;
                while changed_rx.try_recv().is_ok() {}
                if this.update(cx, |this, cx| this.reload_week(cx)).is_err() {
                    break;
                }
            }
        });
        self.background_tasks.push(task);
    }

    fn reload_week(&mut self, cx: &mut Context<Self>) {
        if self.access != Access::Granted {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        self.load = WeekLoad::Loading { generation };
        let source = self.source;
        let (Some(first), Some(last)) = (self.days.first().copied(), self.days.last().copied())
        else {
            return;
        };
        self.load_task = Some(cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let calendars = source.list_calendars()?;
                    let events = source.list_events(first.starts_at, last.ends_at)?;
                    Ok::<_, String>((calendars, events))
                })
                .await;
            let _ = this.update(cx, |this, cx| this.finish_load(generation, read, cx));
        }));
        cx.notify();
    }

    fn finish_load(
        &mut self,
        generation: u64,
        read: Result<(Vec<CalendarInfo>, Vec<CalendarEvent>), String>,
        cx: &mut Context<Self>,
    ) {
        let is_current =
            matches!(self.load, WeekLoad::Loading { generation: g } if g == generation);
        if !is_current {
            return;
        }
        match read {
            Ok((mut calendars, events)) => {
                calendars.sort_by(|a, b| (&a.account, &a.title).cmp(&(&b.account, &b.title)));
                if self.settings.note_new_calendars(&calendars) {
                    self.settings.save();
                }
                self.calendars = calendars;
                self.week_events = events;
                self.refresh_visible();
                self.load = WeekLoad::Ready;
                if !self.opened_at_morning {
                    self.opened_at_morning = true;
                    self.hours_scroll
                        .set_offset(point(px(0.), px(-(MORNING_HOUR * HOUR_HEIGHT - 8.))));
                }
            }
            Err(message) => self.load = WeekLoad::Failed { message },
        }
        cx.notify();
    }

    fn refresh_visible(&mut self) {
        let hidden = &self.settings.hidden_calendar_ids;
        let shown: Vec<CalendarEvent> = self
            .week_events
            .iter()
            .filter(|e| !hidden.contains(&e.calendar_id))
            .cloned()
            .collect();
        self.visible = list_visible_events(shown);
        if let Some(selected) = &self.selected {
            if !self.visible.iter().any(|e| &e.shown.id == selected) {
                self.selected = None;
            }
        }
    }

    fn toggle_calendar(&mut self, calendar_id: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.settings.hidden_calendar_ids;
        if !hidden.remove(calendar_id) {
            hidden.insert(calendar_id.to_string());
        }
        self.settings.save();
        self.refresh_visible();
        cx.notify();
    }

    fn show_week(&mut self, week_start: NaiveDate, cx: &mut Context<Self>) {
        if week_start == self.week_start {
            return;
        }
        self.week_start = week_start;
        self.days = list_week_days(week_start, &Local);
        self.week_events.clear();
        self.visible.clear();
        self.selected = None;
        self.reload_week(cx);
    }

    fn previous_week(&mut self, _: &PreviousWeek, _: &mut Window, cx: &mut Context<Self>) {
        let week = self
            .week_start
            .checked_sub_days(Days::new(7))
            .unwrap_or(self.week_start);
        self.show_week(week, cx);
    }

    fn next_week(&mut self, _: &NextWeek, _: &mut Window, cx: &mut Context<Self>) {
        let week = self
            .week_start
            .checked_add_days(Days::new(7))
            .unwrap_or(self.week_start);
        self.show_week(week, cx);
    }

    fn go_to_today(&mut self, _: &GoToToday, _: &mut Window, cx: &mut Context<Self>) {
        self.show_week(find_week_start(Local::now().date_naive()), cx);
    }

    fn close_details(&mut self, _: &CloseDetails, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        cx.notify();
    }

    fn find_calendar(&self, id: &str) -> Option<&CalendarInfo> {
        self.calendars.iter().find(|c| c.id == id)
    }

    fn find_color(&self, calendar_id: &str) -> u32 {
        self.find_calendar(calendar_id)
            .map_or(theme::MUTED, |c| c.color)
    }
}

impl Render for CalendarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let details_open = self
            .selected
            .as_deref()
            .is_some_and(|id| self.visible.iter().any(|e| e.shown.id == id));
        let day_width = (f32::from(window.viewport_size().width)
            - SIDEBAR_WIDTH
            - GUTTER_WIDTH
            - if details_open { DETAILS_WIDTH } else { 0. })
            / 7.;
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_toolbar(cx))
            .child(match self.access {
                Access::Granted => self.render_week(day_width, cx).into_any_element(),
                _ => self.render_access_gate(cx).into_any_element(),
            });
        div()
            .id("calenbear")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::previous_week))
            .on_action(cx.listener(Self::next_week))
            .on_action(cx.listener(Self::go_to_today))
            .on_action(cx.listener(Self::close_details))
            .flex()
            .flex_row()
            .size_full()
            .bg(solid(theme::WINDOW))
            .text_color(solid(theme::TEXT))
            .text_sm()
            .child(self.render_sidebar(cx))
            .child(main)
            .children(self.render_details(cx))
    }
}

// The sidebar: every calendar, by account, each one a tick to show or hide it.
impl CalendarView {
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut by_account: BTreeMap<&str, Vec<&CalendarInfo>> = BTreeMap::new();
        for calendar in &self.calendars {
            by_account
                .entry(calendar.account.as_str())
                .or_default()
                .push(calendar);
        }
        let groups = by_account.into_iter().map(|(account, calendars)| {
            div()
                .flex()
                .flex_col()
                .gap(px(1.))
                .mb(px(14.))
                .child(
                    div()
                        .px(px(6.))
                        .pb(px(4.))
                        .text_xs()
                        .text_color(solid(theme::MUTED))
                        .truncate()
                        .child(account.to_string()),
                )
                .children(
                    calendars
                        .into_iter()
                        .map(|calendar| self.render_calendar_row(calendar, cx)),
                )
        });
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(solid(theme::SIDEBAR))
            .border_r_1()
            .border_color(solid(theme::LINE))
            .child(
                div()
                    .id("sidebar-grip")
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, move_or_zoom_window),
            )
            .child(
                div()
                    .id("sidebar")
                    .flex_1()
                    .min_h_0()
                    .px(px(10.))
                    .overflow_y_scroll()
                    .children(groups),
            )
    }

    fn render_calendar_row(
        &self,
        calendar: &CalendarInfo,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_shown = !self.settings.hidden_calendar_ids.contains(&calendar.id);
        let calendar_id = calendar.id.clone();
        let tick = div()
            .size(px(12.))
            .flex_none()
            .rounded(px(3.))
            .border_1()
            .border_color(solid(calendar.color))
            .when(is_shown, |tick| tick.bg(solid(calendar.color)));
        div()
            .id(SharedString::from(format!("calendar-{}", calendar.id)))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .py(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|row| row.bg(solid(theme::HOVER)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_calendar(&calendar_id, cx)
            }))
            .child(tick)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(solid(if is_shown { theme::TEXT } else { theme::FAINT }))
                    .child(calendar.title.clone()),
            )
    }
}

// The toolbar: the month, and moving between weeks.
impl CalendarView {
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let first = self.week_start;
        let last = first.checked_add_days(Days::new(6)).unwrap_or(first);
        let title = if first.month() == last.month() {
            first.format("%B %Y").to_string()
        } else if first.year() == last.year() {
            format!("{} – {}", first.format("%b"), last.format("%b %Y"))
        } else {
            format!("{} – {}", first.format("%b %Y"), last.format("%b %Y"))
        };
        let is_loading = matches!(self.load, WeekLoad::Loading { .. });
        div()
            .id("toolbar")
            .on_mouse_down(MouseButton::Left, move_or_zoom_window)
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP_BAR_HEIGHT))
            .px(px(16.))
            .gap(px(10.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().flex_1())
            .when(is_loading, |bar| {
                bar.child(
                    div()
                        .text_xs()
                        .text_color(solid(theme::FAINT))
                        .child("Reading…"),
                )
            })
            .child(self.render_toolbar_button(
                "previous",
                "‹",
                "Previous week (←)",
                cx,
                |this, window, cx| this.previous_week(&PreviousWeek, window, cx),
            ))
            .child(self.render_toolbar_button(
                "today",
                "Today",
                "This week (T)",
                cx,
                |this, window, cx| this.go_to_today(&GoToToday, window, cx),
            ))
            .child(self.render_toolbar_button(
                "next",
                "›",
                "Next week (→)",
                cx,
                |this, window, cx| this.next_week(&NextWeek, window, cx),
            ))
    }

    fn render_toolbar_button(
        &self,
        id: &'static str,
        label: &'static str,
        tip: &'static str,
        cx: &mut Context<Self>,
        on_press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            // Its own click, not the bar's drag behind it.
            .occlude()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(solid(theme::LINE))
            .text_color(solid(theme::TEXT))
            .cursor_pointer()
            .hover(|b| b.bg(solid(theme::HOVER)))
            .tooltip(move |_, cx| cx.new(|_| Tip(tip)).into())
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| on_press(this, window, cx)),
            )
            .child(label)
    }
}

/// The bar along the top: drag moves the window, double-click zooms it, and
/// another puts it back, as a Mac title bar does.
fn move_or_zoom_window(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if event.click_count == 2 {
        crate::window_zoom::toggle_zoom(window, cx);
    } else {
        window.start_window_move();
    }
}

struct Tip(&'static str);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(solid(0x2E3036))
            .border_1()
            .border_color(solid(theme::LINE))
            .text_xs()
            .text_color(solid(theme::TEXT))
            .child(self.0)
    }
}

// Before access: what Calenbear needs, and the button to ask.
impl CalendarView {
    fn render_access_gate(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (message, button): (&str, Option<(&str, bool)>) = match self.access {
            Access::Checking => ("Opening your calendars…", None),
            Access::NeedsAsking => (
                "Calenbear shows the calendars on this Mac. Nothing leaves it.",
                Some(("Allow access", true)),
            ),
            Access::Asking => ("Answer macOS's question to carry on.", Some(("Waiting for macOS…", false))),
            Access::Refused => (
                "Calenbear can't read your calendars. Turn it on in System Settings, Privacy & Security, Calendars.",
                Some(("Open System Settings", true)),
            ),
            Access::Granted => ("", None),
        };
        let access = self.access;
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(div().max_w(px(380.)).text_center().text_color(solid(theme::MUTED)).child(message))
            .children(button.map(|(label, enabled)| {
                div()
                    .id("access-button")
                    .px(px(14.))
                    .py(px(7.))
                    .rounded(px(8.))
                    .bg(solid(if enabled { 0x3A6FF0 } else { theme::HOVER }))
                    .text_color(solid(if enabled { 0xFFFFFF } else { theme::MUTED }))
                    .when(enabled, |b| b.cursor_pointer().hover(|b| b.bg(solid(0x4A7BFF))))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| match access {
                        Access::NeedsAsking => this.ask_for_access(cx),
                        Access::Refused => cx.open_url(
                            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
                        ),
                        _ => {}
                    }))
                    .child(label)
            }))
    }
}

// The week: day headings, all-day events, then the hours.
impl CalendarView {
    fn render_week(&self, day_width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let today = Local::now().date_naive();
        let headings = div()
            .flex()
            .flex_none()
            .h(px(40.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(div().w(px(GUTTER_WIDTH)).flex_none())
            .children(self.days.iter().map(|day| {
                let is_today = day.date == today;
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .border_l_1()
                    .border_color(solid(theme::LINE))
                    .text_color(solid(if is_today { theme::TEXT } else { theme::MUTED }))
                    .child(day.date.format("%a").to_string())
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(10.))
                            .when(is_today, |d| {
                                d.bg(solid(theme::ACCENT)).text_color(solid(0xFFFFFF))
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(day.date.day().to_string()),
                    )
            }));
        let body = match &self.load {
            WeekLoad::Failed { message } => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(solid(theme::MUTED))
                .child(format!("Couldn't read this week: {message}"))
                .into_any_element(),
            _ => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .children(self.render_all_day_row(cx))
                .child(self.render_hours(today, day_width, cx))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(headings)
            .child(body)
    }

    fn render_all_day_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let per_day: Vec<Vec<&MergedEvent>> = self
            .days
            .iter()
            .map(|day| {
                self.visible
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
        let color = self.find_color(&event.shown.calendar_id);
        let id = event.shown.id.clone();
        let is_selected = self.selected.as_deref() == Some(id.as_str());
        div()
            .id(SharedString::from(format!("all-day-{id}")))
            .h(px(ALL_DAY_ROW_HEIGHT - 2.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(4.))
            .bg(faded(color, if is_selected { 0x80 } else { 0x40 }))
            .text_xs()
            .text_color(lifted(color))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(id.clone());
                cx.notify();
            }))
            .child(div().truncate().child(event.shown.title.clone()))
    }

    fn render_hours(
        &self,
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
        let columns = self
            .days
            .iter()
            .map(|day| self.render_day_column(day, day.date == today, day_width, cx));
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
        day: &DaySpan,
        is_today: bool,
        day_width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let timed: Vec<&MergedEvent> = self.visible.iter().filter(|e| !e.shown.all_day).collect();
        let spans: Vec<(i64, i64)> = timed
            .iter()
            .map(|e| (e.shown.starts_at, e.shown.ends_at))
            .collect();
        let placed = layout_day(&spans, day.starts_at, MIN_EVENT_MINUTES);
        let hour_lines = (1..24).map(|hour| {
            div()
                .absolute()
                .top(px(hour as f32 * HOUR_HEIGHT))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(solid(theme::HOUR_LINE))
        });
        let boxes = placed.into_iter().map(|p| {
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
        });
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
        let color = self.find_color(&event.shown.calendar_id);
        let id = event.shown.id.clone();
        let is_selected = self.selected.as_deref() == Some(id.as_str());
        let is_unanswered = matches!(
            event.participation,
            Participation::Pending | Participation::Tentative
        );
        let fill = match (is_selected, is_unanswered) {
            (true, _) => 0x80,
            (false, true) => 0x24,
            (false, false) => 0x40,
        };
        let other_calendars: Vec<u32> = event
            .calendar_ids
            .iter()
            .skip(1)
            .map(|id| self.find_color(id))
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
                        if wraps {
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
        div()
            .id(SharedString::from(format!("event-{id}")))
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(id.clone());
                cx.notify();
            }))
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

// The picked event's details.
impl CalendarView {
    fn render_details(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let selected = self.selected.as_deref()?;
        let event = self.visible.iter().find(|e| e.shown.id == selected)?;
        let shown = &event.shown;
        let notes = shown
            .notes
            .as_deref()
            .map(notes_to_plain_text)
            .filter(|n| !n.is_empty());
        let link = [&shown.url, &shown.location]
            .into_iter()
            .flatten()
            .find(|text| is_web_address(text))
            .cloned()
            .or_else(|| notes.as_deref().and_then(find_meeting_link));
        let place = shown
            .location
            .clone()
            .filter(|l| !l.trim().is_empty() && !is_web_address(l));
        let answer = match event.participation {
            Participation::Accepted => Some("Going"),
            Participation::Tentative => Some("Maybe"),
            Participation::Pending => Some("Not answered yet"),
            Participation::Declined => Some("Declined"),
            Participation::NotInvited => None,
        };
        let calendars = event
            .calendar_ids
            .iter()
            .filter_map(|id| self.find_calendar(id))
            .map(|calendar| {
                let account =
                    (calendar.account != calendar.title).then(|| calendar.account.clone());
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .mt(px(6.))
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(solid(calendar.color)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().child(calendar.title.clone()))
                            .children(account.map(|account| {
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(solid(theme::FAINT))
                                    .child(account)
                            })),
                    )
            });
        let section = |label: &'static str| {
            div()
                .mt(px(16.))
                .mb(px(4.))
                .text_xs()
                .text_color(solid(theme::FAINT))
                .child(label)
        };
        let top_bar = div()
            .id("details-bar")
            .on_mouse_down(MouseButton::Left, move_or_zoom_window)
            .h(px(TOP_BAR_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .px(px(10.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(
                div()
                    .id("close-details")
                    .occlude()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .text_color(solid(theme::MUTED))
                    .cursor_pointer()
                    .hover(|b| b.bg(solid(theme::HOVER)))
                    .tooltip(|_, cx| cx.new(|_| Tip("Close (Esc)")).into())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.selected = None;
                        cx.notify();
                    }))
                    .child("×"),
            );
        let body = div()
            .id("details-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .child(
                div()
                    .min_w_0()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(shown.title.clone()),
            )
            .child(
                div()
                    .mt(px(6.))
                    .text_color(solid(theme::MUTED))
                    .child(format_when(shown)),
            )
            .children(answer.map(|a| div().mt(px(2.)).text_color(solid(theme::MUTED)).child(a)))
            .children(place.map(|p| div().mt(px(12.)).child(p)))
            .children(link.map(|url| {
                let open = url.clone();
                let label = name_link(link_host(&url));
                div()
                    .id("open-link")
                    .mt(px(14.))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(solid(0x2B4FA8))
                    .text_color(solid(0xFFFFFF))
                    .cursor_pointer()
                    .hover(|b| b.bg(solid(0x3460C4)))
                    .tooltip(move |_, cx| cx.new(|_| TipText(url.clone())).into())
                    .on_click(move |_, _, cx| cx.open_url(&open))
                    .child(label)
            }))
            .child(section("Calendars"))
            .child(div().flex().flex_col().gap(px(6.)).children(calendars))
            .children(notes.map(|notes| {
                div().child(section("Notes")).child(
                    div()
                        .text_color(solid(theme::MUTED))
                        .child(notes.chars().take(4000).collect::<String>()),
                )
            }));
        Some(
            div()
                .w(px(DETAILS_WIDTH))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .bg(solid(theme::SIDEBAR))
                .border_l_1()
                .border_color(solid(theme::LINE))
                .child(top_bar)
                .child(body),
        )
    }
}

fn is_web_address(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.contains(char::is_whitespace)
}

/// The first video call link in an event's notes, for events whose call
/// lives only there (Google Meet invites, some Zoom ones).
fn find_meeting_link(notes: &str) -> Option<String> {
    notes
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '"'))
        .find(|word| {
            is_web_address(word)
                && [
                    "zoom.us/",
                    "meet.google.com/",
                    "teams.microsoft.com/",
                    "whereby.com/",
                ]
                .iter()
                .any(|host| word.contains(host))
        })
        .map(|word| word.trim_end_matches(['.', ',', ';']).to_string())
}

fn link_host(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(url)
        .trim_start_matches("www.")
        .to_string()
}

fn name_link(host: String) -> String {
    if host.ends_with("zoom.us") {
        "Join Zoom meeting".into()
    } else if host == "meet.google.com" {
        "Join Google Meet".into()
    } else if host.ends_with("teams.microsoft.com") {
        "Join Teams meeting".into()
    } else {
        format!("Open {host}")
    }
}

struct TipText(String);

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

fn format_hour(hour: u32) -> String {
    match hour {
        0 => "12 am".into(),
        12 => "Noon".into(),
        h if h < 12 => format!("{h} am"),
        h => format!("{} pm", h - 12),
    }
}

fn format_clock(at: chrono::DateTime<Local>) -> String {
    let hour = match at.hour() % 12 {
        0 => 12,
        h => h,
    };
    format!("{hour}:{:02}", at.minute())
}

fn format_time_range(event: &CalendarEvent) -> String {
    let (Some(start), Some(end)) = (
        Local.timestamp_opt(event.starts_at, 0).single(),
        Local.timestamp_opt(event.ends_at, 0).single(),
    ) else {
        return String::new();
    };
    let suffix = if end.hour() < 12 { "am" } else { "pm" };
    format!("{} – {} {suffix}", format_clock(start), format_clock(end))
}

fn format_when(event: &CalendarEvent) -> String {
    let Some(start) = Local.timestamp_opt(event.starts_at, 0).single() else {
        return String::new();
    };
    let day = start.format("%a %-d %b").to_string();
    if event.all_day {
        return format!("{day}, all day");
    }
    format!("{day}, {}", format_time_range(event))
}
