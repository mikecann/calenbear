//! Moving events about by hand: where a drag lands (on the quarter hour, by
//! the clock on the wall), and one swipe turning one week.

use chrono::{Days, NaiveDate, NaiveTime, TimeZone, Timelike};

/// Times land on multiples of this.
pub const SLOT_MINUTES: i64 = 15;
const DAY_MINUTES: i64 = 24 * 60;

/// `minute` to the nearest slot.
pub fn snap_minute(minute: f64) -> i64 {
    (minute / SLOT_MINUTES as f64).round() as i64 * SLOT_MINUTES
}

/// `minute` minutes past midnight on `date` by the clock, as unix seconds.
/// A time the clocks skip is the first one after it; midnight at the end of
/// the day is the next day's.
pub fn find_time<Tz: TimeZone>(date: NaiveDate, minute: i64, zone: &Tz) -> Option<i64> {
    find_time_near(date, minute, zone, i64::MIN)
}

/// `find_time`, and of a time the clocks go through twice, the one nearer
/// `near`.
fn find_time_near<Tz: TimeZone>(date: NaiveDate, minute: i64, zone: &Tz, near: i64) -> Option<i64> {
    let date = date.checked_add_days(Days::new(u64::try_from(minute / DAY_MINUTES).ok()?))?;
    let minute = u32::try_from(minute % DAY_MINUTES).ok()?;
    let time = NaiveTime::from_hms_opt(minute / 60, minute % 60, 0)?;
    (0..=4)
        .filter_map(|skipped| {
            let later = date.and_time(time) + chrono::Duration::minutes(skipped * 30);
            let times = zone.from_local_datetime(&later);
            let (first, last) = (
                times.clone().earliest()?.timestamp(),
                times.latest()?.timestamp(),
            );
            Some(if first.abs_diff(near) <= last.abs_diff(near) {
                first
            } else {
                last
            })
        })
        .next()
}

/// The start and end of an event picked up and put down `days` later and
/// `minutes` further down the day (either can be negative): its start on a
/// slot within the day it lands on, and as long as it was. `None` when that
/// is where it already is.
pub fn move_span<Tz: TimeZone>(
    span: (i64, i64),
    days: i64,
    minutes: f64,
    zone: &Tz,
) -> Option<(i64, i64)> {
    let start = zone.timestamp_opt(span.0, 0).earliest()?.naive_local();
    let was = i64::from(start.hour() * 60 + start.minute());
    // Hardly moved up or down: an event at 10:10 stays there, rather than
    // jumping to 10:15 for a sideways drag.
    let now = if minutes.abs() < SLOT_MINUTES as f64 / 2. {
        was
    } else {
        snap_minute(was as f64 + minutes).clamp(0, DAY_MINUTES - SLOT_MINUTES)
    };
    if days == 0 && now == was {
        return None;
    }
    let date = start
        .date()
        .checked_add_signed(chrono::Duration::days(days))?;
    let near = span.0 + days * DAY_MINUTES * 60 + (now - was) * 60;
    let starts_at = find_time_near(date, now, zone, near)?;
    Some((starts_at, starts_at + (span.1 - span.0)))
}

/// The start and end of an event whose bottom edge was pulled `minutes`
/// down: ending on a slot, at least one slot long, and by the
/// midnight after it ends now. `None`
/// when that's as long as it already is.
pub fn stretch_span<Tz: TimeZone>(span: (i64, i64), minutes: f64, zone: &Tz) -> Option<(i64, i64)> {
    if minutes.abs() < SLOT_MINUTES as f64 / 2. {
        return None;
    }
    // By the clock on the day it ends, which needn't be the day it starts.
    // Ending at midnight is the end of the day before.
    let last = zone.timestamp_opt(span.1 - 1, 0).earliest()?.naive_local();
    let end = zone.timestamp_opt(span.1, 0).earliest()?.naive_local();
    let was = if end.date() == last.date() {
        i64::from(end.hour() * 60 + end.minute())
    } else {
        DAY_MINUTES
    };
    let now = snap_minute(was as f64 + minutes).clamp(SLOT_MINUTES, DAY_MINUTES);
    let ends_at = find_time_near(last.date(), now, zone, span.1 + (now - was) * 60)?;
    // In real time, as the clock can go through its start twice.
    let least = (span.0 + SLOT_MINUTES * 60).min(find_time(last.date(), DAY_MINUTES, zone)?);
    let ends_at = ends_at.max(least);
    // Never the other way from the pull: an event shorter than a slot has
    // no less to go to.
    let is_this_way = (ends_at > span.1) == (minutes > 0.);
    (ends_at > span.0 && ends_at != span.1 && is_this_way).then_some((span.0, ends_at))
}

/// The slots dragged over on empty time, from `from` to `to` minutes into a
/// day in either order: at least one.
pub fn cover_slots(from: f64, to: f64) -> (i64, i64) {
    let (first, last) = if from <= to { (from, to) } else { (to, from) };
    let slot = SLOT_MINUTES as f64;
    let first = (first / slot).floor() as i64 * SLOT_MINUTES;
    let last = (last / slot).ceil() as i64 * SLOT_MINUTES;
    let first = first.clamp(0, DAY_MINUTES - SLOT_MINUTES);
    (first, last.clamp(first + SLOT_MINUTES, DAY_MINUTES))
}

/// Two fingers across a trackpad: which way a scroll is going, and, when
/// it's sideways, how far the week has been pulled. One swipe is at most one
/// week, however hard: what the trackpad sends after the fingers lift is
/// ignored.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Swipe {
    #[default]
    Idle,
    /// Fingers down, not yet clearly going either way.
    Undecided { across: f32, down: f32 },
    /// Scrolling the hours: left alone until the next touch.
    Down,
    /// Pulling the week, this many pixels so far (positive to the next
    /// week), and how fast: a running average over `weight` of
    /// `SPEED_OVER`, less at the start.
    Across {
        pulled: f32,
        speed: f32,
        weight: f32,
    },
    /// Let go: what's left of the flick is ignored until the next touch.
    Spent,
}

/// What a scroll event does to the week.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swiped {
    /// It's not for the week: the hours scroll as usual.
    Nothing,
    /// The week is pulled this many pixels towards the next.
    Pulled { by: f32, speed: f32 },
    /// Let go: turn to the next week (1), the last (-1), or go back (0).
    LetGo { turn: i32 },
    /// The rest of a flick that's already turned the week: swallowed.
    Swallowed,
}

/// Where in a gesture a scroll event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipePhase {
    Began,
    Moved,
    Ended,
}

/// A running average speed and the weight behind it, `by` more pixels and
/// `seconds` on. Each event counts for the time it took: two that come
/// together, one held up behind the other, aren't twice as fast.
fn average_speed((speed, weight): (f32, f32), by: f32, seconds: f32) -> (f32, f32) {
    let seconds = seconds.max(0.0001);
    let kept = (-seconds / Swipe::SPEED_OVER).exp();
    let now = weight * kept + 1. - kept;
    let total = speed * weight * kept + by / seconds * (1. - kept);
    (total / now, now)
}

impl Swipe {
    /// Pixels before it's clear which way a scroll is going.
    const DECIDE_AFTER: f32 = 6.;
    /// A gap this long (in seconds) and the flick is over.
    const SPENT_FOR: f32 = 0.3;
    /// How much more across than down counts as sideways.
    const MOSTLY: f32 = 1.4;
    /// Pulled this much of the week's width, it turns when let go.
    const FAR_ENOUGH: f32 = 0.3;
    /// Pixels a second at which a short flick turns it too.
    const FAST_ENOUGH: f32 = 450.;
    /// And pixels it has to have gone.
    const FLICK_AT_LEAST: f32 = 30.;
    /// The last this many seconds, roughly, are what a flick's speed is.
    /// Events can come late and in bunches when a frame's slow to draw, so
    /// not just the last few.
    const SPEED_OVER: f32 = 0.1;
    /// Held still this long (in seconds) before it's let go, it's no flick.
    const HELD_STILL: f32 = 0.15;

    /// Takes one scroll event: how far the content moves across and down
    /// (GPUI's delta: negative across is towards the next week), `seconds`
    /// since the last, over a week `width` pixels wide.
    pub fn take(
        &mut self,
        phase: SwipePhase,
        across: f32,
        down: f32,
        seconds: f32,
        width: f32,
    ) -> Swiped {
        if phase == SwipePhase::Began {
            let was_pulling = matches!(self, Swipe::Across { .. });
            *self = Swipe::Undecided {
                across: 0.,
                down: 0.,
            };
            // A finger lifted without the trackpad saying so.
            if was_pulling {
                return Swiped::LetGo { turn: 0 };
            }
        }
        match *self {
            Swipe::Idle => Swiped::Nothing,
            Swipe::Spent if seconds > Self::SPENT_FOR => {
                *self = Swipe::Idle;
                Swiped::Nothing
            }
            Swipe::Spent => Swiped::Swallowed,
            Swipe::Down => {
                if phase == SwipePhase::Ended {
                    *self = Swipe::Idle;
                }
                Swiped::Nothing
            }
            Swipe::Undecided {
                across: was_across,
                down: was_down,
            } => {
                let (across, down) = (was_across + across, was_down + down);
                if phase == SwipePhase::Ended {
                    *self = Swipe::Idle;
                    return Swiped::Nothing;
                }
                if across.abs() + down.abs() < Self::DECIDE_AFTER {
                    *self = Swipe::Undecided { across, down };
                    return Swiped::Nothing;
                }
                if across.abs() > down.abs() * Self::MOSTLY {
                    // The fingers may have rested before they moved.
                    let (speed, weight) = average_speed((0., 0.), -across, seconds.min(0.03));
                    *self = Swipe::Across {
                        pulled: -across,
                        speed,
                        weight,
                    };
                    return Swiped::Pulled { by: -across, speed };
                }
                *self = Swipe::Down;
                Swiped::Nothing
            }
            Swipe::Across {
                pulled,
                speed,
                weight,
            } => {
                if phase == SwipePhase::Ended {
                    *self = Swipe::Spent;
                    let far = pulled / width.max(1.);
                    let flicked = seconds < Self::HELD_STILL
                        && pulled.abs() > Self::FLICK_AT_LEAST
                        && speed.abs() > Self::FAST_ENOUGH
                        && speed.signum() == pulled.signum();
                    let turn = if far.abs() > Self::FAR_ENOUGH || flicked {
                        pulled.signum() as i32
                    } else {
                        0
                    };
                    return Swiped::LetGo { turn };
                }
                let pulled = (pulled - across).clamp(-width, width);
                let (speed, weight) = average_speed((speed, weight), -across, seconds);
                *self = Swipe::Across {
                    pulled,
                    speed,
                    weight,
                };
                Swiped::Pulled { by: pulled, speed }
            }
        }
    }
}

/// How warm a Join button is: 0 until ten minutes before it starts, filling
/// to 1 as it does, and full while it's on.
pub fn find_warmth(starts_at: i64, ends_at: i64, now: i64) -> f32 {
    if now >= ends_at {
        return 0.;
    }
    (1. - (starts_at - now) as f32 / WARM_FOR as f32).clamp(0., 1.)
}

/// How long before something starts it counts as about to, in seconds.
pub const WARM_FOR: i64 = 10 * 60;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use chrono_tz::America::New_York;

    fn perth() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).unwrap()
    }

    fn at(day: u32, hour: u32, minute: u32) -> i64 {
        perth()
            .with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
            .timestamp()
    }

    #[test]
    fn a_moved_event_lands_on_the_quarter_hour_and_keeps_its_length() {
        let squash = (at(21, 16, 0), at(21, 17, 0));
        assert_eq!(
            move_span(squash, 1, -52., &perth()),
            Some((at(22, 15, 15), at(22, 16, 15)))
        );
        assert_eq!(move_span(squash, 0, 5., &perth()), None);
        // Off the quarter hour to begin with: sideways keeps its time.
        let odd = (at(21, 10, 10), at(21, 10, 40));
        assert_eq!(
            move_span(odd, 2, 3., &perth()),
            Some((at(23, 10, 10), at(23, 10, 40)))
        );
        assert_eq!(
            move_span(odd, 0, 20., &perth()),
            Some((at(21, 10, 30), at(21, 11, 0)))
        );
    }

    #[test]
    fn a_moved_event_starts_within_the_day() {
        let squash = (at(21, 16, 0), at(21, 17, 0));
        assert_eq!(
            move_span(squash, 0, 2000., &perth()).map(|span| span.0),
            Some(at(21, 23, 45))
        );
        assert_eq!(
            move_span(squash, 0, -2000., &perth()).map(|span| span.0),
            Some(at(21, 0, 0))
        );
    }

    #[test]
    fn a_move_across_a_clock_change_keeps_the_time_on_the_wall() {
        let time = |day, hour, minute| {
            New_York
                .with_ymd_and_hms(2026, 3, day, hour, minute, 0)
                .unwrap()
                .timestamp()
        };
        // Clocks go forward at 2 am on 8 March.
        let lunch = (time(7, 12, 0), time(7, 13, 0));
        assert_eq!(
            move_span(lunch, 1, 0., &New_York),
            Some((time(8, 12, 0), time(8, 13, 0)))
        );
        // Dropped in the hour that doesn't happen: the next time that does.
        let early = (time(7, 3, 30), time(7, 4, 0));
        assert_eq!(
            move_span(early, 1, -60., &New_York).map(|span| span.0),
            Some(time(8, 3, 0))
        );
    }

    #[test]
    fn a_stretched_event_keeps_its_start_and_a_slot() {
        let squash = (at(21, 16, 0), at(21, 17, 0));
        assert_eq!(
            stretch_span(squash, 31., &perth()),
            Some((at(21, 16, 0), at(21, 17, 30)))
        );
        assert_eq!(
            stretch_span(squash, -300., &perth()),
            Some((at(21, 16, 0), at(21, 16, 15)))
        );
        assert_eq!(
            stretch_span(squash, 3000., &perth()),
            Some((at(21, 16, 0), at(22, 0, 0)))
        );
        assert_eq!(stretch_span(squash, 4., &perth()), None);
    }

    #[test]
    fn an_overnight_event_stretches_from_where_it_ends() {
        let late = (at(21, 23, 0), at(22, 1, 0));
        assert_eq!(
            stretch_span(late, 30., &perth()),
            Some((at(21, 23, 0), at(22, 1, 30)))
        );
        assert_eq!(
            stretch_span(late, -500., &perth()),
            Some((at(21, 23, 0), at(22, 0, 15)))
        );
        // To midnight is all of its own day: up, not on into the next.
        let evening = (at(21, 22, 0), at(22, 0, 0));
        assert_eq!(
            stretch_span(evening, -30., &perth()),
            Some((at(21, 22, 0), at(21, 23, 30)))
        );
        assert_eq!(stretch_span(evening, 30., &perth()), None);
    }

    #[test]
    fn a_stretch_never_goes_the_other_way() {
        let short = (at(21, 23, 50), at(21, 23, 55));
        assert_eq!(stretch_span(short, -20., &perth()), None);
        // Clocks go forward at 2 am on 8 March, and back at 2 am on
        // 1 November: it's the time on the wall that's pulled.
        let time = |month, day, hour, minute| {
            New_York
                .with_ymd_and_hms(2026, month, day, hour, minute, 0)
                .latest()
                .unwrap()
                .timestamp()
        };
        let spring = (time(3, 8, 1, 0), time(3, 8, 4, 0));
        assert_eq!(
            stretch_span(spring, 15., &New_York),
            Some((spring.0, time(3, 8, 4, 15)))
        );
        let autumn = (time(11, 1, 0, 30), time(11, 1, 3, 0));
        assert_eq!(
            stretch_span(autumn, -15., &New_York),
            Some((autumn.0, time(11, 1, 2, 45)))
        );
        // Ending in the hour that happens twice, the second time round.
        let twice = (time(11, 1, 0, 30), time(11, 1, 1, 45));
        assert_eq!(
            stretch_span(twice, -15., &New_York),
            Some((twice.0, twice.1 - 900))
        );
        // Starting late in it the first time round, ending early the second.
        let over = (time(11, 1, 1, 45), time(11, 1, 1, 15) + 3600);
        assert_eq!(over.1 - over.0, 1800);
        assert_eq!(
            stretch_span(over, 15., &New_York),
            Some((over.0, over.1 + 900))
        );
        assert_eq!(
            stretch_span(over, -60., &New_York),
            Some((over.0, over.0 + 900))
        );
    }

    #[test]
    fn dragging_empty_time_covers_whole_slots_either_way_up() {
        assert_eq!(cover_slots(610., 655.), (600, 660));
        assert_eq!(cover_slots(655., 610.), (600, 660));
        assert_eq!(cover_slots(601., 602.), (600, 615));
        assert_eq!(cover_slots(1438., 1500.), (1425, 1440));
    }

    const FRAME: f32 = 0.008;

    fn swipe(steps: &[(f32, f32)]) -> (Vec<Swiped>, Swipe) {
        let mut swipe = Swipe::default();
        let mut seen = vec![swipe.take(SwipePhase::Began, 0., 0., FRAME, 700.)];
        for (across, down) in steps {
            seen.push(swipe.take(SwipePhase::Moved, *across, *down, FRAME, 700.));
        }
        seen.push(swipe.take(SwipePhase::Ended, 0., 0., FRAME, 700.));
        (seen, swipe)
    }

    #[test]
    fn a_flick_turns_one_week_and_its_momentum_none() {
        let (seen, mut after) = swipe(&[(-10., 1.); 12]);
        assert_eq!(seen.last(), Some(&Swiped::LetGo { turn: 1 }));
        for _ in 0..60 {
            let more = after.take(SwipePhase::Moved, -40., 0., FRAME, 700.);
            assert_eq!(more, Swiped::Swallowed);
        }
        let later = after.take(SwipePhase::Moved, -40., 0., 1., 700.);
        assert_eq!(later, Swiped::Nothing);
        let (back, _) = swipe(&[(10., 1.); 12]);
        assert_eq!(back.last(), Some(&Swiped::LetGo { turn: -1 }));
    }

    #[test]
    fn a_small_slow_swipe_springs_back() {
        let (seen, _) = swipe(&[(-1.5, 0.); 20]);
        assert_eq!(seen.last(), Some(&Swiped::LetGo { turn: 0 }));
    }

    #[test]
    fn a_small_nudge_springs_back_even_when_its_events_bunch_up() {
        let mut swipe = Swipe::default();
        swipe.take(SwipePhase::Began, 0., 0., 1., 700.);
        for seconds in [0.016, 0.03, 0.001, 0.031, 0.001, 0.016] {
            swipe.take(SwipePhase::Moved, -6., 0., seconds, 700.);
        }
        let end = swipe.take(SwipePhase::Ended, 0., 0., 0.001, 700.);
        assert_eq!(end, Swiped::LetGo { turn: 0 });
    }

    #[test]
    fn a_flick_turns_the_week_even_when_frames_are_slow() {
        // As they came while each frame took 50 ms to draw.
        let mut swipe = Swipe::default();
        swipe.take(SwipePhase::Began, 0., 0., 1., 700.);
        for (across, seconds) in [(-14., 0.02), (-64., 0.083), (-12., 0.05)] {
            swipe.take(SwipePhase::Moved, across, 0., seconds, 700.);
        }
        let end = swipe.take(SwipePhase::Ended, 0., 0., 0.0002, 700.);
        assert_eq!(end, Swiped::LetGo { turn: 1 });
    }

    #[test]
    fn a_quick_pull_held_still_isnt_a_flick() {
        let mut swipe = Swipe::default();
        swipe.take(SwipePhase::Began, 0., 0., 1., 700.);
        for _ in 0..6 {
            swipe.take(SwipePhase::Moved, -20., 0., 0.016, 700.);
        }
        let end = swipe.take(SwipePhase::Ended, 0., 0., 0.4, 700.);
        assert_eq!(end, Swiped::LetGo { turn: 0 });
    }

    #[test]
    fn scrolling_down_never_pulls_the_week() {
        let (seen, _) = swipe(&[(2., 9.), (-30., 5.), (-30., 5.)]);
        assert!(seen.iter().all(|s| *s == Swiped::Nothing));
    }

    #[test]
    fn a_mouse_wheel_never_pulls_the_week() {
        // A wheel has no began or ended.
        let mut swipe = Swipe::default();
        let turned = swipe.take(SwipePhase::Moved, -30., 0., FRAME, 700.);
        assert_eq!(turned, Swiped::Nothing);
    }

    #[test]
    fn join_warms_over_the_last_ten_minutes() {
        let (start, end) = (10_000, 13_600);
        assert_eq!(find_warmth(start, end, start - 3600), 0.);
        assert!((find_warmth(start, end, start - 300) - 0.5).abs() < 1e-6);
        assert_eq!(find_warmth(start, end, start + 60), 1.);
        assert_eq!(find_warmth(start, end, end), 0.);
    }
}
