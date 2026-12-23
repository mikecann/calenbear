//! One week worked out: where each timed event's box and each all-day bar
//! goes. Kept between frames, so nothing's merged or laid out again while
//! things move, only when the calendars change or another week comes in.

use std::rc::Rc;

use calenbear_core::{
    layout_day, list_week_days, place_in_lanes, DaySpan, MergedEvent, Participation, RowSpan,
};
use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone};

use crate::motion::Spot;
use crate::store::CalendarStore;

/// The shortest an event is drawn, so it's still readable and clickable.
const MIN_EVENT_MINUTES: u32 = 20;

/// Tells a box apart from frame to frame: its event, and which day (or for
/// a bar, week) of it this is, from 0, as one past midnight has two.
pub type BoxKey = (String, i64);

/// A timed event on one day.
pub struct TimedBox {
    pub event: MergedEvent,
    pub color: u32,
    /// The other calendars with a copy, as dots.
    pub other_colors: Vec<u32>,
    /// From 0, Monday.
    pub day: usize,
    /// Whether it has the day to itself, nothing beside or over it.
    pub is_full_width: bool,
    pub is_first_day: bool,
    pub is_last_day: bool,
    pub is_unanswered: bool,
    /// In days across the week and minutes down the day.
    pub spot: Spot,
}

/// An all-day event across its days of one week.
pub struct Bar {
    pub event: MergedEvent,
    pub color: u32,
    pub is_unanswered: bool,
    /// It began before this week, or goes on after it.
    pub comes_in: bool,
    pub goes_on: bool,
    /// In days across the week and lanes down.
    pub spot: Spot,
}

pub struct WeekView {
    pub days: Vec<DaySpan>,
    pub timed: Vec<(BoxKey, Rc<TimedBox>)>,
    pub bars: Vec<(BoxKey, Rc<Bar>)>,
    /// How many lines of bars there are.
    pub lanes: usize,
    pub is_reading: bool,
    pub failure: Option<String>,
}

/// A week by number: whole weeks since the calendar began, so weeks can be
/// counted, compared and slid between.
pub fn find_week_number(date: NaiveDate) -> i64 {
    i64::from(date.num_days_from_ce() - 1).div_euclid(7)
}

/// The Monday the week `number` starts on.
pub fn find_monday(number: i64) -> NaiveDate {
    i32::try_from(number * 7 + 1)
        .ok()
        .and_then(NaiveDate::from_num_days_from_ce_opt)
        .unwrap_or_default()
}

impl WeekView {
    pub fn build(store: &CalendarStore, week: i64) -> Self {
        let days = list_week_days(find_monday(week), &Local);
        let (starts_at, ends_at) = match (days.first(), days.last()) {
            (Some(first), Some(last)) => (first.starts_at, last.ends_at),
            _ => (0, 0),
        };
        let visible = store.list_visible_between(starts_at, ends_at);
        let timed = list_timed(store, &visible, &days);
        let (bars, lanes) = list_bars(store, &visible, &days);
        Self {
            timed,
            bars,
            lanes,
            is_reading: store.is_reading_between(starts_at, ends_at),
            failure: store
                .find_failure_between(starts_at, ends_at)
                .map(str::to_string),
            days,
        }
    }

    /// The timed events of the day numbered `day`, from the next to start.
    pub fn find_next_after(&self, day: usize, now: i64) -> Option<&TimedBox> {
        self.timed
            .iter()
            .map(|(_, timed)| timed.as_ref())
            .filter(|timed| timed.day == day && timed.event.shown.starts_at > now)
            .min_by_key(|timed| timed.event.shown.starts_at)
    }

    /// Whether something timed is on at `now`.
    pub fn is_busy_at(&self, now: i64) -> bool {
        self.timed
            .iter()
            .any(|(_, timed)| timed.event.shown.starts_at <= now && now < timed.event.shown.ends_at)
    }
}

fn is_unanswered(event: &MergedEvent) -> bool {
    matches!(
        event.participation,
        Participation::Pending | Participation::Tentative
    )
}

/// Which day of an event that began at `starts_at` `date` is, counted in
/// dates: a day the clocks change on isn't 24 hours.
fn find_part<Tz: TimeZone>(starts_at: i64, date: NaiveDate, zone: &Tz) -> i64 {
    let began = DateTime::from_timestamp(starts_at, 0).unwrap_or_default();
    (date - began.with_timezone(zone).date_naive()).num_days()
}

fn list_timed(
    store: &CalendarStore,
    visible: &[MergedEvent],
    days: &[DaySpan],
) -> Vec<(BoxKey, Rc<TimedBox>)> {
    let timed: Vec<&MergedEvent> = visible.iter().filter(|e| !e.shown.all_day).collect();
    let spans: Vec<(i64, i64)> = timed
        .iter()
        .map(|e| (e.shown.starts_at, e.shown.ends_at))
        .collect();
    let mut boxes = Vec::new();
    for (index, day) in days.iter().enumerate() {
        for placed in layout_day(&spans, day, &Local, MIN_EVENT_MINUTES) {
            let event = timed[placed.index];
            let is_first_day = event.shown.starts_at >= day.starts_at;
            let part = if is_first_day {
                0
            } else {
                find_part(event.shown.starts_at, day.date, &Local)
            };
            boxes.push((
                (store.find_box_id(event), part),
                Rc::new(TimedBox {
                    color: store.find_color(&event.shown.calendar_id),
                    other_colors: event
                        .calendar_ids
                        .iter()
                        .skip(1)
                        .map(|id| store.find_color(id))
                        .collect(),
                    day: index,
                    is_full_width: placed.width > 0.99,
                    is_first_day,
                    is_last_day: event.shown.ends_at <= day.ends_at,
                    is_unanswered: is_unanswered(event),
                    spot: Spot {
                        left: index as f64 + f64::from(placed.left),
                        top: f64::from(placed.start_minute),
                        width: f64::from(placed.width),
                        height: f64::from(placed.end_minute - placed.start_minute),
                    },
                    event: event.clone(),
                }),
            ));
        }
    }
    boxes
}

fn list_bars(
    store: &CalendarStore,
    visible: &[MergedEvent],
    days: &[DaySpan],
) -> (Vec<(BoxKey, Rc<Bar>)>, usize) {
    let mut placed: Vec<(RowSpan, &MergedEvent)> = visible
        .iter()
        .filter(|event| event.shown.all_day)
        .filter_map(|event| {
            let is_on = |day: &DaySpan| {
                event.shown.starts_at < day.ends_at && event.shown.ends_at > day.starts_at
            };
            Some((
                RowSpan {
                    first_day: days.iter().position(is_on)?,
                    last_day: days.iter().rposition(is_on)?,
                },
                event,
            ))
        })
        .collect();
    // Longest first, so they line up across the days they cover.
    placed.sort_by_key(|(span, event)| {
        (
            span.first_day,
            std::cmp::Reverse(span.last_day),
            event.shown.starts_at,
        )
    });
    let spans: Vec<RowSpan> = placed.iter().map(|(span, _)| *span).collect();
    let lanes = place_in_lanes(&spans);
    let count = lanes.iter().max().map_or(0, |lane| lane + 1);
    let (starts_at, ends_at) = match (days.first(), days.last()) {
        (Some(first), Some(last)) => (first.starts_at, last.ends_at),
        _ => (0, 0),
    };
    let bars = placed
        .into_iter()
        .zip(lanes)
        .map(|((span, event), lane)| {
            let shown = &event.shown;
            let comes_in = shown.starts_at < starts_at;
            let part = if comes_in {
                days.first()
                    .map_or(0, |day| find_part(shown.starts_at, day.date, &Local))
                    / 7
                    + 1
            } else {
                0
            };
            (
                (store.find_box_id(event), part),
                Rc::new(Bar {
                    color: store.find_color(&shown.calendar_id),
                    is_unanswered: is_unanswered(event),
                    comes_in,
                    goes_on: shown.ends_at > ends_at,
                    spot: Spot {
                        left: span.first_day as f64,
                        top: lane as f64,
                        width: (span.last_day + 1 - span.first_day) as f64,
                        height: 1.,
                    },
                    event: event.clone(),
                }),
            )
        })
        .collect();
    (bars, count)
}

#[cfg(test)]
mod tests {
    use super::{find_monday, find_part, find_week_number};
    use chrono::{NaiveDate, TimeZone};
    use chrono_tz::America::New_York;

    #[test]
    fn each_day_of_a_long_event_is_its_own_box_when_the_clocks_change() {
        // 8 March 2026 has 23 hours there.
        let began = New_York.with_ymd_and_hms(2026, 3, 7, 0, 0, 0).unwrap();
        let part = |day| {
            let date = NaiveDate::from_ymd_opt(2026, 3, day).unwrap();
            find_part(began.timestamp(), date, &New_York)
        };
        assert_eq!([part(8), part(9), part(10)], [1, 2, 3]);
    }

    #[test]
    fn weeks_are_numbered_from_monday_to_monday() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let week = find_week_number(date(2026, 12, 23));
        assert_eq!(find_monday(week), date(2026, 12, 21));
        assert_eq!(find_week_number(date(2026, 12, 21)), week);
        assert_eq!(find_week_number(date(2026, 12, 27)), week);
        assert_eq!(find_week_number(date(2026, 12, 28)), week + 1);
        // Across the new year too.
        assert_eq!(find_monday(week + 2), date(2027, 1, 4));
    }
}
