use chrono::{LocalResult, TimeZone, Timelike};

use crate::week::DaySpan;

/// Where one timed event sits in a day's column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedEvent {
    /// Its index in the slice given to [`layout_day`].
    pub index: usize,
    /// Its top as a time of day on the clock, in minutes from midnight,
    /// clipped to the day. On a day the clocks change, that's where the
    /// grid's hour lines put it, not how long after midnight it is.
    pub start_minute: u32,
    /// Its bottom, as `start_minute`.
    pub end_minute: u32,
    /// Its left edge, as a fraction of the day's width.
    pub left: f32,
    /// Its width, as a fraction of the day's width.
    pub width: f32,
}

const MINUTES_PER_DAY: i64 = 24 * 60;
/// An event starting this long after the ones it overlaps is drawn over
/// them, indented, rather than squeezed in beside them: their titles still
/// show above it.
const STACK_AFTER_MINUTES: u32 = 30;
/// How far a stacked event is indented from the one under it, as a
/// fraction of the day's width.
const STACK_INDENT: f32 = 0.15;
/// The furthest a stacked event is indented, so it keeps some width.
const MAX_STACK_INDENT: f32 = 0.6;

/// Events side by side in columns, all at one indent: the day's events that
/// don't overlap anything, or a set stacked over an earlier event.
struct Layer {
    /// The event this layer is stacked on, as an index into the placed list.
    stacked_on: Option<usize>,
    /// The minute each column is free again.
    column_free_at: Vec<u32>,
}

/// Lays out one day's timed events, given as (start, end) in unix seconds,
/// on `day` in `zone`, as Google Calendar does: events
/// starting at about the same time sit side by side, one starting well into
/// another is drawn over it, indented. Each event also widens into columns
/// beside it that are free for its whole time. Events outside the day are
/// left out; the rest come back in drawing order, later ones on top.
///
/// `min_minutes` is the shortest an event is drawn, so a 5 minute event is
/// still a box you can read and click; it counts towards overlaps too.
pub fn layout_day<Tz: TimeZone>(
    spans: &[(i64, i64)],
    day: &DaySpan,
    zone: &Tz,
    min_minutes: u32,
) -> Vec<PlacedEvent> {
    let mut placed: Vec<PlacedEvent> = spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *start < day.ends_at && *end > day.starts_at)
        .map(|(index, (start, end))| {
            // From its start on the clock to its end on the clock, as the
            // grid's hour lines go (across the hour the clocks go forward,
            // the grid still draws the hour that was skipped). Except an
            // end in the second pass of the hour the clocks go back: the
            // grid draws that hour once, so the event runs as long as it
            // lasts, but no further than where the repeat ends.
            let start_minute = find_clock_minute(*start, day, zone);
            let clock_end = find_clock_minute(*end, day, zone);
            let repeat_ends_at = (*end < day.ends_at)
                .then(|| find_repeat_end_minute(*end, zone))
                .flatten();
            let end_minute = match repeat_ends_at {
                Some(repeat_end) => {
                    let lasts = (end - start.max(&day.starts_at)) / 60;
                    clock_end
                        .max(start_minute.saturating_add(u32::try_from(lasts).unwrap_or(0)))
                        .min(repeat_end)
                }
                None => clock_end,
            };
            let end_minute = end_minute
                .max(start_minute + min_minutes)
                .min(MINUTES_PER_DAY as u32);
            PlacedEvent {
                index,
                start_minute,
                end_minute,
                left: 0.,
                width: 1.,
            }
        })
        .collect();
    placed.sort_by_key(|p| (p.start_minute, std::cmp::Reverse(p.end_minute), p.index));

    // Which layer and column each event goes in.
    let mut layers: Vec<Layer> = Vec::new();
    let mut slots: Vec<(usize, usize)> = Vec::with_capacity(placed.len());
    for (i, event) in placed.iter().enumerate() {
        // Sorted by start, so the earlier events still going are the overlaps.
        let overlapping: Vec<usize> = (0..i)
            .filter(|j| placed[*j].end_minute > event.start_minute)
            .collect();
        let Some(layer) = overlapping.iter().map(|j| slots[*j].0).max() else {
            layers.push(Layer {
                stacked_on: None,
                column_free_at: vec![event.end_minute],
            });
            slots.push((layers.len() - 1, 0));
            continue;
        };
        let in_layer: Vec<usize> = overlapping
            .iter()
            .copied()
            .filter(|j| slots[*j].0 == layer)
            .collect();
        let starts_with_one = in_layer
            .iter()
            .any(|j| event.start_minute - placed[*j].start_minute < STACK_AFTER_MINUTES);
        let free_columns = &mut layers[layer].column_free_at;
        if let Some(column) = free_columns
            .iter()
            .position(|free_at| *free_at <= event.start_minute)
        {
            free_columns[column] = event.end_minute;
            slots.push((layer, column));
        } else if starts_with_one {
            free_columns.push(event.end_minute);
            slots.push((layer, free_columns.len() - 1));
        } else {
            // On top of the rightmost event it overlaps in that layer.
            let under = in_layer.iter().copied().max_by_key(|j| slots[*j].1);
            layers.push(Layer {
                stacked_on: under,
                column_free_at: vec![event.end_minute],
            });
            slots.push((layers.len() - 1, 0));
        }
    }

    // Where each layer sits. A layer is always stacked on an event in an
    // earlier one, so those are placed first.
    for (layer_index, layer) in layers.iter().enumerate() {
        let base = layer.stacked_on.map_or(0., |under| {
            (placed[under].left + STACK_INDENT).min(MAX_STACK_INDENT)
        });
        let columns = layer.column_free_at.len();
        let column_width = (1. - base) / columns as f32;
        let members: Vec<usize> = (0..placed.len())
            .filter(|i| slots[*i].0 == layer_index)
            .collect();
        for &i in &members {
            let column = slots[i].1;
            let is_free = |other_column: usize| {
                !members.iter().any(|j| {
                    slots[*j].1 == other_column
                        && placed[*j].start_minute < placed[i].end_minute
                        && placed[*j].end_minute > placed[i].start_minute
                })
            };
            let span = 1 + (column + 1..columns).take_while(|c| is_free(*c)).count();
            placed[i].left = base + column as f32 * column_width;
            placed[i].width = span as f32 * column_width;
        }
    }
    placed
}

/// Where `at` is on `day`'s clock, in minutes from midnight: 0 before the
/// day, the whole day after it.
fn find_clock_minute<Tz: TimeZone>(at: i64, day: &DaySpan, zone: &Tz) -> u32 {
    if at <= day.starts_at {
        return 0;
    }
    if at >= day.ends_at {
        return MINUTES_PER_DAY as u32;
    }
    zone.timestamp_opt(at, 0)
        .earliest()
        .map_or(0, |time| time.hour() * 60 + time.minute())
}

/// When `at` falls in the second pass of an hour the clocks went back
/// over, the minute on the clock where that repeat ends (the clock reads
/// on past it only once). `None` for any other time.
fn find_repeat_end_minute<Tz: TimeZone>(at: i64, zone: &Tz) -> Option<u32> {
    let local = zone.timestamp_opt(at, 0).single()?.naive_local();
    let LocalResult::Ambiguous(a, b) = zone.from_local_datetime(&local) else {
        return None;
    };
    let (first, second) = (
        a.timestamp().min(b.timestamp()),
        a.timestamp().max(b.timestamp()),
    );
    if at != second {
        return None;
    }
    let repeat_minutes = (second - first) / 60;
    let minute = |time: chrono::NaiveDateTime| {
        if time.date() == local.date() {
            time.hour() * 60 + time.minute()
        } else {
            MINUTES_PER_DAY as u32
        }
    };
    let on_the_minute = local.with_second(0)?;
    (1..=repeat_minutes)
        .map(|step| on_the_minute + chrono::Duration::minutes(step))
        .find(|time| !matches!(zone.from_local_datetime(time), LocalResult::Ambiguous(..)))
        .map(minute)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, Utc};

    const HOUR: i64 = 3600;

    /// 1 Jan 1970 in UTC, which starts at 0.
    fn first_day() -> DaySpan {
        crate::week::list_days(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(), 2, &Utc)[0]
    }

    fn layout_first_day(spans: &[(i64, i64)]) -> Vec<PlacedEvent> {
        layout_day(spans, &first_day(), &Utc, 15)
    }

    fn find(placed: &[PlacedEvent], index: usize) -> PlacedEvent {
        placed
            .iter()
            .find(|p| p.index == index)
            .copied()
            .expect("placed")
    }

    fn assert_near(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.001,
            "{actual} isn't {expected}"
        );
    }

    #[test]
    fn lone_events_take_the_whole_width() {
        let placed = layout_first_day(&[(9 * HOUR, 10 * HOUR), (11 * HOUR, 12 * HOUR)]);
        assert!(placed.iter().all(|p| p.left == 0. && p.width == 1.));
        assert_eq!(placed[0].start_minute, 540);
        assert_eq!(placed[0].end_minute, 600);
    }

    #[test]
    fn events_starting_together_sit_side_by_side() {
        let placed = layout_first_day(&[(9 * HOUR, 11 * HOUR), (9 * HOUR + 900, 12 * HOUR)]);
        assert_near(find(&placed, 0).left, 0.);
        assert_near(find(&placed, 0).width, 0.5);
        assert_near(find(&placed, 1).left, 0.5);
        assert_near(find(&placed, 1).width, 0.5);
    }

    #[test]
    fn an_event_starting_well_into_another_stacks_over_it() {
        let placed = layout_first_day(&[(11 * HOUR, 13 * HOUR), (12 * HOUR, 13 * HOUR)]);
        let (under, over) = (find(&placed, 0), find(&placed, 1));
        assert_near(under.width, 1.);
        assert_near(over.left, STACK_INDENT);
        assert_near(over.width, 1. - STACK_INDENT);
        let order: Vec<usize> = placed.iter().map(|p| p.index).collect();
        assert_eq!(order, vec![0, 1], "the later event is drawn on top");
    }

    #[test]
    fn a_freed_column_is_reused_rather_than_stacking() {
        // A long event, with two short ones one after the other beside it.
        let spans = [
            (9 * HOUR, 12 * HOUR),
            (9 * HOUR, 10 * HOUR),
            (10 * HOUR, 11 * HOUR),
        ];
        let placed = layout_first_day(&spans);
        assert!(placed.iter().all(|p| (p.width - 0.5).abs() < 0.001));
        assert_near(find(&placed, 1).left, 0.5);
        assert_near(find(&placed, 2).left, 0.5);
    }

    #[test]
    fn events_widen_into_free_columns_beside_them() {
        // Three at once, then one alone at the end of the group.
        let spans = [
            (9 * HOUR, 11 * HOUR),
            (9 * HOUR, 10 * HOUR),
            (9 * HOUR + 1200, 12 * HOUR),
            (11 * HOUR, 12 * HOUR),
        ];
        let placed = layout_first_day(&spans);
        let third = 1. / 3.;
        assert_near(find(&placed, 0).width, third);
        assert_near(find(&placed, 2).left, 2. * third);
        // At 11 only the event in the last column is still going.
        assert_near(find(&placed, 3).left, 0.);
        assert_near(find(&placed, 3).width, 2. * third);
    }

    #[test]
    fn stacking_stops_indenting_past_the_limit() {
        let spans: Vec<(i64, i64)> = (0..6).map(|n| (9 * HOUR + n * HOUR, 20 * HOUR)).collect();
        let placed = layout_first_day(&spans);
        assert!(placed.iter().all(|p| p.left <= MAX_STACK_INDENT + 0.001));
        assert!(placed
            .iter()
            .all(|p| p.width >= 1. - MAX_STACK_INDENT - 0.001));
    }

    #[test]
    fn separate_groups_are_laid_out_apart() {
        let spans = [
            (9 * HOUR, 10 * HOUR),
            (9 * HOUR, 10 * HOUR),
            (14 * HOUR, 15 * HOUR),
        ];
        let placed = layout_first_day(&spans);
        assert_near(find(&placed, 2).width, 1.);
    }

    #[test]
    fn events_are_clipped_to_the_day_and_kept_readable() {
        let day = 24 * HOUR;
        let spans = [
            (day - HOUR, day + HOUR),
            (day + 2 * HOUR, day + 2 * HOUR + 60),
            (0, HOUR),
        ];
        let second_day =
            crate::week::list_days(NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(), 2, &Utc)[1];
        assert_eq!(second_day.starts_at, day);
        let placed = layout_day(&spans, &second_day, &Utc, 15);
        assert_eq!(placed.len(), 2, "the event on the day before is left out");
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (0, 60));
        assert_eq!((placed[1].start_minute, placed[1].end_minute), (120, 135));
    }

    /// Sydney's clocks go forward at 2 am on 4 Oct 2026 (a 23-hour day) and
    /// back at 3 am on 5 Apr 2026 (a 25-hour day).
    fn sydney_day(month: u32, day: u32) -> DaySpan {
        let date = NaiveDate::from_ymd_opt(2026, month, day).unwrap();
        crate::week::list_days(date, 1, &chrono_tz::Australia::Sydney)[0]
    }

    fn sydney_at(month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        chrono_tz::Australia::Sydney
            .with_ymd_and_hms(2026, month, day, hour, minute, 0)
            .earliest()
            .unwrap()
            .timestamp()
    }

    #[test]
    fn after_the_clocks_go_forward_events_sit_at_their_clock_time() {
        let day = sydney_day(10, 4);
        assert_eq!(day.ends_at - day.starts_at, 23 * HOUR);
        let spans = [(sydney_at(10, 4, 9, 0), sydney_at(10, 4, 10, 0))];
        let placed = layout_day(&spans, &day, &chrono_tz::Australia::Sydney, 15);
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (540, 600));
    }

    #[test]
    fn after_the_clocks_go_back_events_sit_at_their_clock_time() {
        let day = sydney_day(4, 5);
        assert_eq!(day.ends_at - day.starts_at, 25 * HOUR);
        let zone = chrono_tz::Australia::Sydney;
        let spans = [
            (sydney_at(4, 5, 9, 0), sydney_at(4, 5, 10, 0)),
            // The day's last hour, past 24 hours after midnight.
            (sydney_at(4, 5, 23, 0), sydney_at(4, 6, 0, 0)),
        ];
        let placed = layout_day(&spans, &day, &zone, 15);
        assert_eq!(placed.len(), 2, "the last hour of a 25-hour day is kept");
        let nine = find(&placed, 0);
        assert_eq!((nine.start_minute, nine.end_minute), (540, 600));
        let late = find(&placed, 1);
        assert_eq!((late.start_minute, late.end_minute), (1380, 1440));
    }

    #[test]
    fn a_meeting_across_the_repeated_hour_is_drawn_as_long_as_it_lasts() {
        let day = sydney_day(4, 5);
        let zone = chrono_tz::Australia::Sydney;
        // Sydney repeats 2 to 3 am. From the first 2:10 to the second
        // 2:40: 90 minutes, though the clock says 30; it can't run past
        // the 3:00 line, where the repeat ends.
        let starts = sydney_at(4, 5, 2, 10);
        let placed = layout_day(&[(starts, starts + 90 * 60)], &day, &zone, 0);
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (130, 180));
        // From the first 2:50 to the second 2:10, which the clock says is
        // before it started.
        let starts = sydney_at(4, 5, 2, 50);
        let placed = layout_day(&[(starts, starts + 20 * 60)], &day, &zone, 0);
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (170, 180));
    }

    #[test]
    fn a_meeting_ending_after_the_repeated_hour_ends_at_its_clock_time() {
        let day = sydney_day(4, 5);
        let zone = chrono_tz::Australia::Sydney;
        // 1 am (+11) to 4 am (+10): four hours, drawn 1:00 to 4:00.
        let spans = [(sydney_at(4, 5, 1, 0), sydney_at(4, 5, 4, 0))];
        let placed = layout_day(&spans, &day, &zone, 15);
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (60, 240));
    }

    #[test]
    fn a_meeting_into_the_repeated_hour_doesnt_cover_the_next_one() {
        // New York repeats 1 to 2 am on 1 Nov 2026.
        let zone = chrono_tz::America::New_York;
        let date = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let day = crate::week::list_days(date, 1, &zone)[0];
        let first_one_ten = zone
            .with_ymd_and_hms(2026, 11, 1, 1, 10, 0)
            .earliest()
            .unwrap()
            .timestamp();
        let two_ten = zone
            .with_ymd_and_hms(2026, 11, 1, 2, 10, 0)
            .single()
            .unwrap()
            .timestamp();
        // First 1:10 to second 1:40, then a meeting at 2:10.
        let spans = [
            (first_one_ten, first_one_ten + 90 * 60),
            (two_ten, two_ten + 30 * 60),
        ];
        let placed = layout_day(&spans, &day, &zone, 15);
        let early = find(&placed, 0);
        assert_eq!((early.start_minute, early.end_minute), (70, 120));
        let later = find(&placed, 1);
        assert_eq!((later.start_minute, later.end_minute), (130, 160));
        // Neither overlaps the other: both full width, side by side in time.
        assert!(placed.iter().all(|p| p.left == 0. && p.width == 1.));
    }
}
