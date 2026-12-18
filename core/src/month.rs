//! The month grid: which weeks it shows, and where each event sits in a
//! week's row so a multi-day event is one bar across its days.

use chrono::{Datelike, Days, Months, NaiveDate};

use crate::week::find_week_start;

/// The Mondays that start each row of the grid for the month holding
/// `date`: from the week with its 1st to the week with its last day, so 4
/// to 6 rows.
pub fn list_month_weeks(date: NaiveDate) -> Vec<NaiveDate> {
    let first = date.with_day(1).unwrap_or(date);
    let last = first
        .checked_add_months(Months::new(1))
        .and_then(|next| next.pred_opt())
        .unwrap_or(first);
    let mut weeks = Vec::new();
    let mut week = find_week_start(first);
    while week <= last {
        weeks.push(week);
        match week.checked_add_days(Days::new(7)) {
            Some(next) => week = next,
            None => break,
        }
    }
    weeks
}

/// Something in one week's row: the first and last day it covers, from 0
/// (Monday) to 6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSpan {
    pub first_day: usize,
    pub last_day: usize,
}

impl RowSpan {
    fn covers(&self, day: usize) -> bool {
        self.first_day <= day && day <= self.last_day
    }
}

/// The line, from the top, each span goes on, in the order given: each takes
/// the topmost line that's free on all its days. Give multi-day and all-day
/// things first, so their bars line up across the days they cover.
pub fn place_in_lanes(spans: &[RowSpan]) -> Vec<usize> {
    // Which lanes are taken on each day.
    let mut taken: [Vec<bool>; 7] = Default::default();
    spans
        .iter()
        .map(|span| {
            let days = span.first_day.min(6)..=span.last_day.min(6);
            let lane = (0..)
                .find(|lane| {
                    days.clone()
                        .all(|day| !taken[day].get(*lane).copied().unwrap_or(false))
                })
                .unwrap_or(0);
            for day in days {
                if taken[day].len() <= lane {
                    taken[day].resize(lane + 1, false);
                }
                taken[day][lane] = true;
            }
            lane
        })
        .collect()
}

/// What fits in a row with room for `room` lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FittedRow {
    /// Whether each span is drawn.
    pub shown: Vec<bool>,
    /// For each day, how many of its things are left out. When it's more
    /// than none, "+N more" takes that day's last line.
    pub more: [usize; 7],
}

/// Fits a row's spans, placed by [`place_in_lanes`], into `room` lines. A
/// day with more than fits gives its last line to "+N more", so a bar on
/// that line is left out on every day it covers rather than cut in two.
pub fn fit_row(spans: &[RowSpan], lanes: &[usize], room: usize) -> FittedRow {
    let needed: [usize; 7] = std::array::from_fn(|day| {
        spans
            .iter()
            .zip(lanes)
            .filter(|(span, _)| span.covers(day))
            .map(|(_, lane)| lane + 1)
            .max()
            .unwrap_or(0)
    });
    let overflows = |day: usize| needed[day] > room;
    let shown: Vec<bool> = spans
        .iter()
        .zip(lanes)
        .map(|(span, lane)| {
            if room == 0 || *lane >= room {
                return false;
            }
            let on_last_line = *lane == room - 1;
            !(on_last_line && (span.first_day..=span.last_day.min(6)).any(overflows))
        })
        .collect();
    let more = std::array::from_fn(|day| {
        spans
            .iter()
            .zip(&shown)
            .filter(|(span, shown)| span.covers(day) && !**shown)
            .count()
    });
    FittedRow { shown, more }
}

/// Which spans to leave out of a row so `day` fits in `room` lines, taking
/// `finished` ones first in the order given: on a full today, what's done
/// makes way for what's still to come. Leaves nothing out when it fits, or
/// when there's no room at all.
pub fn find_finished_to_hide(
    spans: &[RowSpan],
    finished: &[bool],
    day: usize,
    room: usize,
) -> Vec<bool> {
    let mut hidden = vec![false; spans.len()];
    if room == 0 {
        return hidden;
    }
    loop {
        let kept: Vec<RowSpan> = spans
            .iter()
            .zip(&hidden)
            .filter(|(_, hidden)| !**hidden)
            .map(|(span, _)| *span)
            .collect();
        let fitted = fit_row(&kept, &place_in_lanes(&kept), room);
        if fitted.more.get(day).copied().unwrap_or(0) == 0 {
            return hidden;
        }
        let next = (0..spans.len()).find(|i| finished[*i] && !hidden[*i] && spans[*i].covers(day));
        match next {
            Some(i) => hidden[i] = true,
            None => return hidden,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn span(first_day: usize, last_day: usize) -> RowSpan {
        RowSpan {
            first_day,
            last_day,
        }
    }

    #[test]
    fn a_month_runs_from_the_week_of_its_first_to_the_week_of_its_last() {
        let weeks = list_month_weeks(date(2026, 12, 18));
        assert_eq!(weeks.first(), Some(&date(2026, 11, 30)));
        assert_eq!(weeks.last(), Some(&date(2026, 12, 28)));
        assert_eq!(weeks.len(), 5);
        // February 2027 starts on a Monday and has 28 days: four rows.
        assert_eq!(list_month_weeks(date(2027, 2, 10)).len(), 4);
        // August 2027 starts on a Sunday: six rows.
        assert_eq!(list_month_weeks(date(2027, 8, 1)).len(), 6);
    }

    #[test]
    fn spans_take_the_topmost_line_free_on_all_their_days() {
        // A bar Mon to Wed, one on Tue alone, then one Wed to Fri.
        let lanes = place_in_lanes(&[span(0, 2), span(1, 1), span(2, 4)]);
        assert_eq!(lanes, vec![0, 1, 1]);
    }

    #[test]
    fn everything_shows_when_there_is_room() {
        let spans = [span(0, 2), span(1, 1)];
        let fitted = fit_row(&spans, &place_in_lanes(&spans), 3);
        assert_eq!(fitted.shown, vec![true, true]);
        assert_eq!(fitted.more, [0; 7]);
    }

    #[test]
    fn a_full_day_gives_its_last_line_to_more() {
        // Tuesday has four things and room for three lines.
        let spans = [span(1, 1), span(1, 1), span(1, 1), span(1, 1), span(0, 0)];
        let lanes = place_in_lanes(&spans);
        let fitted = fit_row(&spans, &lanes, 3);
        assert_eq!(fitted.shown, vec![true, true, false, false, true]);
        assert_eq!(fitted.more[1], 2);
        assert_eq!(fitted.more[0], 0);
    }

    #[test]
    fn a_bar_on_the_last_line_goes_whole_where_any_of_its_days_is_full() {
        // Mon and Tue have two things each; a bar on the second line runs
        // Tue to Thu; Tuesday also has a third thing.
        let spans = [span(0, 1), span(1, 3), span(1, 1)];
        let lanes = place_in_lanes(&spans);
        assert_eq!(lanes, vec![0, 1, 2]);
        let fitted = fit_row(&spans, &lanes, 2);
        assert_eq!(fitted.shown, vec![true, false, false]);
        assert_eq!(fitted.more[1], 2);
        // Wednesday's line is free now, so it says what's missing there.
        assert_eq!(fitted.more[2], 1);
    }

    #[test]
    fn no_room_shows_only_counts() {
        let spans = [span(3, 3)];
        let fitted = fit_row(&spans, &place_in_lanes(&spans), 0);
        assert_eq!(fitted.shown, vec![false]);
        assert_eq!(fitted.more[3], 1);
    }

    #[test]
    fn a_full_today_hides_finished_events_first() {
        // Friday has five timed things and three are done.
        let spans = [span(4, 4); 5];
        let finished = [true, true, true, false, false];
        // Two have to go for the rest to fit, the earliest first.
        let hidden = find_finished_to_hide(&spans, &finished, 4, 3);
        assert_eq!(hidden, vec![true, true, false, false, false]);
        // With room for four, only the earliest has to go.
        let hidden = find_finished_to_hide(&spans, &finished, 4, 4);
        assert_eq!(hidden, vec![true, false, false, false, false]);
    }

    #[test]
    fn nothing_is_hidden_when_it_fits_or_nothing_is_finished() {
        let spans = [span(4, 4); 3];
        assert_eq!(
            find_finished_to_hide(&spans, &[true; 3], 4, 3),
            vec![false; 3]
        );
        let spans = [span(4, 4); 5];
        assert_eq!(
            find_finished_to_hide(&spans, &[false; 5], 4, 3),
            vec![false; 5]
        );
    }
}
