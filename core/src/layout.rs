/// Where one timed event sits in a day's column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedEvent {
    /// Its index in the slice given to [`layout_day`].
    pub index: usize,
    /// Minutes from the start of the day to its top, clipped to the day.
    pub start_minute: u32,
    /// Minutes from the start of the day to its bottom, clipped to the day.
    pub end_minute: u32,
    /// Which side-by-side column it's in, from the left.
    pub column: usize,
    /// How many columns its group of overlapping events needs.
    pub column_count: usize,
}

const MINUTES_PER_DAY: i64 = 24 * 60;

/// Lays out one day's timed events, given as (start, end) in unix seconds,
/// for a day starting at `day_starts_at`. Events that overlap sit side by
/// side; each group of events that overlap one another, directly or through
/// others, shares one column count. Events outside the day are left out.
///
/// `min_minutes` is the shortest an event is drawn, so a 5 minute event is
/// still a box you can read and click; it counts towards overlaps too.
pub fn layout_day(spans: &[(i64, i64)], day_starts_at: i64, min_minutes: u32) -> Vec<PlacedEvent> {
    let day_ends_at = day_starts_at + MINUTES_PER_DAY * 60;
    let mut placed: Vec<PlacedEvent> = spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| *start < day_ends_at && *end > day_starts_at)
        .map(|(index, (start, end))| {
            let start_minute = minutes_into_day(*start, day_starts_at);
            let end_minute = minutes_into_day(*end, day_starts_at)
                .max(start_minute + min_minutes)
                .min(MINUTES_PER_DAY as u32);
            PlacedEvent {
                index,
                start_minute,
                end_minute,
                column: 0,
                column_count: 1,
            }
        })
        .collect();
    placed.sort_by_key(|p| (p.start_minute, std::cmp::Reverse(p.end_minute), p.index));

    let mut group_start = 0;
    let mut group_end_minute = 0;
    // The minute each column is free again, for the group being built.
    let mut column_free_at: Vec<u32> = Vec::new();
    for i in 0..placed.len() {
        if i > group_start && placed[i].start_minute >= group_end_minute {
            finish_group(&mut placed[group_start..i], column_free_at.len());
            group_start = i;
            column_free_at.clear();
        }
        let start = placed[i].start_minute;
        let column = match column_free_at.iter().position(|free_at| *free_at <= start) {
            Some(column) => column,
            None => {
                column_free_at.push(0);
                column_free_at.len() - 1
            }
        };
        column_free_at[column] = placed[i].end_minute;
        placed[i].column = column;
        group_end_minute = if i == group_start {
            placed[i].end_minute
        } else {
            group_end_minute.max(placed[i].end_minute)
        };
    }
    let columns = column_free_at.len();
    finish_group(&mut placed[group_start..], columns);
    placed
}

fn finish_group(group: &mut [PlacedEvent], column_count: usize) {
    for placed in group {
        placed.column_count = column_count.max(1);
    }
}

fn minutes_into_day(at: i64, day_starts_at: i64) -> u32 {
    ((at - day_starts_at) / 60).clamp(0, MINUTES_PER_DAY) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    #[test]
    fn lone_events_take_the_whole_width() {
        let placed = layout_day(&[(9 * HOUR, 10 * HOUR), (11 * HOUR, 12 * HOUR)], 0, 15);
        assert!(placed.iter().all(|p| p.column == 0 && p.column_count == 1));
        assert_eq!(placed[0].start_minute, 540);
        assert_eq!(placed[0].end_minute, 600);
    }

    #[test]
    fn overlapping_events_sit_side_by_side() {
        let placed = layout_day(&[(9 * HOUR, 11 * HOUR), (10 * HOUR, 12 * HOUR)], 0, 15);
        assert_eq!((placed[0].column, placed[0].column_count), (0, 2));
        assert_eq!((placed[1].column, placed[1].column_count), (1, 2));
    }

    #[test]
    fn a_freed_column_is_reused_within_a_group() {
        // A long event, with two short ones one after the other beside it.
        let spans = [
            (9 * HOUR, 12 * HOUR),
            (9 * HOUR, 10 * HOUR),
            (10 * HOUR, 11 * HOUR),
        ];
        let placed = layout_day(&spans, 0, 15);
        assert!(placed.iter().all(|p| p.column_count == 2));
        let short_columns: Vec<_> = placed
            .iter()
            .filter(|p| p.index != 0)
            .map(|p| p.column)
            .collect();
        assert_eq!(short_columns, vec![1, 1]);
    }

    #[test]
    fn separate_groups_get_their_own_column_counts() {
        let spans = [
            (9 * HOUR, 10 * HOUR),
            (9 * HOUR, 10 * HOUR),
            (14 * HOUR, 15 * HOUR),
        ];
        let placed = layout_day(&spans, 0, 15);
        let afternoon = placed.iter().find(|p| p.index == 2).copied();
        assert_eq!(afternoon.map(|p| p.column_count), Some(1));
    }

    #[test]
    fn events_are_clipped_to_the_day_and_kept_readable() {
        let day = 24 * HOUR;
        let spans = [
            (day - HOUR, day + HOUR),
            (day + 2 * HOUR, day + 2 * HOUR + 60),
            (0, HOUR),
        ];
        let placed = layout_day(&spans, day, 15);
        assert_eq!(placed.len(), 2, "the event on the day before is left out");
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (0, 60));
        assert_eq!((placed[1].start_minute, placed[1].end_minute), (120, 135));
    }
}
