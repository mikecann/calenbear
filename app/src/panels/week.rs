//! The Week panel: seven days by the hour, all-day events along the top.
//! What it shows and how it moves is here; `week_view` works a week out,
//! `week_draw` draws it, and `grab` is what the pointer has hold of.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use calenbear_core::{find_time, CalendarInfo, Swipe, SwipePhase, Swiped, SLOT_MINUTES};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone, Timelike};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::grab::{Dropped, Grab, Hand, Pressed};
use crate::motion::{give, Closeness, Cue, Feel, FrameClock, Glide, Manner, Spot, Stage};
use crate::panels::week_view::{find_monday, find_week_number, Bar, BoxKey, TimedBox, WeekView};
use crate::panels::PanelActions;
use crate::shell::ClearPick;
use crate::store::CalendarStore;
use crate::ui::{measure, DateHeader, TitleSlide};

pub const GUTTER_WIDTH: f32 = 52.;
pub const ALL_DAY_ROW_HEIGHT: f32 = 22.;
/// How tall an hour is until it's pinched, and how far it can be.
const HOUR_HEIGHT: f32 = 48.;
const HOUR_HEIGHTS: std::ops::RangeInclusive<f32> = 34. ..=130.;
/// The hour the week opens scrolled to.
const MORNING_HOUR: f32 = 7.;
/// How far down the panel now sits when it's gone to.
const NOW_DOWN: f32 = 0.35;
/// How far events off the panel's edge are pulled when dragged near it.
const EDGE: f32 = 36.;
/// Pixels a second the hours scroll at while something's held at the edge.
const EDGE_SPEED: f32 = 480.;
/// The furthest an event that won't move gives, in pixels.
const MOST_GIVE: f32 = 26.;
/// How much later days trail when the weeks slide past: a week's worth of
/// a day's width, for each week a second it's going.
const TRAIL: f64 = 0.05;

/// A new event waiting for its name.
pub struct Naming {
    /// The week and day it's on, and from and to minutes.
    pub week: i64,
    pub day: i64,
    pub from: i64,
    pub to: i64,
    pub input: Entity<InputState>,
    /// The calendars it can go on, and which it will.
    pub calendars: Vec<CalendarInfo>,
    pub chosen: usize,
    _entered: Subscription,
}

impl Naming {
    pub fn calendar(&self) -> Option<&CalendarInfo> {
        self.calendars.get(self.chosen)
    }

    /// Its start and end in unix seconds.
    pub fn find_span(&self) -> Option<(i64, i64)> {
        find_slots(self.week, self.day, self.from, self.to)
    }
}

/// From and to minutes on a day of a week, in unix seconds.
pub fn find_slots(week: i64, day: i64, from: i64, to: i64) -> Option<(i64, i64)> {
    let date = find_monday(week).checked_add_days(Days::new(u64::try_from(day).ok()?))?;
    let (starts_at, ends_at) = (find_time(date, from, &Local)?, find_time(date, to, &Local)?);
    // Over the hour the clocks skip, both can be the same time or less.
    let least = if to > from { SLOT_MINUTES * 60 } else { 0 };
    Some((starts_at, ends_at.max(starts_at + least)))
}

pub struct WeekPanel {
    pub(super) store: Entity<CalendarStore>,
    /// The week shown, or being slid to, by number (`find_week_number`).
    pub(super) week: i64,
    /// Where between weeks the panel's looking, in weeks.
    pub(super) camera: Glide,
    /// The weeks in view, worked out.
    pub(super) views: BTreeMap<i64, Rc<WeekView>>,
    /// The calendars changed: work them out again.
    is_stale: bool,
    /// Where the pointer last was with the button down.
    hand_at: Point<Pixels>,
    /// The start and end of the event in the hand when it was picked up.
    held_from: Option<(i64, i64)>,
    pub(super) boxes: Stage<BoxKey, Rc<TimedBox>>,
    pub(super) bars: Stage<BoxKey, Rc<Bar>>,
    pub(super) bars_height: Glide,
    title: TitleSlide,
    clock: FrameClock,
    pub(super) hour_height: f32,
    pub(super) hours_scroll: ScrollHandle,
    /// Where the hours are being scrolled to, while they are.
    scrolling: Option<Glide>,
    scrolled_to_morning: bool,
    /// The panel in the window.
    pub(super) bounds: Bounds<Pixels>,
    pub(super) grab: Grab<BoxKey>,
    swipe: Swipe,
    last_scroll_at: Instant,
    pub(super) hovered: Option<BoxKey>,
    pub(super) naming: Option<Naming>,
    /// The box of an event just named, already on screen.
    just_named: Option<String>,
    /// The now line's time gives a nod when it's gone to.
    pub(super) now_nod: Glide,
    pub(super) focus: FocusHandle,
    _store_changed: Subscription,
}

impl WeekPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let week = find_week_number(Local::now().date_naive());
        let store_changed = cx.observe(&store, |panel, _, cx| {
            panel.is_stale = true;
            cx.notify();
        });
        let hour_height = store.read(cx).hour_height().unwrap_or(HOUR_HEIGHT);
        let mut panel = Self {
            store,
            week,
            camera: Glide::at_rest(week as f64),
            views: BTreeMap::new(),
            is_stale: true,
            hand_at: Point::default(),
            held_from: None,
            boxes: Stage::new(Closeness {
                across: 0.002,
                down: 0.3,
            }),
            bars: Stage::new(Closeness {
                across: 0.002,
                down: 0.01,
            }),
            bars_height: Glide::at_rest(0.),
            title: TitleSlide::new(format_title(week)),
            clock: FrameClock::default(),
            hour_height: hour_height.clamp(*HOUR_HEIGHTS.start(), *HOUR_HEIGHTS.end()),
            hours_scroll: ScrollHandle::new(),
            scrolling: None,
            scrolled_to_morning: false,
            bounds: Bounds::default(),
            grab: Grab::Idle,
            swipe: Swipe::default(),
            last_scroll_at: Instant::now(),
            hovered: None,
            naming: None,
            just_named: None,
            now_nod: Glide::at_rest(0.),
            focus: cx.focus_handle(),
            _store_changed: store_changed,
        };
        panel.want_weeks(cx);
        panel
    }

    /// Asks for the week shown and the ones either side, so a swipe finds
    /// them already there.
    fn want_weeks(&mut self, cx: &mut Context<Self>) {
        let midnight = |week| calenbear_core::get_local_midnight(find_monday(week), &Local);
        let (starts_at, ends_at) = (midnight(self.week - 1), midnight(self.week + 2));
        let viewer = cx.entity_id();
        self.store.update(cx, |store, cx| {
            store.want_dates(viewer, starts_at, ends_at, cx)
        });
    }

    pub fn show_week_of(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        self.slide_to(find_week_number(date), cx);
    }

    /// Slides to a week. One far off comes in as if it were next door.
    fn slide_to(&mut self, week: i64, cx: &mut Context<Self>) {
        if week == self.week {
            return;
        }
        let turn = (week - self.week).signum();
        let away = week as f64 - self.camera.at();
        if away.abs() > 2. {
            self.camera
                .hold(week as f64 - turn as f64, self.camera.speed());
        }
        self.finish_naming(false, cx);
        self.lose_hold();
        self.week = week;
        self.camera.aim(week as f64);
        self.title.show(format_title(week), turn as f32);
        self.want_weeks(cx);
        cx.notify();
    }

    /// This week, scrolled to now, with a nod from the now line.
    fn go_to_now(&mut self, cx: &mut Context<Self>) {
        let now = Local::now();
        self.show_week_of(now.date_naive(), cx);
        let minute = f64::from(now.hour() * 60 + now.minute());
        self.scroll_to_minute(minute, NOW_DOWN);
        self.now_nod.hold(0., 130.);
        cx.notify();
    }

    /// Brings what's at `starts_at` into view.
    pub fn reveal(&mut self, starts_at: i64, all_day: bool, cx: &mut Context<Self>) {
        let Some(at) = Local.timestamp_opt(starts_at, 0).single() else {
            return;
        };
        self.show_week_of(at.date_naive(), cx);
        let minute = f64::from(at.hour() * 60 + at.minute());
        let top = minute as f32 / 60. * self.hour_height + f32::from(self.hours_scroll.offset().y);
        let height = f32::from(self.hours_scroll.bounds().size.height);
        if !all_day && (top < 8. || top > height - 60.) {
            self.scroll_to_minute(minute, 0.3);
        }
        cx.notify();
    }

    /// Scrolls the hours so `minute` is `down` (0 to 1) the panel.
    fn scroll_to_minute(&mut self, minute: f64, down: f32) {
        let height = f32::from(self.hours_scroll.bounds().size.height);
        let most = (24. * self.hour_height - height).max(0.);
        let to = (minute as f32 / 60. * self.hour_height - height * down).clamp(0., most);
        let mut glide = Glide::at_rest(f64::from(-f32::from(self.hours_scroll.offset().y)));
        glide.aim(f64::from(to));
        self.scrolling = Some(glide);
    }

    /// The first and last week in view: two while sliding between them.
    pub(super) fn list_weeks_in_view(&self) -> Vec<i64> {
        let (first, last) = (self.camera.at().floor(), self.camera.at().ceil());
        (first as i64..=last as i64).collect()
    }

    pub(super) fn day_width(&self) -> f32 {
        ((f32::from(self.bounds.size.width) - GUTTER_WIDTH) / 7.).max(1.)
    }

    /// Where a day (from 0, Monday, or part of one) of `week` is across the
    /// strip, in pixels. While weeks slide past, later days trail a little.
    pub(super) fn find_across(&self, week: i64, day: f64) -> f32 {
        let day = (week as f64 - self.camera.at()) * 7. + day;
        let trail = TRAIL * self.camera.speed().clamp(-8., 8.);
        let ahead = if trail > 0. { day } else { 7. - day };
        let trailing = trail * ahead.clamp(0., 7.) / 7.;
        ((day + trailing) * f64::from(self.day_width())) as f32
    }

    pub(super) fn find_down(&self, minute: f64) -> f32 {
        minute as f32 / 60. * self.hour_height
    }

    /// Where the pointer is in the week.
    pub(super) fn find_hand(&self, at: Point<Pixels>) -> Hand {
        let hours = self.hours_scroll.bounds();
        let across = f32::from(at.x - self.bounds.left()) - GUTTER_WIDTH;
        let down = f32::from(at.y - hours.top() - self.hours_scroll.offset().y);
        Hand {
            x: f32::from(at.x),
            y: f32::from(at.y),
            day: ((across / self.day_width()).floor() as i64).clamp(0, 6),
            minute: f64::from(down / self.hour_height * 60.),
        }
    }

    pub(super) fn press(
        &mut self,
        what: Pressed<BoxKey>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press while naming keeps what's named, and is only that: what's
        // under an event doesn't hear it too.
        if self.naming.is_some() {
            self.finish_naming(true, cx);
            window.focus(&self.focus, cx);
            cx.stop_propagation();
            return;
        }
        // Nothing's picked up while the week's still going past.
        if (self.camera.at() - self.week as f64).abs() > 0.02 {
            return;
        }
        self.scrolling = None;
        if self.grab.is_idle() {
            self.hand_at = event.position;
            self.held_from = match &what {
                Pressed::Event(key) | Pressed::EventEnd(key) => self.find_shown_span(key),
                Pressed::Empty => None,
            };
        }
        self.grab.press(what, self.find_hand(event.position));
        cx.notify();
    }

    fn find_timed(&self, key: &BoxKey) -> Option<Rc<TimedBox>> {
        self.boxes.get(key).map(|actor| actor.item.clone())
    }

    fn find_shown_span(&self, key: &BoxKey) -> Option<(i64, i64)> {
        let shown = &self.find_timed(key)?.event.shown;
        Some((shown.starts_at, shown.ends_at))
    }

    /// Where the event in the hand would land: its new start and end, from
    /// where it was when it was picked up.
    pub(super) fn find_landing(&self) -> Option<(i64, i64)> {
        self.grab.held()?;
        let span = self.held_from?;
        Some(self.grab.find_landing(span).unwrap_or(span))
    }

    /// The pointer's moved, with the button down.
    pub(super) fn move_hand(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.hand_at = at;
        self.move_grab(cx);
        cx.notify();
    }

    /// Follows the pointer with whatever it has hold of, scrolling when
    /// it's by the edge. Whether it's scrolling.
    fn follow_hand(&mut self, seconds: f64, cx: &mut Context<Self>) -> bool {
        if self.grab.is_idle() {
            return false;
        }
        let at = self.hand_at;
        let mut is_scrolling = false;
        if self.grab.is_dragging() && self.grab.find_tug().is_none() {
            let view = self.hours_scroll.bounds();
            let push = if at.y < view.top() + px(EDGE) {
                1.
            } else if at.y > view.bottom() - px(EDGE) {
                -1.
            } else {
                0.
            };
            let offset = self.hours_scroll.offset();
            let least = f32::from(view.size.height) - 24. * self.hour_height;
            let least = least.min(0.);
            let y = (f32::from(offset.y) + push * EDGE_SPEED * seconds as f32).clamp(least, 0.);
            if push != 0. && y != f32::from(offset.y) {
                self.hours_scroll.set_offset(point(offset.x, px(y)));
                is_scrolling = true;
            }
        }
        self.move_grab(cx);
        is_scrolling
    }

    /// Has what's in the hand where the hand is: a press that's gone far
    /// enough becomes a drag, or a tug at what won't move.
    fn move_grab(&mut self, cx: &mut Context<Self>) {
        let hand = self.find_hand(self.hand_at);
        let mut why_fixed = None;
        let is_new_drag = {
            let (store, boxes) = (self.store.read(cx), &self.boxes);
            let why = std::cell::RefCell::new(&mut why_fixed);
            self.grab.follow(hand, |key| {
                let reason = boxes
                    .get(key)
                    .and_then(|actor| store.find_why_fixed(&actor.item.event));
                let is_fixed = reason.is_some();
                **why.borrow_mut() = reason;
                is_fixed
            })
        };
        if let (true, Some(reason)) = (is_new_drag, why_fixed) {
            self.store
                .update(cx, |store, cx| store.show_notice(reason, None, cx));
        }
        if let Some((key, across, down)) = self.grab.find_tug() {
            let (key, across, down) = (key.clone(), give(across, MOST_GIVE), give(down, MOST_GIVE));
            if let Some(actor) = self.boxes.get_mut(&key) {
                actor.pull.0.put(f64::from(across));
                actor.pull.1.put(f64::from(down));
            }
        }
    }

    /// The pointer lets go of whatever it has hold of.
    pub(super) fn let_go(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grab.is_idle() {
            return;
        }
        // It may have moved since the last frame.
        self.move_hand(at, cx);
        let landing = self.find_landing();
        self.spring_back();
        match self.grab.release() {
            Dropped::Nothing => {}
            Dropped::Clicked(key) => {
                if let Some(timed) = self.find_timed(&key) {
                    let from = self.find_box_bounds(&key);
                    self.store.update(cx, |store, cx| {
                        store.pick(Some(timed.event.clone()), from, cx)
                    });
                }
            }
            Dropped::ClickedEmpty => self.store.update(cx, |store, cx| store.clear_pick(cx)),
            Dropped::Changed(key) => {
                self.is_stale = true;
                let (Some(timed), Some(span)) = (self.find_timed(&key), landing) else {
                    return;
                };
                if let Some(from) = self.held_from {
                    self.store.update(cx, |store, cx| {
                        store.move_event(&timed.event, from, span, cx);
                    });
                }
            }
            Dropped::Covered { day, from, to } => self.start_naming(day, from, to, window, cx),
        }
        cx.notify();
    }

    /// Let go of somewhere the release wasn't heard: nothing's changed.
    pub(super) fn lose_hold(&mut self) {
        self.spring_back();
        self.grab.cancel();
        self.is_stale = true;
    }

    /// One pulled at springs back.
    fn spring_back(&mut self) {
        if let Some(key) = self.grab.find_tug().map(|(key, _, _)| key.clone()) {
            if let Some(actor) = self.boxes.get_mut(&key) {
                actor.pull.0.aim(0.);
                actor.pull.1.aim(0.);
            }
        }
    }

    /// Where a box is in the window.
    fn find_box_bounds(&self, key: &BoxKey) -> Option<Bounds<Pixels>> {
        let actor = self.boxes.get(key)?;
        let hours = self.hours_scroll.bounds();
        let left =
            self.bounds.left() + px(GUTTER_WIDTH + self.find_across(actor.scene, actor.left.at()));
        let top = hours.top() + self.hours_scroll.offset().y + px(self.find_down(actor.top.at()));
        let width = px(actor.width.at() as f32 * self.day_width());
        let height = px(self.find_down(actor.height.at()));
        // Only what's in view: a long one scrolled part off flies from
        // what's showing of it.
        let bounds = Bounds::new(point(left, top), size(width, height));
        Some(bounds.intersect(&hours))
    }

    fn start_naming(
        &mut self,
        day: i64,
        from: i64,
        to: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let calendars = self.store.read(cx).list_calendars_to_add_to();
        if calendars.is_empty() {
            self.store.update(cx, |store, cx| {
                store.show_notice(
                    "Connect a Google account to add events here".into(),
                    None,
                    cx,
                )
            });
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("New event"));
        input.update(cx, |input, cx| input.focus(window, cx));
        let entered = cx.subscribe_in(
            &input,
            window,
            |panel, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    panel.finish_naming(true, cx);
                    panel.focus.focus(window, cx);
                }
            },
        );
        self.naming = Some(Naming {
            week: self.week,
            day,
            from,
            to,
            input,
            calendars,
            chosen: 0,
            _entered: entered,
        });
    }

    /// Done naming: adds the event when it's to be kept and has a name.
    fn finish_naming(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.take() else {
            return;
        };
        cx.notify();
        let title = naming.input.read(cx).value().trim().to_string();
        let (Some(calendar), Some(span)) = (naming.calendar(), naming.find_span()) else {
            return;
        };
        if keep && !title.is_empty() {
            self.just_named = self.store.update(cx, |store, cx| {
                store.create_event(&title, span, &calendar.id, cx)
            });
        }
    }

    /// The new event goes on the next calendar along.
    pub(super) fn choose_next_calendar(&mut self, cx: &mut Context<Self>) {
        if let Some(naming) = &mut self.naming {
            naming.chosen = (naming.chosen + 1) % naming.calendars.len().max(1);
            cx.notify();
        }
    }

    /// Escape: lets go of a drag or a new event, or else clears the pick.
    fn back_out(&mut self, _: &ClearPick, window: &mut Window, cx: &mut Context<Self>) {
        self.spring_back();
        if self.naming.is_some() {
            self.finish_naming(false, cx);
            self.focus.focus(window, cx);
        } else if self.grab.cancel() {
            self.is_stale = true;
        } else {
            cx.propagate();
        }
        cx.notify();
    }

    /// Two fingers across turn the week, one a swipe. Anything else scrolls
    /// the hours as usual.
    pub(super) fn take_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        self.scrolling = None;
        let ScrollDelta::Pixels(delta) = event.delta else {
            return false;
        };
        if self.grab.is_dragging() || self.naming.is_some() {
            return false;
        }
        let now = Instant::now();
        let seconds = now
            .saturating_duration_since(self.last_scroll_at)
            .as_secs_f32();
        self.last_scroll_at = now;
        let phase = match event.touch_phase {
            TouchPhase::Started => SwipePhase::Began,
            TouchPhase::Ended => SwipePhase::Ended,
            _ => SwipePhase::Moved,
        };
        let width = self.day_width() * 7.;
        let swiped = self.swipe.take(
            phase,
            f32::from(delta.x),
            f32::from(delta.y),
            seconds,
            width,
        );
        match swiped {
            Swiped::Nothing => return false,
            Swiped::Swallowed => return true,
            Swiped::Pulled { by, speed } => {
                self.hovered = None;
                self.camera.hold(
                    self.week as f64 + f64::from(by / width),
                    f64::from(speed / width),
                );
            }
            Swiped::LetGo { turn } => self.slide_to(self.week + i64::from(turn), cx),
        }
        cx.notify();
        true
    }

    /// Pinching stretches the hours about the pointer.
    pub(super) fn pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        self.scrolling = None;
        let was = self.hour_height;
        self.hour_height =
            (was * (1. + event.delta)).clamp(*HOUR_HEIGHTS.start(), *HOUR_HEIGHTS.end());
        let view = self.hours_scroll.bounds();
        let offset = self.hours_scroll.offset();
        let under = f32::from(event.position.y - view.top() - offset.y);
        let y = f32::from(offset.y) + under * (1. - self.hour_height / was);
        let least = (f32::from(view.size.height) - 24. * self.hour_height).min(0.);
        self.hours_scroll
            .set_offset(point(offset.x, px(y.clamp(least, 0.))));
        if event.phase == TouchPhase::Ended {
            let height = self.hour_height;
            self.store
                .update(cx, |store, _| store.set_hour_height(height));
        }
        cx.notify();
    }

    /// Works out the weeks in view, and sends every box to where it should
    /// be.
    fn arrange(&mut self, is_still: bool, cx: &App) {
        let weeks = self.list_weeks_in_view();
        let is_same = self.views.keys().copied().eq(weeks.iter().copied());
        let held = self.grab.held().cloned();
        if is_same && !self.is_stale && held.is_none() {
            return;
        }
        let store = self.store.read(cx);
        if self.is_stale {
            self.views.clear();
            self.is_stale = false;
        }
        self.views.retain(|week, _| weeks.contains(week));
        for week in &weeks {
            self.views
                .entry(*week)
                .or_insert_with(|| Rc::new(WeekView::build(store, *week)));
        }
        let landing = self.find_landing();
        let find_manner = |box_id: &str, calendar_id: &str| {
            if self.just_named.as_deref() == Some(box_id) {
                Manner::There
            } else if store.is_unfolding(calendar_id) {
                Manner::Fold
            } else {
                Manner::Drop
            }
        };
        let mut boxes = Vec::new();
        let mut bars = Vec::new();
        for (week, view) in &self.views {
            boxes.extend(view.timed.iter().map(|(key, timed)| {
                Cue {
                    key: key.clone(),
                    spot: landing
                        .filter(|_| held.as_ref().is_some_and(|held| held.0 == key.0))
                        .and_then(|landing| {
                            let from = self.held_from.unwrap_or(landing);
                            // Its other days' boxes go as they leave the
                            // week; the one in the hand stays there.
                            let gone = Spot {
                                height: 0.,
                                ..timed.spot
                            };
                            find_held_spot(*week, from, landing, timed.spot)
                                .or_else(|| (held.as_ref() != Some(key)).then_some(gone))
                        })
                        .unwrap_or(timed.spot),
                    scene: *week,
                    manner: find_manner(&key.0, &timed.event.shown.calendar_id),
                    item: timed.clone(),
                }
            }));
            bars.extend(view.bars.iter().map(|(key, bar)| Cue {
                key: key.clone(),
                spot: bar.spot,
                scene: *week,
                manner: find_manner(&key.0, &bar.event.shown.calendar_id),
                item: bar.clone(),
            }));
        }
        let leave_as = |calendar_id: &str| {
            if store.is_hidden(calendar_id) {
                Manner::Fold
            } else {
                Manner::Drop
            }
        };
        self.boxes.cue(boxes, &weeks, is_still, |timed| {
            leave_as(&timed.event.shown.calendar_id)
        });
        self.bars.cue(bars, &weeks, is_still, |bar| {
            leave_as(&bar.event.shown.calendar_id)
        });
        self.just_named = None;
        let lanes = self.views.get(&self.week).map_or(0, |view| view.lanes);
        let height = match lanes {
            0 => 0.,
            lanes => lanes as f64 * f64::from(ALL_DAY_ROW_HEIGHT) + 6.,
        };
        if self.bars_height.target() != height {
            // The first time, it's just that tall.
            if self.bars_height.target() == 0. && !self.scrolled_to_morning {
                self.bars_height.put(height);
            }
            self.bars_height.aim(height);
        }
    }

    /// Moves everything on by `seconds`. Whether anything's still moving.
    fn step_motion(&mut self, seconds: f64, cx: &App) -> bool {
        let store = self.store.read(cx);
        let is_picked = |id: &str| store.is_picked(id);
        let asking = store.find_move_to_confirm();
        let grabbed = match &self.grab {
            Grab::Moving { key, .. } | Grab::Stretching { key, .. } | Grab::Tugging { key, .. } => {
                Some(key)
            }
            _ => None,
        };
        let hovered = self.hovered.as_ref().filter(|_| !self.grab.is_dragging());
        self.boxes.lift(|key, timed| {
            let is_asked = asking.is_some_and(|(_, m)| m.copy_ids.contains(&timed.event.shown.id));
            if grabbed == Some(key) || is_asked || is_picked(&timed.event.shown.id) {
                1.
            } else if hovered == Some(key) {
                0.5
            } else {
                0.
            }
        });
        self.bars.lift(|key, bar| {
            if is_picked(&bar.event.shown.id) {
                1.
            } else if hovered == Some(key) {
                0.5
            } else {
                0.
            }
        });
        let held = self.grab.held();
        let mut moving = store.is_sweeping() && !cx.reduce_motion();
        moving |= self.boxes.step(seconds, |key| held == Some(key));
        moving |= self.bars.step(seconds, |_| false);
        moving |= self.bars_height.step(Feel::SMOOTH, seconds, 0.3);
        moving |= self.now_nod.step(Feel::BOUNCY, seconds, 0.01);
        if let Some(scrolling) = &mut self.scrolling {
            let is_going = scrolling.step(Feel::SLIDE, seconds, 0.4);
            self.hours_scroll
                .set_offset(point(px(0.), px(-scrolling.at() as f32)));
            if !is_going {
                self.scrolling = None;
            }
            moving |= is_going;
        }
        moving
    }

    fn open_at_morning(&mut self) {
        if !self.scrolled_to_morning && self.bounds.size.height > px(0.) {
            self.scrolled_to_morning = true;
            let down = MORNING_HOUR * self.hour_height - 8.;
            self.hours_scroll.set_offset(point(px(0.), px(-down)));
        }
    }
}

/// Where a box held over its `landing` is drawn: the whole of its day's
/// width, over what's there. `from` is where the event was, `laid_out` where
/// this box of it was drawn. `None` when that's not in `week`.
fn find_held_spot(
    week: i64,
    from: (i64, i64),
    landing: (i64, i64),
    laid_out: Spot,
) -> Option<Spot> {
    let find_place = |at: i64| {
        let at = Local.timestamp_opt(at, 0).single()?;
        let day = i64::from(at.num_days_from_ce() - 1) - week * 7;
        Some((day, f64::from(at.hour() * 60 + at.minute())))
    };
    let ((from_day, _), (day, top)) = (find_place(from.0)?, find_place(landing.0)?);
    let laid_out_day = laid_out.left.floor() as i64;
    if laid_out_day != from_day {
        // The rest of one that began the day before: it goes along by as
        // many days, from midnight still, to where the event now ends.
        let day = laid_out_day + day - from_day;
        let (end_day, end) = find_place(landing.1)?;
        // Nothing of it, when it now ends before this day does begin.
        let height = match end_day.cmp(&day) {
            Ordering::Greater => 24. * 60.,
            Ordering::Equal => end,
            Ordering::Less => 0.,
        };
        return (0..7).contains(&day).then_some(Spot {
            left: day as f64 + laid_out.left.fract(),
            height,
            ..laid_out
        });
    }
    let minutes = ((landing.1 - landing.0) / 60).max(SLOT_MINUTES) as f64;
    // Stretched, it keeps the place it has beside its neighbours.
    let (left, width) = if laid_out_day == day && laid_out.top == top {
        (laid_out.left, laid_out.width)
    } else {
        (day as f64, 1.)
    };
    (0..7).contains(&day).then_some(Spot {
        left,
        top,
        width,
        height: minutes.min(24. * 60. - top),
    })
}

fn format_title(week: i64) -> String {
    let first = find_monday(week);
    let last = first.checked_add_days(Days::new(6)).unwrap_or(first);
    if first.month() == last.month() {
        first.format("%B %Y").to_string()
    } else if first.year() == last.year() {
        format!("{} – {}", first.format("%b"), last.format("%b %Y"))
    } else {
        format!("{} – {}", first.format("%b %Y"), last.format("%b %Y"))
    }
}

impl PanelActions for WeekPanel {
    fn step(&mut self, step: i32, cx: &mut Context<Self>) {
        match step {
            0 => self.go_to_now(cx),
            step => self.slide_to(self.week + i64::from(step.signum()), cx),
        }
    }
}

impl Focusable for WeekPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WeekPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Closed and opened again: it shows its dates again.
        if !self.store.read(cx).is_viewing(cx.entity_id()) {
            self.want_weeks(cx);
        }
        self.open_at_morning();
        let is_still = cx.reduce_motion();
        // With Reduce Motion everything has long since arrived.
        let seconds = if is_still {
            60.
        } else {
            self.clock.tick(Instant::now())
        };
        let mut moving = self.follow_hand(seconds.min(0.1), cx);
        if !matches!(self.swipe, Swipe::Across { .. }) {
            moving |= self.camera.step(Feel::SLIDE, seconds, 0.0005);
        }
        moving |= self.title.step(seconds);
        self.arrange(is_still, cx);
        moving |= self.step_motion(seconds, cx);
        if moving {
            window.request_animation_frame();
        }

        let this = cx.entity().downgrade();
        let is_reading = self
            .views
            .get(&self.week)
            .is_some_and(|view| view.is_reading);
        let header = DateHeader {
            title: &self.title,
            is_reading,
            period: "week",
        }
        .render(move |step, _, cx| {
            let _ = this.update(cx, |panel, cx| panel.step(step, cx));
        });
        let body = self.render_body(window, cx);
        let this = cx.entity().downgrade();
        crate::panels::panel_root(&self.focus, "week-panel")
            .on_action(cx.listener(Self::back_out))
            .child(measure(move |bounds, cx| {
                let _ = this.update(cx, |panel, cx| {
                    if panel.bounds != bounds {
                        panel.bounds = bounds;
                        cx.notify();
                    }
                });
            }))
            .child(header)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{find_held_spot, find_slots, find_week_number, format_title};
    use crate::motion::Spot;
    use chrono::NaiveDate;

    fn find_week(y: i32, m: u32, d: u32) -> i64 {
        find_week_number(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    #[test]
    fn titles_name_the_months_a_week_covers() {
        assert_eq!(format_title(find_week(2026, 12, 23)), "December 2026");
        assert_eq!(format_title(find_week(2026, 12, 30)), "Dec 2026 – Jan 2027");
        assert_eq!(format_title(find_week(2026, 10, 1)), "Sep – Oct 2026");
    }

    #[test]
    fn a_held_event_takes_its_days_width_and_a_stretched_one_keeps_its_own() {
        let week = find_week(2026, 12, 23);
        let laid_out = Spot {
            left: 2.5,
            top: 600.,
            width: 0.5,
            height: 60.,
        };
        let was = find_slots(week, 2, 600, 660).unwrap();
        let moved = find_slots(week, 3, 660, 720).unwrap();
        let spot = find_held_spot(week, was, moved, laid_out).unwrap();
        assert_eq!((spot.left, spot.width, spot.top), (3., 1., 660.));
        let stretched = find_slots(week, 2, 600, 690).unwrap();
        let spot = find_held_spot(week, was, stretched, laid_out).unwrap();
        assert_eq!((spot.left, spot.width, spot.height), (2.5, 0.5, 90.));
        // Out of this week altogether: not here.
        let next_week = find_slots(week + 1, 0, 600, 660).unwrap();
        assert_eq!(find_held_spot(week, was, next_week, laid_out), None);
    }

    #[test]
    fn the_rest_of_an_event_from_the_night_before_goes_along_with_it() {
        let week = find_week(2026, 12, 23);
        // From Sunday 11 pm to Monday 1 am.
        let sunday = find_slots(week - 1, 6, 1380, 1440).unwrap();
        let was = (sunday.0, sunday.1 + 3600);
        let rest = Spot {
            left: 0.,
            top: 0.,
            width: 1.,
            height: 60.,
        };
        let later = (was.0 + 86_400 + 1800, was.1 + 86_400 + 1800);
        let spot = find_held_spot(week, was, later, rest).unwrap();
        assert_eq!((spot.left, spot.top, spot.height), (1., 0., 90.));
        let earlier = (was.0 - 7200, was.1 - 7200);
        let spot = find_held_spot(week, was, earlier, rest).unwrap();
        assert_eq!((spot.left, spot.height), (0., 0.));
        // On to the week after.
        let later = (was.0 + 7 * 24 * 3600, was.1 + 7 * 24 * 3600);
        assert_eq!(find_held_spot(week, was, later, rest), None);
    }
}
