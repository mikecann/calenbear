use chrono::{Datelike, Days, NaiveDate, TimeZone};

/// One day of the week shown, with its bounds in unix seconds (local
/// midnight to the next local midnight, so a day can be 23 or 25 hours
/// where clocks change).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DaySpan {
    pub date: NaiveDate,
    pub starts_at: i64,
    pub ends_at: i64,
}

/// The Monday on or before `date`.
pub fn find_week_start(date: NaiveDate) -> NaiveDate {
    let back = u64::from(date.weekday().num_days_from_monday());
    date.checked_sub_days(Days::new(back)).unwrap_or(date)
}

/// The seven days from `week_start`, in the given time zone.
pub fn list_week_days<Tz: TimeZone>(week_start: NaiveDate, zone: &Tz) -> Vec<DaySpan> {
    list_days(week_start, 7, zone)
}

/// `count` days from `first`, in the given time zone.
pub fn list_days<Tz: TimeZone>(first: NaiveDate, count: u64, zone: &Tz) -> Vec<DaySpan> {
    (0..count)
        .filter_map(|offset| first.checked_add_days(Days::new(offset)))
        .map(|date| DaySpan {
            date,
            starts_at: get_local_midnight(date, zone),
            ends_at: get_local_midnight(date.succ_opt().unwrap_or(date), zone),
        })
        .collect()
}

/// Local midnight as unix seconds. Where midnight itself doesn't exist (a
/// clock change at midnight), the earliest time that day that does.
pub fn get_local_midnight<Tz: TimeZone>(date: NaiveDate, zone: &Tz) -> i64 {
    (0..=3)
        .filter_map(|hour| date.and_hms_opt(hour, 0, 0))
        .find_map(|naive| zone.from_local_datetime(&naive).earliest())
        .map(|at| at.timestamp())
        .unwrap_or_else(|| {
            date.and_hms_opt(0, 0, 0)
                .map_or(0, |n| n.and_utc().timestamp())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn weeks_start_on_monday() {
        assert_eq!(find_week_start(date(2026, 12, 18)), date(2026, 12, 14));
        assert_eq!(find_week_start(date(2026, 12, 14)), date(2026, 12, 14));
        assert_eq!(find_week_start(date(2027, 1, 3)), date(2026, 12, 28));
    }

    #[test]
    fn days_run_local_midnight_to_midnight() {
        let perth = FixedOffset::east_opt(8 * 3600).unwrap();
        let days = list_week_days(date(2026, 12, 14), &perth);
        assert_eq!(days.len(), 7);
        assert_eq!(days[0].date, date(2026, 12, 14));
        // 2026-12-14T00:00+08:00
        assert_eq!(days[0].starts_at, 1_797_177_600);
        assert!(days.iter().all(|d| d.ends_at - d.starts_at == 86_400));
        assert_eq!(days[6].date, date(2026, 12, 20));
    }
}
