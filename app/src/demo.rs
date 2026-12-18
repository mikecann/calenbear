//! A made-up week shaped like real data, for screenshots and checks: two
//! Google accounts (a work calendar named after its address, as Google names
//! them), a double invite, a "busy" shadow of the work account, a declined
//! meeting, HTML notes as Zoom and Ashby write them, a pile-up of overlaps,
//! an event past midnight and all-day events over several days.

use calenbear_core::{find_week_start, CalendarEvent, CalendarInfo, CalendarKind, Participation};
use chrono::{Days, Local, NaiveDate, TimeZone};

const PERSONAL: &str = "mike@example.com";
const WORK: &str = "mike@work.example";

pub fn list_demo_calendars() -> Vec<CalendarInfo> {
    let calendar = |id: &str, title: &str, account: &str, color: u32, kind| CalendarInfo {
        id: id.into(),
        title: title.into(),
        account: account.into(),
        color,
        kind,
    };
    vec![
        calendar("me", "mike cann", PERSONAL, 0x5B8CFF, CalendarKind::Regular),
        calendar(
            "family",
            "Family",
            PERSONAL,
            0xE8608A,
            CalendarKind::Regular,
        ),
        calendar(
            "south-west",
            "South West events",
            PERSONAL,
            0x36C47F,
            CalendarKind::Regular,
        ),
        calendar(
            "birthdays",
            "Birthdays",
            PERSONAL,
            0xC9A227,
            CalendarKind::Birthdays,
        ),
        calendar("work-busy", WORK, PERSONAL, 0x8E8E93, CalendarKind::Regular),
        calendar(
            "holidays",
            "Holidays in Australia",
            PERSONAL,
            0x2E9E6B,
            CalendarKind::Subscription,
        ),
        calendar("work", WORK, WORK, 0xF0A530, CalendarKind::Regular),
    ]
}

const ZOOM_NOTES: &str = "This is a Zoom meeting. Click this link to join: <a href=\"https://example.zoom.us/j/86900000001?pwd=abc&amp;x=1\">https://example.zoom.us/j/86900000001?pwd=abc&amp;x=1</a><br />Meeting ID: 869 0000 0001<br />Passcode: 4n&amp;8 (desktop)<br /><br />View interview briefing and leave feedback at: <a href=\"https://hiring.example/briefings/1234\">https://hiring.example/briefings/1234</a> <p></p><p><strong>Candidate:</strong> <span>Sam Rivera</span> (<a href=\"https://linkedin.example/in/sam-rivera\" rel=\"noopener \" target=\"_blank\">LinkedIn Profile</a>)</p><p></p><p><strong>Agenda:</strong></p><ul><li><p>12:15 PM - 1:00 PM (PST) - Lunch</p></li><li><p>1:00 PM - 2:00 PM (PST) - Coding Interview</p><ul><li><p>Alex Chen (<a target=\"_blank\" href=\"https://linkedin.example/in/alex-chen\">LinkedIn</a>)</p></li></ul></li></ul>";

const MEET_NOTES: &str = "Quarterly planning, bring your numbers.<br><br>Join with Google Meet: https://meet.google.com/abc-defg-hij<br>Or dial: +1 555-0100 PIN: 123&nbsp;456#<br><br>-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-<br>Please do not edit this section.<br>-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-";

struct DemoEvent {
    day: u64,
    start: (u32, u32),
    minutes: i64,
    calendar: &'static str,
    title: &'static str,
    uid: Option<&'static str>,
    participation: Participation,
    location: Option<&'static str>,
    notes: Option<&'static str>,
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
        location: None,
        notes: None,
    }
}

fn invite(event: DemoEvent, uid: &'static str, participation: Participation) -> DemoEvent {
    DemoEvent {
        uid: Some(uid),
        participation,
        ..event
    }
}

fn with_notes(event: DemoEvent, location: Option<&'static str>, notes: &'static str) -> DemoEvent {
    DemoEvent {
        location,
        notes: Some(notes),
        ..event
    }
}

fn list_week() -> Vec<DemoEvent> {
    let interview = "Interview - Sam Rivera - Developer Experience Engineer";
    let zoom = Some("https://example.zoom.us/j/86900000001?pwd=abc&x=1");
    vec![
        timed(0, (3, 0), 60, "work", "Eng show and tell"),
        timed(0, (7, 30), 45, "family", "School drop off"),
        timed(0, (9, 0), 30, "work", "Team sync"),
        timed(0, (16, 0), 60, "me", "Squash"),
        // A pile-up: four at once on Tuesday morning.
        timed(1, (10, 0), 60, "work", "Design review"),
        timed(1, (10, 0), 30, "work", "Docs pairing"),
        timed(1, (10, 15), 90, "me", "Dentist"),
        timed(1, (10, 30), 30, "family", "Call the plumber"),
        timed(1, (11, 0), 15, "work", "Quick check-in"),
        timed(1, (18, 0), 90, "me", "Shopping trip"),
        timed(2, (9, 0), 30, "work", "Team sync"),
        invite(
            timed(2, (10, 0), 60, "work", "Offsite planning"),
            "uid-offsite",
            Participation::Declined,
        ),
        with_notes(
            invite(
                timed(2, (13, 0), 60, "work", "Quarterly planning"),
                "uid-plan",
                Participation::Accepted,
            ),
            None,
            MEET_NOTES,
        ),
        timed(2, (17, 30), 60, "family", "Evening walk"),
        with_notes(
            invite(
                timed(3, (8, 0), 45, "work", interview),
                "uid-interview",
                Participation::Pending,
            ),
            zoom,
            ZOOM_NOTES,
        ),
        with_notes(
            invite(
                timed(3, (8, 0), 45, "me", interview),
                "uid-interview",
                Participation::Accepted,
            ),
            zoom,
            ZOOM_NOTES,
        ),
        timed(3, (8, 0), 45, "work-busy", "busy"),
        timed(3, (13, 30), 60, "me", "Exercise"),
        timed(4, (9, 0), 30, "work", "Team sync"),
        timed(4, (11, 0), 120, "work", "Release prep"),
        with_notes(
            timed(4, (12, 0), 60, "me", "Lunch with Sam"),
            Some("Busselton Jetty Cafe"),
            "Their shout this time",
        ),
        timed(5, (9, 0), 180, "south-west", "Markets by the Bay"),
        timed(5, (18, 0), 180, "south-west", "Outdoor cinema"),
        timed(5, (23, 0), 120, "me", "Late night drum and bass"),
        timed(6, (17, 30), 30, "family", "Recycling bins"),
    ]
}

pub fn list_demo_events(starts_at: i64, ends_at: i64) -> Vec<CalendarEvent> {
    let Some(from) = Local.timestamp_opt(starts_at, 0).single() else {
        return Vec::new();
    };
    let monday = find_week_start(from.date_naive());
    let mut out: Vec<CalendarEvent> = list_week()
        .into_iter()
        .enumerate()
        .filter_map(|(index, e)| {
            let date = monday.checked_add_days(Days::new(e.day))?;
            let start = Local
                .from_local_datetime(&date.and_hms_opt(e.start.0, e.start.1, 0)?)
                .earliest()?;
            Some(CalendarEvent {
                id: format!("demo-{monday}-{index}"),
                invite_uid: e.uid.map(str::to_string),
                calendar_id: e.calendar.into(),
                title: e.title.into(),
                starts_at: start.timestamp(),
                ends_at: start.timestamp() + e.minutes * 60,
                all_day: false,
                location: e.location.map(str::to_string),
                notes: e.notes.map(str::to_string),
                url: None,
                participation: e.participation,
            })
        })
        .collect();
    out.extend(all_day(monday, 0, 3, "work", "Team offsite in Perth"));
    out.extend(all_day(monday, 4, 1, "holidays", "Last day of school"));
    out.extend(all_day(monday, 4, 1, "birthdays", "Robin's birthday"));
    out.retain(|e| e.ends_at > starts_at && e.starts_at < ends_at);
    out
}

fn all_day(
    monday: NaiveDate,
    day: u64,
    days: u64,
    calendar: &str,
    title: &str,
) -> Option<CalendarEvent> {
    let first = monday.checked_add_days(Days::new(day))?;
    let after = first.checked_add_days(Days::new(days))?;
    let start = Local
        .from_local_datetime(&first.and_hms_opt(0, 0, 0)?)
        .earliest()?;
    let end = Local
        .from_local_datetime(&after.and_hms_opt(0, 0, 0)?)
        .earliest()?;
    Some(CalendarEvent {
        id: format!("demo-{monday}-all-day-{day}-{calendar}"),
        invite_uid: None,
        calendar_id: calendar.into(),
        title: title.into(),
        starts_at: start.timestamp(),
        ends_at: end.timestamp(),
        all_day: true,
        location: None,
        notes: None,
        url: None,
        participation: Participation::NotInvited,
    })
}
