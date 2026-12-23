//! Drawing a Week: its headings, all-day bars, hours and events, wherever
//! the springs in `week` have got them to.

use std::rc::Rc;

use calenbear_core::{cover_slots, WARM_FOR};
use chrono::{Datelike, Local, NaiveDate, Timelike};
use gpui_kit::component::input::Input;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::grab::{Grab, Pressed};
use crate::motion::{progress, Actor, Manner};
use crate::panels::sky::{render_sky, SUN_SIZE};
use crate::panels::week::{find_slots, WeekPanel, ALL_DAY_ROW_HEIGHT, GUTTER_WIDTH};
use crate::panels::week_view::{Bar, BoxKey, TimedBox, WeekView};
use crate::store::SWEEP_FOR;
use crate::theme::{self, faded, lifted, solid, tinted};
use crate::ui::{
    cast_shadow, format_clock, format_clock_at, format_hour, format_length, format_span,
    format_tight_span, format_wait, EventTip,
};

/// One line of text in an event box.
const EVENT_LINE_HEIGHT: f32 = 15.;
/// Narrower than this, an event's title stays on one line: wrapping would
/// break its words.
const MIN_WRAPPING_WIDTH: f32 = 64.;
/// Narrower day columns than this put the weekday above the date.
const STACKED_HEADING_WIDTH: f32 = 84.;
/// Narrower than this, the weekday is a single letter.
const SINGLE_LETTER_WIDTH: f32 = 30.;
/// Free time shorter than this isn't pointed out.
const MIN_FREE_MINUTES: f32 = 12.;
/// How wide a box needs to be for its time to say am or pm.
const ROOMY: f32 = 118.;
/// How much of an event's bottom edge stretches it.
const HANDLE_HEIGHT: f32 = 7.;
/// The least height a new event's name and calendar need.
const NAMING_HEIGHT: f32 = 48.;

/// The time now, worked out once a frame.
#[derive(Clone, Copy)]
struct Now {
    unix: i64,
    date: NaiveDate,
    /// Minutes since midnight.
    minute: f64,
}

impl Now {
    fn read() -> Self {
        let now = Local::now();
        Self {
            unix: now.timestamp(),
            date: now.date_naive(),
            minute: f64::from(now.hour() * 60 + now.minute()) + f64::from(now.second()) / 60.,
        }
    }
}

/// Today, while it's in view: its week and day, and the week worked out.
struct TodayInView {
    week: i64,
    day: usize,
    view: Rc<WeekView>,
}

impl WeekPanel {
    pub(super) fn render_body(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let failure = self.views.get(&self.week).and_then(|v| v.failure.clone());
        if let Some(message) = failure {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(solid(theme::MUTED))
                .child(format!("Couldn't read this week: {message}"))
                .into_any_element();
        }
        let now = Now::read();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_headings(now.date))
            .child(self.render_bars(cx))
            .child(self.render_hours(now, window, cx))
            .into_any_element()
    }

    /// Every day in view: its week, its number in it, and its date.
    fn list_days(&self) -> impl Iterator<Item = (i64, usize, NaiveDate)> + '_ {
        self.views.iter().flat_map(|(week, view)| {
            view.days
                .iter()
                .enumerate()
                .map(|(index, day)| (*week, index, day.date))
        })
    }

    fn find_today(&self, today: NaiveDate) -> Option<TodayInView> {
        self.views.iter().find_map(|(week, view)| {
            let day = view.days.iter().position(|day| day.date == today)?;
            Some(TodayInView {
                week: *week,
                day,
                view: view.clone(),
            })
        })
    }

    /// "Mon 14" side by side, or stacked when the panel is too narrow for that.
    fn render_headings(&self, today: NaiveDate) -> impl IntoElement {
        let day_width = self.day_width();
        let is_stacked = day_width < STACKED_HEADING_WIDTH;
        let headings = self.list_days().map(|(week, index, date)| {
            let is_today = date == today;
            let weekday = date.format("%a").to_string();
            let weekday = if day_width < SINGLE_LETTER_WIDTH {
                weekday.chars().take(1).collect()
            } else {
                weekday
            };
            div()
                .absolute()
                .top_0()
                .left(px(self.find_across(week, index as f64)))
                .w(px(day_width))
                .h_full()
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
                        .child(date.day().to_string()),
                )
        });
        div()
            .flex()
            .flex_none()
            .h(px(36.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .child(div().w(px(GUTTER_WIDTH)).flex_none())
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .children(headings),
            )
    }

    fn render_bars(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let height = self.bars_height.at().max(0.) as f32;
        let mut bars = Vec::new();
        for week in self.views.keys() {
            for (key, actor) in self.bars.list(*week, |_, _| false) {
                bars.push(self.render_bar(key, actor, cx).into_any_element());
            }
        }
        let lines = self.list_days().map(|(week, index, _)| {
            div()
                .absolute()
                .top_0()
                .left(px(self.find_across(week, index as f64)))
                .w(px(1.))
                .h_full()
                .bg(solid(theme::LINE))
        });
        div()
            .flex()
            .flex_none()
            .h(px(height))
            .overflow_hidden()
            .when(height > 1., |row| {
                row.border_b_1().border_color(solid(theme::LINE))
            })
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
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .children(lines)
                    .children(bars),
            )
    }

    fn render_bar(
        &self,
        key: &BoxKey,
        actor: &Actor<Rc<Bar>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bar = actor.item.clone();
        let (color, lift) = (bar.color, actor.lift.at() as f32);
        let left = self.find_across(actor.scene, actor.left.at());
        let right = self.find_across(actor.scene, actor.left.at() + actor.width.at());
        let whole = right - left - 3.;
        let here = actor.presence.at() as f32;
        let (width, drop) = match actor.manner {
            Manner::Fold => (fold(whole, here), 0.),
            _ => (whole, (here - 1.) * 8.),
        };
        let top = actor.top.at() as f32 * ALL_DAY_ROW_HEIGHT + 2. + drop;
        let fill = blend(if bar.is_unanswered { 0x24 } else { 0x40 }, 0x80, lift);
        let event = bar.event.clone();
        let tip = event.shown.clone();
        let hover_key = key.clone();
        let store = self.store.clone();
        let seen = crate::ui::Whereabouts::default();
        div()
            .id(SharedString::from(format!("bar-{}-{}", key.0, key.1)))
            .absolute()
            .left(px(left + 2.))
            .top(px(top))
            .w(px(width.max(2.)))
            .h(px(ALL_DAY_ROW_HEIGHT - 2.))
            .overflow_hidden()
            .opacity(actor.opacity())
            .px(px(6.))
            .flex()
            .items_center()
            // Square at an end that carries on into another week.
            .rounded(px(4.))
            .when(bar.comes_in, |b| b.rounded_l(px(0.)))
            .when(bar.goes_on, |b| b.rounded_r(px(0.)))
            .bg(faded(color, fill))
            .text_xs()
            .text_color(lifted(color))
            .cursor_pointer()
            .child(seen.track())
            .when(bar.is_unanswered, |b| b.child(render_dashes(color, 4.)))
            .on_hover(cx.listener(move |panel, is_over: &bool, _, cx| {
                panel.hover(&hover_key, *is_over, cx);
            }))
            .tooltip(move |_, cx| cx.new(|_| EventTip::new(&tip)).into())
            .on_click(move |_, _, cx| {
                let from = seen.get();
                store.update(cx, |store, cx| store.pick(Some(event.clone()), from, cx));
            })
            .child(div().truncate().child(bar.event.shown.title.clone()))
    }

    fn hover(&mut self, key: &BoxKey, is_over: bool, cx: &mut Context<Self>) {
        let next = is_over.then(|| key.clone());
        // Leaving one after going onto another leaves the other be.
        if is_over || self.hovered.as_ref() == Some(key) {
            self.hovered = next;
            cx.notify();
        }
    }

    fn render_hours(&self, now: Now, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let today = self.find_today(now.date);
        // How much of today's week is in view, for what goes with it.
        let near = today.as_ref().map_or(0., |today| {
            (1. - (today.week as f64 - self.camera.at()).abs()).max(0.) as f32
        });
        let height = 24. * self.hour_height;
        let hour_lines = (1..24).map(|hour| {
            div()
                .absolute()
                .top(px(hour as f32 * self.hour_height))
                .left_0()
                .right_0()
                .h(px(1.))
                .bg(solid(theme::HOUR_LINE))
        });
        let columns = self.list_days().map(|(week, index, date)| {
            div()
                .absolute()
                .top_0()
                .left(px(self.find_across(week, index as f64)))
                .w(px(self.day_width()))
                .h_full()
                .border_l_1()
                .border_color(solid(theme::LINE))
                .when(date == now.date, |c| c.bg(faded(0xFFFFFF, 0x05)))
        });
        let mut boxes = Vec::new();
        for week in self.views.keys() {
            let store = self.store.read(cx);
            let held = self.grab.held();
            let listed = self.boxes.list(*week, |key, timed| {
                held == Some(key) || store.is_picked(&timed.event.shown.id)
            });
            for (key, actor) in listed {
                boxes.push(self.render_timed(key, actor, now, cx).into_any_element());
            }
        }
        let this = cx.entity().downgrade();
        div()
            .id("hours")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            // A swipe across is the week's, never the hours'.
            .restrict_scroll_to_axis()
            .track_scroll(&self.hours_scroll)
            .on_pinch(cx.listener(|panel, event: &PinchEvent, _, cx| panel.pinch(event, cx)))
            .child(
                div()
                    .relative()
                    .h(px(height))
                    .child(self.render_gutter(now, near))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(GUTTER_WIDTH))
                            .right_0()
                            .overflow_hidden()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|panel, event: &MouseDownEvent, window, cx| {
                                    panel.press(Pressed::Empty, event, window, cx);
                                }),
                            )
                            .children(columns)
                            .children(hour_lines)
                            .children(today.as_ref().and_then(|t| self.render_free(t, now)))
                            .children(self.render_origin())
                            .children(boxes)
                            .children(self.render_covering())
                            .children(today.as_ref().map(|t| self.render_now_line(t, now)))
                            .children(self.render_naming(cx)),
                    ),
            )
            .child(listen_to_pointer(this))
    }

    /// The hours down the side, over the sky, with the time now.
    fn render_gutter(&self, now: Now, near: f32) -> impl IntoElement {
        let now_down = self.find_down(now.minute);
        let labels = (1..24).map(|hour| {
            let down = hour as f32 * self.hour_height;
            // The time now, with the sun over it, sits where the nearest
            // one would be.
            let above = if down < now_down { SUN_SIZE } else { 0. };
            let clear = (((down - now_down).abs() - above) / 16.).clamp(0., 1.);
            let hidden = if clear < 1. { near } else { 0. };
            div()
                .absolute()
                .top(px(down - 8.))
                .right(px(7.))
                .text_xs()
                .text_color(faded(0xFFFFFF, 0x9E))
                .opacity(1. - hidden)
                .child(format_hour(hour))
        });
        let nod = self.now_nod.at() as f32;
        let time = div()
            .absolute()
            .top(px(now_down - 9.))
            .right(px(3. - nod))
            .px(px(5. + nod.max(0.)))
            .h(px(18.))
            .flex()
            .items_center()
            .rounded(px(9.))
            .bg(solid(theme::ACCENT))
            .text_size(px(11.))
            .text_color(solid(0xFFFFFF))
            .font_weight(FontWeight::SEMIBOLD)
            .opacity(near)
            .child(format_clock(Local::now()));
        div()
            .absolute()
            .top_0()
            .left_0()
            .w(px(GUTTER_WIDTH))
            .h_full()
            .child(render_sky(self.hour_height, now.minute as f32 / 60., near))
            .children(labels)
            .when(near > 0., |gutter| gutter.child(time))
            .children(self.render_hint())
    }

    /// The time something held would land at, beside it.
    fn render_hint(&self) -> Option<impl IntoElement> {
        let at = match &self.grab {
            Grab::Moving { .. } => self.find_landing()?.0,
            Grab::Stretching { .. } => self.find_landing()?.1,
            Grab::Covering { from, to } => {
                let (first, last) = cover_slots(from.minute, to.minute);
                let edge = if to.minute < from.minute { first } else { last };
                find_slots(self.week, from.day, edge, edge)?.0
            }
            _ => return None,
        };
        let down = match &self.grab {
            Grab::Moving { key, .. } => self.boxes.get(key)?.top.at(),
            Grab::Stretching { key, .. } => {
                let actor = self.boxes.get(key)?;
                actor.top.at() + actor.height.at()
            }
            Grab::Covering { to, .. } => to.minute,
            _ => return None,
        };
        Some(
            div()
                .absolute()
                .top(px(self.find_down(down) - 9.))
                .right(px(2.))
                .px(px(5.))
                .h(px(18.))
                .flex()
                .items_center()
                .rounded(px(9.))
                .bg(solid(theme::RAISED))
                .text_size(px(10.))
                .text_color(solid(theme::TEXT))
                .child(format_clock_at(at)),
        )
    }

    fn render_now_line(&self, today: &TodayInView, now: Now) -> impl IntoElement {
        div()
            .absolute()
            .top(px(self.find_down(now.minute) - 1.))
            .left(px(self.find_across(today.week, today.day as f64)))
            .w(px(self.day_width()))
            .h(px(2.))
            .bg(solid(theme::ACCENT))
            .child(
                div()
                    .absolute()
                    .left(px(-3.))
                    .top(px(-3.))
                    .size(px(8.))
                    .rounded_full()
                    .bg(solid(theme::ACCENT)),
            )
    }

    /// The time free from now until the next thing today.
    fn render_free(&self, today: &TodayInView, now: Now) -> Option<impl IntoElement> {
        if today.view.is_busy_at(now.unix) {
            return None;
        }
        let next = today.view.find_next_after(today.day, now.unix)?;
        let minutes = next.spot.top - now.minute;
        if (minutes as f32) < MIN_FREE_MINUTES {
            return None;
        }
        let height = self.find_down(minutes) - 3.;
        let length = format_length(next.event.shown.starts_at - now.unix);
        // Too narrow for both on a line: the length, with "free" under it.
        let lines = if self.day_width() < ROOMY {
            vec![length, "free".to_string()]
        } else {
            vec![format!("{length} free")]
        };
        let has_room = height > 8. + 14. * lines.len() as f32;
        Some(
            div()
                .absolute()
                .top(px(self.find_down(now.minute) + 1.))
                .left(px(self.find_across(today.week, today.day as f64) + 1.))
                .w(px(self.day_width() - 1.))
                .h(px(height))
                .overflow_hidden()
                .border_l_2()
                .border_color(faded(theme::ACCENT, 0x80))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(faded(theme::ACCENT, 0x22), 0.),
                    linear_color_stop(faded(theme::ACCENT, 0x05), 1.),
                ))
                .px(px(6.))
                .pt(px(5.))
                .text_size(px(11.))
                .line_height(px(14.))
                .text_color(solid(0xC98A86))
                .when(has_room, |free| {
                    free.children(lines.into_iter().map(|line| div().truncate().child(line)))
                }),
        )
    }

    /// An outline where the event in the hand came from.
    fn render_origin(&self) -> Option<impl IntoElement> {
        let key = self.grab.held()?;
        let actor = self.boxes.get(key)?;
        let spot = actor.item.spot;
        Some(
            div()
                .absolute()
                .left(px(self.find_across(actor.scene, spot.left) + 1.))
                .top(px(self.find_down(spot.top) + 1.))
                .w(px(spot.width as f32 * self.day_width() - 2.))
                .h(px(self.find_down(spot.height) - 2.))
                .rounded(px(5.))
                .border_1()
                .border_dashed()
                .border_color(solid(0x6A6C75)),
        )
    }

    /// Empty time being dragged over.
    fn render_covering(&self) -> Option<impl IntoElement> {
        let Grab::Covering { from, to } = &self.grab else {
            return None;
        };
        let (first, last) = cover_slots(from.minute, to.minute);
        let span = find_slots(self.week, from.day, first, last)?;
        Some(
            div()
                .absolute()
                .left(px(self.find_across(self.week, from.day as f64) + 1.))
                .top(px(self.find_down(first as f64)))
                .w(px(self.day_width() - 2.))
                .h(px(self.find_down((last - first) as f64)))
                .overflow_hidden()
                .rounded(px(5.))
                .bg(faded(0xFFFFFF, 0x16))
                .border_1()
                .border_color(faded(0xFFFFFF, 0x50))
                .px(px(7.))
                .text_xs()
                .line_height(px(EVENT_LINE_HEIGHT))
                .child(div().truncate().child(if self.day_width() < ROOMY {
                    format_tight_span(span)
                } else {
                    format_span(span)
                })),
        )
    }

    /// A new event being named, and the calendar it'll go on.
    fn render_naming(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let naming = self.naming.as_ref()?;
        let calendar = naming.calendar()?;
        let color = calendar.color;
        let height = self
            .find_down((naming.to - naming.from) as f64)
            .max(NAMING_HEIGHT);
        Some(
            div()
                .id("naming")
                .absolute()
                .left(px(self.find_across(naming.week, naming.day as f64) + 1.))
                .top(px(self.find_down(naming.from as f64)))
                .w(px(self.day_width() - 2.))
                .h(px(height))
                .overflow_hidden()
                .rounded(px(5.))
                .bg(tinted(color, 0x70))
                .border_1()
                .border_color(solid(color))
                .shadow(cast_shadow(1.))
                .text_xs()
                .text_color(lifted(color))
                // Presses here are for the field, not the time behind it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Input::new(&naming.input)
                        .xsmall()
                        .appearance(false)
                        .text_color(solid(0xFFFFFF)),
                )
                .child(
                    div()
                        .id("naming-calendar")
                        .mx(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .cursor_pointer()
                        .hover(|c| c.text_color(solid(0xFFFFFF)))
                        .on_click(cx.listener(|panel, _, _, cx| panel.choose_next_calendar(cx)))
                        .child(
                            div()
                                .size(px(6.))
                                .flex_none()
                                .rounded_full()
                                .bg(solid(color)),
                        )
                        .child(div().min_w_0().truncate().child(calendar.title.clone())),
                ),
        )
    }

    fn render_timed(
        &self,
        key: &BoxKey,
        actor: &Actor<Rc<TimedBox>>,
        now: Now,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let timed = actor.item.clone();
        let shown = &timed.event.shown;
        let color = timed.color;
        let lift = (actor.lift.at() as f32).clamp(0., 1.);
        // How far past hovered it is to picked.
        let pick = ((lift - 0.5) * 2.).clamp(0., 1.);
        let is_held = self.grab.held() == Some(key);
        let store = self.store.read(cx);
        let is_done = shown.ends_at <= now.unix;
        let can_stretch = timed.is_last_day && store.can_edit(&timed.event);

        let whole = actor.width.at() as f32 * self.day_width();
        let here = actor.presence.at() as f32;
        let (width, drop) = match actor.manner {
            Manner::Fold => (fold(whole, here), 0.),
            _ => (whole, (here - 1.) * 12.),
        };
        let left = self.find_across(actor.scene, actor.left.at()) + actor.pull.0.at() as f32;
        let top = self.find_down(actor.top.at()) + actor.pull.1.at() as f32 + drop;
        let height = self.find_down(actor.height.at());
        // Finished events fade, so what's left of the day stands out.
        let fade = if is_done { 0.45 + 0.55 * lift } else { 1. };

        // What it says, laid out for the size it's going to.
        let starts_in = shown.starts_at - now.unix;
        let is_soon = timed.is_first_day && (1..=WARM_FOR).contains(&starts_in) && !is_held;
        let format = if width < ROOMY {
            format_tight_span
        } else {
            format_span
        };
        let time = if is_held {
            self.find_landing().map(format).unwrap_or_default()
        } else if is_soon {
            format_wait(starts_in)
        } else {
            format((shown.starts_at, shown.ends_at))
        };
        let text = self.render_text(&timed, actor, time);

        let fill = blend(if timed.is_unanswered { 0x24 } else { 0x40 }, 0x80, lift);
        // On now: it fills as it goes.
        let is_on = shown.starts_at <= now.unix && now.unix < shown.ends_at && timed.is_first_day;
        let run = is_on.then(|| {
            let through = (now.minute - timed.spot.top) / timed.spot.height.max(1.);
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(relative(through.clamp(0., 1.) as f32))
                .bg(faded(color, 0x38))
        });
        let sweep = store
            .find_sweep(&timed.event)
            .filter(|_| !cx.reduce_motion())
            .map(render_sweep);
        let edge = if is_soon {
            solid(theme::ACCENT)
        } else {
            faded(color, blend(0, 0xFF, pick))
        };

        let (press_key, end_key, hover_key) = (key.clone(), key.clone(), key.clone());
        let tip = shown.clone();
        // A frame in the window's colour keeps stacked boxes apart.
        div()
            .id(SharedString::from(format!("event-{}-{}", key.0, key.1)))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width.max(4.)))
            .h(px(height))
            .p(px(1.))
            .rounded(px(6.))
            .opacity(actor.opacity())
            .bg(solid(theme::WINDOW))
            .shadow(cast_shadow(lift * if is_held { 1.3 } else { 0.9 }))
            .cursor(if is_held {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::PointingHand
            })
            .on_hover(cx.listener(move |panel, is_over: &bool, _, cx| {
                panel.hover(&hover_key, *is_over, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, window, cx| {
                    panel.press(Pressed::Event(press_key.clone()), event, window, cx);
                }),
            )
            .when(self.grab.is_idle(), |b| {
                b.tooltip(move |_, cx| cx.new(|_| EventTip::new(&tip)).into())
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .overflow_hidden()
                    .rounded(px(5.))
                    .opacity(fade)
                    .bg(tinted(color, fill))
                    .children(run)
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3. + 2. * pick))
                            .bg(solid(color)),
                    )
                    .child(text)
                    .children(sweep)
                    .when(timed.is_unanswered && pick < 1., |b| {
                        b.child(render_dashes(color, 5.))
                    })
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(edge),
                    )
                    .when(can_stretch, |b| {
                        b.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(HANDLE_HEIGHT.min(height / 3.)))
                                .cursor(CursorStyle::ResizeUpDown)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(
                                        move |panel, event: &MouseDownEvent, window, cx| {
                                            panel.press(
                                                Pressed::EventEnd(end_key.clone()),
                                                event,
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .mt(px(2.))
                                        .w(px(18.))
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(lifted(color))
                                        .opacity((lift * 1.4).min(0.7)),
                                ),
                        )
                    }),
            )
    }

    /// An event's title, its other calendars' dots, and `time` underneath
    /// when there's a line for it.
    fn render_text(
        &self,
        timed: &TimedBox,
        actor: &Actor<Rc<TimedBox>>,
        time: String,
    ) -> impl IntoElement {
        let width = actor.width.target() as f32 * self.day_width() - 2.;
        let height = self.find_down(actor.height.target()) - 2.;
        // Titles wrap rather than shrinking to "Desi…", unless the box is
        // too narrow for whole words. The time goes underneath when there's
        // a line to spare, and a box sharing its hour gives that line to
        // the title first.
        let lines = ((height - 4.) / EVENT_LINE_HEIGHT).floor().max(1.) as usize;
        let wraps = width >= MIN_WRAPPING_WIDTH;
        let is_full_width = actor.width.target() > 0.99 || timed.is_full_width;
        let shows_time = lines >= 3 || (lines == 2 && (is_full_width || !wraps));
        let title_lines = if shows_time { lines - 1 } else { lines };
        let dots = timed.other_colors.iter().map(|color| {
            div()
                .mt(px(4.))
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(solid(*color))
        });
        div()
            .absolute()
            .left(px(8.))
            .top(px(2.))
            .w(px((width - 13.).max(4.)))
            .text_xs()
            .line_height(px(EVENT_LINE_HEIGHT))
            .text_color(lifted(timed.color))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .map(|title| {
                                if wraps && title_lines > 1 {
                                    title.line_clamp(title_lines)
                                } else {
                                    title.truncate()
                                }
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(timed.event.shown.title.clone()),
                    )
                    .children(dots),
            )
            .when(shows_time, |text| {
                text.child(div().opacity(0.8).truncate().child(time))
            })
    }
}

/// The width of something folding to its colour bar, `here` from 0 to 1.
fn fold(whole: f32, here: f32) -> f32 {
    let bar = 4.;
    bar + (whole - bar) * here.max(0.)
}

/// Part of the way (0 to 1) from one opacity to another.
fn blend(from: u8, to: u8, part: f32) -> u8 {
    let (from, to) = (f32::from(from), f32::from(to));
    (from + (to - from) * part.clamp(0., 1.)).round() as u8
}

/// The edge of an invite you haven't said yes to.
fn render_dashes(color: u32, rounded: f32) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(rounded))
        .border_1()
        .border_dashed()
        .border_color(faded(color, 0xC0))
}

/// Green across an event just said yes to.
fn render_sweep(began: std::time::Instant) -> impl IntoElement {
    let through = progress(began, SWEEP_FOR, std::time::Instant::now());
    let across = crate::motion::ease_in_out(through) as f32;
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(across * 1.6 - 0.6))
        .w(relative(0.6))
        .bg(linear_gradient(
            90.,
            linear_color_stop(faded(theme::YES, 0x00), 0.),
            linear_color_stop(faded(theme::YES, 0xB0), 1.),
        ))
}

/// Draws nothing, and hears the pointer wherever it goes: a drag carries on
/// outside the panel, and a swipe is taken before the hours scroll.
fn listen_to_pointer(panel: WeakEntity<WeekPanel>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let this = panel.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = this.update(cx, |panel, cx| {
                    if panel.grab.is_idle() {
                        return;
                    }
                    // Let go where the window couldn't hear it. A press that
                    // hasn't moved waits: a stray move isn't a release.
                    let hand = panel.find_hand(event.position);
                    if event.pressed_button == Some(MouseButton::Left) {
                        panel.move_hand(event.position, cx);
                    } else if panel.grab.has_moved(hand) {
                        panel.lose_hold();
                        cx.notify();
                    }
                });
            });
            let this = panel.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                // Pressed again without being let go: that wasn't heard. The
                // press goes on to whatever it's on.
                if phase == DispatchPhase::Capture {
                    let _ = this.update(cx, |panel, cx| {
                        if !panel.grab.is_idle() {
                            panel.lose_hold();
                            cx.notify();
                        }
                    });
                }
            });
            let this = panel.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    let _ = this.update(cx, |panel, cx| panel.let_go(event.position, window, cx));
                }
            });
            let this = panel.clone();
            window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let is_taken = this
                    .update(cx, |panel, cx| {
                        panel.bounds.contains(&event.position) && panel.take_scroll(event, cx)
                    })
                    .unwrap_or(false);
                if is_taken {
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .size_0()
}
