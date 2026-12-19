//! Changing your own events: what the edit form shows and how what's typed
//! in it becomes times again. Dates and times are typed as people write
//! them ("Thu 17 Dec 2026", "17/12", "8:30 am", "14:30").

use chrono::{Datelike, Duration, NaiveDate, NaiveTime, TimeZone};

/// What editing an event can change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventDraft {
    pub title: String,
    pub place: String,
    /// Plain text: HTML notes are turned into text to edit.
    pub notes: String,
    /// Unix seconds.
    pub starts_at: i64,
    /// Unix seconds. For a whole-day event, midnight after its last day.
    pub ends_at: i64,
    pub all_day: bool,
}

/// The form's date and time fields. A whole-day event has no times, and its
/// end date is its last day (not the day after, as stored).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhenText {
    pub start_date: String,
    pub start_time: String,
    pub end_date: String,
    pub end_time: String,
}

pub fn format_date(date: NaiveDate) -> String {
    date.format("%a %-d %b %Y").to_string()
}

pub fn format_time(time: NaiveTime) -> String {
    time.format("%-I:%M %P").to_string()
}

/// The draft's start and end as the form shows them, in `zone`.
pub fn when_to_text<Tz: TimeZone>(draft: &EventDraft, zone: &Tz) -> WhenText {
    let at = |unix: i64| {
        zone.timestamp_opt(unix, 0)
            .earliest()
            .map(|t| t.naive_local())
            .unwrap_or_default()
    };
    let (starts, ends) = (at(draft.starts_at), at(draft.ends_at));
    if draft.all_day {
        let last_day = ends
            .date()
            .pred_opt()
            .unwrap_or(ends.date())
            .max(starts.date());
        return WhenText {
            start_date: format_date(starts.date()),
            start_time: String::new(),
            end_date: format_date(last_day),
            end_time: String::new(),
        };
    }
    WhenText {
        start_date: format_date(starts.date()),
        start_time: format_time(starts.time()),
        end_date: format_date(ends.date()),
        end_time: format_time(ends.time()),
    }
}

/// The start and end typed into the form, in `zone`. When only the start
/// was changed, the end moves with it, keeping the event's length.
pub fn read_when<Tz: TimeZone>(
    all_day: bool,
    was: &WhenText,
    now: &WhenText,
    original: (i64, i64),
    zone: &Tz,
) -> Result<(i64, i64), String> {
    let year = zone
        .timestamp_opt(original.0, 0)
        .earliest()
        .map_or(2026, |t| t.year());
    let date = |text: &str, what: &str| {
        parse_date(text, year).ok_or_else(|| format!("{what} \"{}\" isn't a date", text.trim()))
    };
    let time = |text: &str, what: &str| {
        parse_time(text).ok_or_else(|| format!("{what} \"{}\" isn't a time", text.trim()))
    };
    let local = |date: NaiveDate, time: NaiveTime| {
        zone.from_local_datetime(&date.and_time(time))
            .earliest()
            .map(|t| t.timestamp())
            .ok_or_else(|| {
                format!(
                    "{} {} doesn't exist here",
                    format_date(date),
                    format_time(time)
                )
            })
    };
    let start_moved = was.start_date != now.start_date || was.start_time != now.start_time;
    let end_kept = was.end_date == now.end_date && was.end_time == now.end_time;
    if all_day {
        let first = date(&now.start_date, "Start")?;
        let last = if start_moved && end_kept {
            let length = date(&was.end_date, "End")? - date(&was.start_date, "Start")?;
            first + length
        } else {
            date(&now.end_date, "End")?
        };
        if last < first {
            return Err("It ends before it starts".into());
        }
        let after = last + Duration::days(1);
        return Ok((
            crate::get_local_midnight(first, zone),
            crate::get_local_midnight(after, zone),
        ));
    }
    let starts_at = local(
        date(&now.start_date, "Start")?,
        time(&now.start_time, "Start")?,
    )?;
    let ends_at = if start_moved && end_kept {
        starts_at + (original.1 - original.0)
    } else {
        local(date(&now.end_date, "End")?, time(&now.end_time, "End")?)?
    };
    if ends_at < starts_at {
        return Err("It ends before it starts".into());
    }
    Ok((starts_at, ends_at))
}

/// A date as typed: "Thu 17 Dec 2026", "17 Dec", "Dec 17", "17/12/2026",
/// "17/12" or "2026-12-17". Without a year, `year`.
pub fn parse_date(text: &str, year: i32) -> Option<NaiveDate> {
    let cleaned: String = text.trim().replace(',', " ");
    let words: Vec<&str> = cleaned
        .split_whitespace()
        // A weekday in front says nothing the date doesn't.
        .skip_while(|w| w.len() >= 3 && is_weekday(w))
        .collect();
    let text = words.join(" ");
    if let Ok(date) = NaiveDate::parse_from_str(&text, "%Y-%m-%d") {
        return Some(date);
    }
    for format in ["%d %b %Y", "%d %B %Y", "%b %d %Y", "%B %d %Y", "%d/%m/%Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(&text, format) {
            return Some(date);
        }
    }
    let with_year = format!("{text} {year}");
    for format in ["%d %b %Y", "%d %B %Y", "%b %d %Y", "%B %d %Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(&with_year, format) {
            return Some(date);
        }
    }
    let (day, month) = text.split_once('/')?;
    NaiveDate::from_ymd_opt(year, month.trim().parse().ok()?, day.trim().parse().ok()?)
}

fn is_weekday(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
        .iter()
        .any(|day| word.starts_with(day))
}

/// A time as typed: "8:30 am", "8.30pm", "8am", "14:30", "8", "noon".
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_ascii_lowercase().replace([' ', '.'], ":");
    let text = text.trim_matches(':');
    match text {
        "noon" | "midday" => return NaiveTime::from_hms_opt(12, 0, 0),
        "midnight" => return NaiveTime::from_hms_opt(0, 0, 0),
        _ => {}
    }
    let (clock, half) = if let Some(clock) = text.strip_suffix("am") {
        (clock, Some(false))
    } else if let Some(clock) = text.strip_suffix("pm") {
        (clock, Some(true))
    } else {
        (text, None)
    };
    let clock = clock.trim_end_matches(':');
    let (hour, minute) = match clock.split_once(':') {
        Some((h, m)) => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        None => (clock.parse::<u32>().ok()?, 0),
    };
    let hour = match half {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(false) => hour % 12,
        Some(true) => hour % 12 + 12,
        None => hour,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn perth() -> FixedOffset {
        FixedOffset::east_opt(8 * 3600).unwrap()
    }

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> i64 {
        perth()
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .unwrap()
            .timestamp()
    }

    fn draft(starts_at: i64, ends_at: i64, all_day: bool) -> EventDraft {
        EventDraft {
            title: "Squash".into(),
            place: String::new(),
            notes: String::new(),
            starts_at,
            ends_at,
            all_day,
        }
    }

    #[test]
    fn dates_are_read_as_people_type_them() {
        let want = NaiveDate::from_ymd_opt(2026, 12, 17);
        for text in [
            "Thu 17 Dec 2026",
            "17 Dec 2026",
            "17 December",
            "Dec 17",
            "Thursday, 17 Dec",
            "17/12/2026",
            "17/12",
            "2026-12-17",
        ] {
            assert_eq!(parse_date(text, 2026), want, "{text}");
        }
        assert_eq!(parse_date("someday", 2026), None);
        assert_eq!(parse_date("31/2", 2026), None);
    }

    #[test]
    fn times_are_read_as_people_type_them() {
        let want = NaiveTime::from_hms_opt(20, 30, 0);
        for text in ["8:30 pm", "8.30pm", "20:30", "8:30PM", " 8:30 pm "] {
            assert_eq!(parse_time(text), want, "{text}");
        }
        assert_eq!(parse_time("8am"), NaiveTime::from_hms_opt(8, 0, 0));
        assert_eq!(parse_time("12 am"), NaiveTime::from_hms_opt(0, 0, 0));
        assert_eq!(parse_time("12pm"), NaiveTime::from_hms_opt(12, 0, 0));
        assert_eq!(parse_time("noon"), NaiveTime::from_hms_opt(12, 0, 0));
        assert_eq!(parse_time("9"), NaiveTime::from_hms_opt(9, 0, 0));
        assert_eq!(parse_time("13pm"), None);
        assert_eq!(parse_time("later"), None);
    }

    #[test]
    fn the_form_shows_times_and_reads_them_back() {
        let event = draft(at(2026, 12, 17, 8, 0), at(2026, 12, 17, 8, 45), false);
        let text = when_to_text(&event, &perth());
        assert_eq!(text.start_date, "Thu 17 Dec 2026");
        assert_eq!(text.start_time, "8:00 am");
        assert_eq!(text.end_time, "8:45 am");
        let read = read_when(
            false,
            &text,
            &text,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(read, Ok((event.starts_at, event.ends_at)));
    }

    #[test]
    fn moving_only_the_start_keeps_the_length() {
        let event = draft(at(2026, 12, 17, 8, 0), at(2026, 12, 17, 8, 45), false);
        let was = when_to_text(&event, &perth());
        let now = WhenText {
            start_date: "Fri 18 Dec".into(),
            start_time: "2pm".into(),
            ..was.clone()
        };
        let read = read_when(
            false,
            &was,
            &now,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(
            read,
            Ok((at(2026, 12, 18, 14, 0), at(2026, 12, 18, 14, 45)))
        );
    }

    #[test]
    fn a_new_end_is_taken_as_typed() {
        let event = draft(at(2026, 12, 17, 8, 0), at(2026, 12, 17, 8, 45), false);
        let was = when_to_text(&event, &perth());
        let now = WhenText {
            end_time: "10:00".into(),
            ..was.clone()
        };
        let read = read_when(
            false,
            &was,
            &now,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(read, Ok((event.starts_at, at(2026, 12, 17, 10, 0))));
        let backwards = WhenText {
            end_time: "7am".into(),
            ..was.clone()
        };
        let read = read_when(
            false,
            &was,
            &backwards,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(read, Err("It ends before it starts".into()));
        let nonsense = WhenText {
            start_time: "soon".into(),
            ..was.clone()
        };
        let read = read_when(
            false,
            &was,
            &nonsense,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(read, Err("Start \"soon\" isn't a time".into()));
    }

    #[test]
    fn a_whole_day_event_shows_its_last_day_and_moves_whole() {
        let event = draft(at(2026, 12, 21, 0, 0), at(2026, 12, 23, 0, 0), true);
        let was = when_to_text(&event, &perth());
        assert_eq!(was.start_date, "Mon 21 Dec 2026");
        assert_eq!(was.end_date, "Tue 22 Dec 2026");
        assert_eq!(was.start_time, "");
        let now = WhenText {
            start_date: "24/12".into(),
            ..was.clone()
        };
        let read = read_when(true, &was, &now, (event.starts_at, event.ends_at), &perth());
        assert_eq!(read, Ok((at(2026, 12, 24, 0, 0), at(2026, 12, 26, 0, 0))));
    }
}
