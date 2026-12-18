//! Where today is up to: what's finished, what's next and how far through
//! the day it is, for greying out the past and pointing at what's next.

use crate::week::DaySpan;

/// The first of `events` (start, end), in start order, that hasn't finished
/// by `now`: the one going on now, or else the next to start.
pub fn find_next_up(events: &[(i64, i64)], now: i64) -> Option<usize> {
    events
        .iter()
        .enumerate()
        .filter(|(_, (_, ends_at))| *ends_at > now)
        .min_by_key(|(_, (starts_at, _))| *starts_at)
        .map(|(index, _)| index)
}

/// How long until `starts_at`, for the next-up label: "now" once it has
/// started, "in 42m", "in 1h", "in 2h 5m".
pub fn format_starts_in(starts_at: i64, now: i64) -> String {
    let minutes = (starts_at - now + 59) / 60;
    if minutes <= 0 {
        return "now".to_string();
    }
    let (hours, minutes) = (minutes / 60, minutes % 60);
    match (hours, minutes) {
        (0, m) => format!("in {m}m"),
        (h, 0) => format!("in {h}h"),
        (h, m) => format!("in {h}h {m}m"),
    }
}

/// How far through `day` `now` is, from 0 to 1.
pub fn find_day_progress(day: &DaySpan, now: i64) -> f32 {
    let length = (day.ends_at - day.starts_at).max(1) as f32;
    ((now - day.starts_at) as f32 / length).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    #[test]
    fn next_up_skips_finished_events_and_keeps_one_going_now() {
        let events = [
            (8 * HOUR, 9 * HOUR),
            (13 * HOUR, 14 * HOUR),
            (15 * HOUR, 16 * HOUR),
        ];
        assert_eq!(find_next_up(&events, 10 * HOUR), Some(1));
        assert_eq!(find_next_up(&events, 13 * HOUR + 1800), Some(1));
        assert_eq!(find_next_up(&events, 14 * HOUR), Some(2));
        assert_eq!(find_next_up(&events, 16 * HOUR), None);
    }

    #[test]
    fn starts_in_rounds_up_to_the_minute() {
        assert_eq!(format_starts_in(HOUR, HOUR - 42 * 60 + 30), "in 42m");
        assert_eq!(format_starts_in(HOUR, HOUR - 1), "in 1m");
        assert_eq!(format_starts_in(2 * HOUR, 0), "in 2h");
        assert_eq!(format_starts_in(2 * HOUR + 300, 0), "in 2h 5m");
        assert_eq!(format_starts_in(HOUR, HOUR), "now");
        assert_eq!(format_starts_in(HOUR, HOUR + 600), "now");
    }

    #[test]
    fn day_progress_is_clamped_to_the_day() {
        let day = DaySpan {
            date: chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            starts_at: 0,
            ends_at: 24 * HOUR,
        };
        assert_eq!(find_day_progress(&day, 12 * HOUR), 0.5);
        assert_eq!(find_day_progress(&day, -HOUR), 0.);
        assert_eq!(find_day_progress(&day, 30 * HOUR), 1.);
    }
}
