//! Changing your own events: what the edit form shows and how what's typed
//! in it becomes times again. Dates and times are typed as people write
//! them ("Thu 17 Dec 2026", "17 Dec", "2026-12-17", "8:30 am", "14:30").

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

/// The start and end typed into the form, in `zone`. A start or end left
/// as it was keeps its exact time (the form shows minutes, and can't say
/// which of a repeated hour it is). When only the start was changed, the
/// end moves with it, keeping the event's length.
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
        parse_date(text, year).map_err(|problem| match problem {
            DateProblem::NotADate => format!("{what} \"{}\" isn't a date", text.trim()),
            DateProblem::Ambiguous {
                day_first,
                month_first,
            } => format!(
                "{what} \"{}\" could be {} or {}: write the month as a word",
                text.trim(),
                format_date(day_first),
                format_date(month_first)
            ),
        })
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
    if !start_moved && end_kept {
        return Ok(original);
    }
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
    let starts_at = if start_moved {
        local(
            date(&now.start_date, "Start")?,
            time(&now.start_time, "Start")?,
        )?
    } else {
        original.0
    };
    let ends_at = if end_kept {
        starts_at + (original.1 - original.0)
    } else {
        local(date(&now.end_date, "End")?, time(&now.end_time, "End")?)?
    };
    if ends_at < starts_at {
        return Err("It ends before it starts".into());
    }
    Ok((starts_at, ends_at))
}

/// Why typed text isn't one date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateProblem {
    NotADate,
    /// Numbers alone, readable either way round ("3/4"): rather than guess,
    /// it's refused.
    Ambiguous {
        day_first: NaiveDate,
        month_first: NaiveDate,
    },
}

/// A date as typed: as the form shows it ("Thu 17 Dec 2026"), "17 Dec",
/// "Dec 17", "2026-12-17", or numbers that can only be read one way
/// ("17/12", "12/17/2026"). Without a year, `year`.
pub fn parse_date(text: &str, year: i32) -> Result<NaiveDate, DateProblem> {
    let date = parse_any_date(text, year)?;
    // chrono's %Y takes any digits as a year ("17 Dec26" is year 26): no
    // one means a date before the year 1000.
    if date.year() < 1000 {
        return Err(DateProblem::NotADate);
    }
    Ok(date)
}

fn parse_any_date(text: &str, year: i32) -> Result<NaiveDate, DateProblem> {
    let cleaned: String = text.trim().replace(',', " ");
    let mut words: Vec<String> = cleaned
        .split_whitespace()
        // A weekday in front says nothing the date doesn't.
        .skip_while(|w| w.len() >= 3 && is_weekday(w))
        .map(str::to_string)
        .collect();
    // "17 Dec 26" is 2026, as "17/12/26" is: chrono's %Y would take it as
    // year 26. Three digits, or five, is no year at all.
    if let [_, _, typed_year] = words.as_mut_slice() {
        if typed_year.chars().all(|c| c.is_ascii_digit()) {
            match typed_year.len() {
                1 | 2 => *typed_year = format!("20{typed_year:0>2}"),
                4 => {}
                _ => return Err(DateProblem::NotADate),
            }
        }
    }
    let text = words.join(" ");
    // ISO only with the whole year: chrono's %Y takes "03-04-26" as year 3.
    let has_full_year = text.split('-').next().is_some_and(|year| year.len() == 4);
    if has_full_year {
        if let Ok(date) = NaiveDate::parse_from_str(&text, "%Y-%m-%d") {
            return Ok(date);
        }
    }
    for format in ["%d %b %Y", "%d %B %Y", "%b %d %Y", "%B %d %Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(&text, format) {
            return Ok(date);
        }
    }
    let with_year = format!("{text} {year}");
    for format in ["%d %b %Y", "%d %B %Y", "%b %d %Y", "%B %d %Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(&with_year, format) {
            return Ok(date);
        }
    }
    parse_numeric_date(&text, year)
}

/// "17/12", "12/17/2026", "3.4.26": day and month either way round, taken
/// only when just one way is a real date (or both ways are the same day).
fn parse_numeric_date(text: &str, year: i32) -> Result<NaiveDate, DateProblem> {
    let parts: Vec<&str> = text.split(['/', '.', '-']).map(str::trim).collect();
    let number = |part: &str| -> Result<u32, DateProblem> {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return Err(DateProblem::NotADate);
        }
        part.parse().map_err(|_| DateProblem::NotADate)
    };
    let (first, second, year) = match parts.as_slice() {
        [first, second] => (number(first)?, number(second)?, year),
        [first, second, typed_year] => {
            let typed = i32::try_from(number(typed_year)?).map_err(|_| DateProblem::NotADate)?;
            // "26" is 2026, by what was typed: "026" and "0026" aren't.
            let year = match typed_year.len() {
                1 | 2 => 2000 + typed,
                4 => typed,
                _ => return Err(DateProblem::NotADate),
            };
            (number(first)?, number(second)?, year)
        }
        _ => return Err(DateProblem::NotADate),
    };
    // Not offered two dates in the year 226 either.
    if year < 1000 {
        return Err(DateProblem::NotADate);
    }
    let day_first = NaiveDate::from_ymd_opt(year, second, first);
    let month_first = NaiveDate::from_ymd_opt(year, first, second);
    match (day_first, month_first) {
        (Some(day_first), Some(month_first)) if day_first != month_first => {
            Err(DateProblem::Ambiguous {
                day_first,
                month_first,
            })
        }
        (Some(date), _) | (None, Some(date)) => Ok(date),
        (None, None) => Err(DateProblem::NotADate),
    }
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
            "12/17",
            "12/17/26",
            "2026-12-17",
        ] {
            assert_eq!(parse_date(text, 2026).ok(), want, "{text}");
        }
        // What the form shows reads back as itself.
        let shown = format_date(NaiveDate::from_ymd_opt(2026, 3, 4).unwrap());
        assert_eq!(
            parse_date(&shown, 2026).ok(),
            NaiveDate::from_ymd_opt(2026, 3, 4)
        );
        assert_eq!(parse_date("someday", 2026), Err(DateProblem::NotADate));
        // Not year 3: numbers that read two ways are refused.
        assert!(matches!(
            parse_date("03-04-26", 2026),
            Err(DateProblem::Ambiguous { .. })
        ));
        assert_eq!(
            parse_date("17-12-26", 2026).ok(),
            NaiveDate::from_ymd_opt(2026, 12, 17)
        );
        assert_eq!(parse_date("31/2", 2026), Err(DateProblem::NotADate));
        // A month by name with a short year is this century, not year 26.
        assert_eq!(
            parse_date("17 Dec 26", 2026).ok(),
            NaiveDate::from_ymd_opt(2026, 12, 17)
        );
        assert_eq!(
            parse_date("Dec 17 26", 2026).ok(),
            NaiveDate::from_ymd_opt(2026, 12, 17)
        );
        assert_eq!(parse_date("17 Dec 226", 2026), Err(DateProblem::NotADate));
        for text in [
            "17 Dec26",
            "Dec 17 0026",
            "17/12/226",
            "0026-12-17",
            "17/12/0026",
            "17/12/026",
            "3/4/226",
            "3/4/0226",
        ] {
            assert_eq!(parse_date(text, 2026), Err(DateProblem::NotADate), "{text}");
        }
        assert_eq!(
            parse_date("5/5", 2026).ok(),
            NaiveDate::from_ymd_opt(2026, 5, 5)
        );
    }

    #[test]
    fn a_date_that_reads_both_ways_is_refused() {
        assert_eq!(
            parse_date("3/4", 2026),
            Err(DateProblem::Ambiguous {
                day_first: NaiveDate::from_ymd_opt(2026, 4, 3).unwrap(),
                month_first: NaiveDate::from_ymd_opt(2026, 3, 4).unwrap(),
            })
        );
        let event = draft(at(2026, 12, 17, 8, 0), at(2026, 12, 17, 8, 45), false);
        let was = when_to_text(&event, &perth());
        let now = WhenText {
            start_date: "3/4".into(),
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
            Err("Start \"3/4\" could be Fri 3 Apr 2026 or Wed 4 Mar 2026: write the month as a word".into())
        );
    }

    #[test]
    fn times_left_as_they_were_are_kept_exactly() {
        // Seconds the form doesn't show.
        let event = draft(
            at(2026, 12, 17, 8, 0) + 30,
            at(2026, 12, 17, 8, 45) + 30,
            false,
        );
        let text = when_to_text(&event, &perth());
        let read = read_when(
            false,
            &text,
            &text,
            (event.starts_at, event.ends_at),
            &perth(),
        );
        assert_eq!(read, Ok((event.starts_at, event.ends_at)));
        // The second 1:30 am of the night New York's clocks go back.
        let zone = chrono_tz::America::New_York;
        let second = zone
            .with_ymd_and_hms(2026, 11, 1, 1, 30, 0)
            .latest()
            .unwrap()
            .timestamp();
        let event = draft(second, second + 1800, false);
        let text = when_to_text(&event, &zone);
        let read = read_when(false, &text, &text, (event.starts_at, event.ends_at), &zone);
        assert_eq!(read, Ok((event.starts_at, event.ends_at)));
        // Changing only the end keeps the start exactly.
        let now = WhenText {
            end_time: "3:00 am".into(),
            ..text.clone()
        };
        let read = read_when(false, &text, &now, (event.starts_at, event.ends_at), &zone);
        assert_eq!(read.map(|(start, _)| start), Ok(event.starts_at));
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
