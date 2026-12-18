//! A made-up week, the same shape as real data: two accounts, a double
//! invite, a "busy" shadow, a declined meeting and overlaps.

use calenbear_core::{find_week_start, CalendarEvent, CalendarInfo, CalendarKind, Participation};
use chrono::{Local, NaiveDate, TimeZone};

pub fn list_demo_calendars() -> Vec<CalendarInfo> {
    let calendar = |id: &str, title: &str, account: &str, color: u32, kind| CalendarInfo {
        id: id.into(),
        title: title.into(),
        account: account.into(),
        color,
        kind,
    };
    vec![
        calendar(
            "me",
            "mike cann",
            "mike@example.com",
            0x5B8CFF,
            CalendarKind::Regular,
        ),
        calendar(
            "family",
            "Family",
            "mike@example.com",
            0xE8608A,
            CalendarKind::Regular,
        ),
        calendar(
            "south-west",
            "South West events",
            "mike@example.com",
            0x36C47F,
            CalendarKind::Regular,
        ),
        calendar(
            "work-busy",
            "mike@work.example",
            "mike@example.com",
            0x8E8E93,
            CalendarKind::Regular,
        ),
        calendar(
            "holidays",
            "Holidays in Australia",
            "mike@example.com",
            0x2E9E6B,
            CalendarKind::Subscription,
        ),
        calendar(
            "work",
            "Calendar",
            "mike@work.example",
            0xF0A530,
            CalendarKind::Regular,
        ),
    ]
}

struct DemoEvent {
    day: u64,
    start: (u32, u32),
    minutes: i64,
    calendar: &'static str,
    title: &'static str,
    uid: Option<&'static str>,
    participation: Participation,
}

const fn timed(
    day: u64,
    start: (u32, u32),
    minutes: i64,
    calendar: &'static str,
    title: &'static str,
) -> DemoEvent {
    DemoEvent {
        day,
        start,
        minutes,
        calendar,
        title,
        uid: None,
        participation: Participation::NotInvited,
    }
}

pub fn list_demo_events(starts_at: i64, ends_at: i64) -> Vec<CalendarEvent> {
    let Some(from) = Local.timestamp_opt(starts_at, 0).single() else {
        return Vec::new();
    };
    let monday = find_week_start(from.date_naive());
    let invite = |e: DemoEvent, uid: &'static str, participation| DemoEvent {
        uid: Some(uid),
        participation,
        ..e
    };
    let events = vec![
        timed(0, (7, 30), 45, "family", "School drop off"),
        timed(0, (9, 0), 30, "work", "Team sync"),
        timed(0, (16, 0), 60, "me", "Squash"),
        timed(1, (8, 0), 60, "work", "Design review"),
        timed(1, (8, 30), 60, "work", "Docs pairing"),
        timed(1, (18, 0), 90, "me", "Shopping trip"),
        timed(2, (9, 0), 30, "work", "Team sync"),
        invite(
            timed(2, (10, 0), 60, "work", "Offsite planning"),
            "uid-offsite",
            Participation::Declined,
        ),
        timed(2, (17, 30), 60, "family", "Evening walk"),
        invite(
            timed(3, (8, 0), 45, "work", "Interview - Developer Experience"),
            "uid-interview",
            Participation::Pending,
        ),
        invite(
            timed(3, (8, 0), 45, "me", "Interview - Developer Experience"),
            "uid-interview",
            Participation::Accepted,
        ),
        timed(3, (8, 0), 45, "work-busy", "busy"),
        timed(3, (13, 30), 60, "me", "Exercise"),
        timed(4, (9, 0), 30, "work", "Team sync"),
        timed(4, (11, 0), 120, "work", "Release prep"),
        timed(4, (12, 0), 60, "me", "Lunch with Sam"),
        timed(5, (9, 0), 180, "south-west", "Markets by the Bay"),
        timed(5, (18, 0), 180, "south-west", "Outdoor cinema"),
        timed(6, (17, 30), 30, "family", "Recycling bins"),
    ];
    let mut out: Vec<CalendarEvent> = events
        .into_iter()
        .enumerate()
        .filter_map(|(index, e)| {
            let date = monday.checked_add_days(chrono::Days::new(e.day))?;
            let start = Local
                .from_local_datetime(&date.and_hms_opt(e.start.0, e.start.1, 0)?)
                .earliest()?;
            Some(CalendarEvent {
                id: format!("demo-{index}"),
                invite_uid: e.uid.map(str::to_string),
                calendar_id: e.calendar.into(),
                title: e.title.into(),
                starts_at: start.timestamp(),
                ends_at: start.timestamp() + e.minutes * 60,
                all_day: false,
                location: (e.title.starts_with("Interview"))
                    .then(|| "https://zoom.example/j/123".to_string()),
                notes: None,
                url: None,
                participation: e.participation,
            })
        })
        .collect();
    if let Some(event) = all_day(monday, 4, "holidays", "Last day of school") {
        out.push(event);
    }
    out.retain(|e| e.ends_at > starts_at && e.starts_at < ends_at);
    out
}

fn all_day(monday: NaiveDate, day: u64, calendar: &str, title: &str) -> Option<CalendarEvent> {
    let date = monday.checked_add_days(chrono::Days::new(day))?;
    let start = Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()?;
    Some(CalendarEvent {
        id: format!("demo-all-day-{day}"),
        invite_uid: None,
        calendar_id: calendar.into(),
        title: title.into(),
        starts_at: start.timestamp(),
        ends_at: start.timestamp() + 86_400,
        all_day: true,
        location: None,
        notes: None,
        url: None,
        participation: Participation::NotInvited,
    })
}
