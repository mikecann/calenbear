/// Where one timed event sits in a day's column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedEvent {
    /// Its index in the slice given to [`layout_day`].
    pub index: usize,
    /// Minutes from the start of the day to its top, clipped to the day.
    pub start_minute: u32,
    /// Minutes from the start of the day to its bottom, clipped to the day.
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
/// for a day starting at `day_starts_at`, as Google Calendar does: events
/// starting at about the same time sit side by side, one starting well into
/// another is drawn over it, indented. Each event also widens into columns
/// beside it that are free for its whole time. Events outside the day are
/// left out; the rest come back in drawing order, later ones on top.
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

fn minutes_into_day(at: i64, day_starts_at: i64) -> u32 {
    ((at - day_starts_at) / 60).clamp(0, MINUTES_PER_DAY) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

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
        let placed = layout_day(&[(9 * HOUR, 10 * HOUR), (11 * HOUR, 12 * HOUR)], 0, 15);
        assert!(placed.iter().all(|p| p.left == 0. && p.width == 1.));
        assert_eq!(placed[0].start_minute, 540);
        assert_eq!(placed[0].end_minute, 600);
    }

    #[test]
    fn events_starting_together_sit_side_by_side() {
        let placed = layout_day(&[(9 * HOUR, 11 * HOUR), (9 * HOUR + 900, 12 * HOUR)], 0, 15);
        assert_near(find(&placed, 0).left, 0.);
        assert_near(find(&placed, 0).width, 0.5);
        assert_near(find(&placed, 1).left, 0.5);
        assert_near(find(&placed, 1).width, 0.5);
    }

    #[test]
    fn an_event_starting_well_into_another_stacks_over_it() {
        let placed = layout_day(&[(11 * HOUR, 13 * HOUR), (12 * HOUR, 13 * HOUR)], 0, 15);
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
        let placed = layout_day(&spans, 0, 15);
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
        let placed = layout_day(&spans, 0, 15);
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
        let placed = layout_day(&spans, 0, 15);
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
        let placed = layout_day(&spans, 0, 15);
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
        let placed = layout_day(&spans, day, 15);
        assert_eq!(placed.len(), 2, "the event on the day before is left out");
        assert_eq!((placed[0].start_minute, placed[0].end_minute), (0, 60));
        assert_eq!((placed[1].start_minute, placed[1].end_minute), (120, 135));
    }
}
