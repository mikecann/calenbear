//! The Upcoming list: what hasn't finished yet, under the day it's on.

use crate::model::MergedEvent;
use crate::week::DaySpan;

/// One day's heading in the Upcoming list and what goes under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpcomingDay {
    /// Its index in the days given to [`list_upcoming`].
    pub day: usize,
    /// Indexes into the events given, all-day ones first, then by start.
    pub events: Vec<usize>,
}

/// Groups `events` by day for the Upcoming list, from `now` on. An event
/// still going (started before `now` or on an earlier day) is listed once,
/// under the day it's going on now, so a three-day event isn't repeated on
/// each of its days. Finished events, and days with nothing, are left out.
pub fn list_upcoming(events: &[MergedEvent], days: &[DaySpan], now: i64) -> Vec<UpcomingDay> {
    let mut grouped: Vec<UpcomingDay> = Vec::new();
    for (index, event) in events.iter().enumerate() {
        let shown = &event.shown;
        if shown.ends_at <= now {
            continue;
        }
        let listed_at = shown.starts_at.max(now);
        let Some(day) = days
            .iter()
            .position(|d| d.starts_at <= listed_at && listed_at < d.ends_at)
        else {
            continue;
        };
        match grouped.iter_mut().find(|g| g.day == day) {
            Some(group) => group.events.push(index),
            None => grouped.push(UpcomingDay {
                day,
                events: vec![index],
            }),
        }
    }
    grouped.sort_by_key(|g| g.day);
    for group in &mut grouped {
        group.events.sort_by(|a, b| {
            let (a, b) = (&events[*a].shown, &events[*b].shown);
            (!a.all_day, a.starts_at, &a.title).cmp(&(!b.all_day, b.starts_at, &b.title))
        });
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CalendarEvent, Participation};

    const HOUR: i64 = 3600;
    const DAY: i64 = 24 * HOUR;

    fn days() -> Vec<DaySpan> {
        (0..4)
            .map(|n| DaySpan {
                date: chrono::NaiveDate::from_ymd_opt(2026, 12, 18 + n as u32).unwrap(),
                starts_at: n * DAY,
                ends_at: (n + 1) * DAY,
            })
            .collect()
    }

    fn event(title: &str, starts_at: i64, ends_at: i64, all_day: bool) -> MergedEvent {
        MergedEvent {
            shown: CalendarEvent {
                id: title.into(),
                invite_uid: None,
                calendar_id: "c".into(),
                title: title.into(),
                starts_at,
                ends_at,
                all_day,
                location: None,
                notes: None,
                url: None,
                participation: Participation::Accepted,
                guests: Vec::new(),
                editable: false,
                busy_only: false,
                answerable: false,
                organised_by_you: false,
                from_google: false,
                repeats: false,
            },
            calendar_ids: vec!["c".into()],
            copy_ids: Vec::new(),
            editable_id: None,
            answer_ids: Vec::new(),
            participation: Participation::Accepted,
        }
    }

    fn titles(events: &[MergedEvent], day: &UpcomingDay) -> Vec<String> {
        day.events
            .iter()
            .map(|i| events[*i].shown.title.clone())
            .collect()
    }

    #[test]
    fn finished_events_are_left_out_and_ones_going_now_stay() {
        let events = [
            event("Breakfast", 8 * HOUR, 9 * HOUR, false),
            event("Lunch", 12 * HOUR, 13 * HOUR, false),
            event("Dinner", 19 * HOUR, 20 * HOUR, false),
        ];
        let listed = list_upcoming(&events, &days(), 12 * HOUR + 1800);
        assert_eq!(listed.len(), 1);
        assert_eq!(titles(&events, &listed[0]), vec!["Lunch", "Dinner"]);
    }

    #[test]
    fn a_multi_day_event_is_listed_once_under_today() {
        let events = [
            event("Offsite", 0, 3 * DAY, true),
            event("Tomorrow's meeting", DAY + 9 * HOUR, DAY + 10 * HOUR, false),
        ];
        let listed = list_upcoming(&events, &days(), 10 * HOUR);
        let by_day: Vec<(usize, Vec<String>)> =
            listed.iter().map(|d| (d.day, titles(&events, d))).collect();
        assert_eq!(
            by_day,
            vec![
                (0, vec!["Offsite".to_string()]),
                (1, vec!["Tomorrow's meeting".to_string()]),
            ]
        );
    }

    #[test]
    fn all_day_events_come_first_then_by_start() {
        let events = [
            event("Late", DAY + 20 * HOUR, DAY + 21 * HOUR, false),
            event("Early", DAY + 7 * HOUR, DAY + 8 * HOUR, false),
            event("Birthday", DAY, 2 * DAY, true),
        ];
        let listed = list_upcoming(&events, &days(), 0);
        assert_eq!(
            titles(&events, &listed[0]),
            vec!["Birthday", "Early", "Late"]
        );
    }

    #[test]
    fn events_past_the_last_day_are_left_out() {
        let events = [event("Far off", 10 * DAY, 10 * DAY + HOUR, false)];
        assert!(list_upcoming(&events, &days(), 0).is_empty());
    }
}
