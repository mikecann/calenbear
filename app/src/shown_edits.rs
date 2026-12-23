//! What you've just changed, shown over what was last read: an event moved
//! by hand, or one just made. It shows straight away, and goes once Google
//! has been read again and says the same.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use calenbear_core::CalendarEvent;

/// A meeting's other copies (your other account's, the Mac's) can take a
/// while to hear about a move. After this, they're believed.
const COPIES_CATCH_UP: Duration = Duration::from_secs(120);

/// Reads that show the change: ones started from this generation on.
#[derive(Clone, Copy, Debug)]
struct SavedAt {
    generation: u64,
    at: Instant,
}

struct Moved {
    span: (i64, i64),
    /// The copy the change was made to, whose next read is the truth.
    is_changed_copy: bool,
    saved: Option<SavedAt>,
    /// The copy as it was when it was moved: drawn from when no month read
    /// has it, between the one it left and the one it's gone to being read.
    event: Option<CalendarEvent>,
    /// A change already saved but not yet read, which this one's on top of:
    /// what to show again if this one's put back.
    before: Option<Box<Moved>>,
}

impl Moved {
    /// Whether the read of `events`, started as `generation`, says all there
    /// is to say about it.
    fn is_settled(
        &self,
        id: &str,
        generation: u64,
        events: &[CalendarEvent],
        now: Instant,
    ) -> bool {
        let Some(saved) = self.saved.filter(|s| s.generation <= generation) else {
            return false;
        };
        // A read without it says nothing of it: it was of another month, or
        // its calendar couldn't be read.
        let Some(read) = events.iter().find(|event| event.id == *id) else {
            return false;
        };
        self.is_changed_copy
            || (read.starts_at, read.ends_at) == self.span
            || now.saturating_duration_since(saved.at) > COPIES_CATCH_UP
    }
}

struct Made {
    event: CalendarEvent,
    saved: Option<SavedAt>,
}

/// Longer than any read takes: after this nothing still needs telling.
const READS_FINISH: Duration = Duration::from_secs(600);

struct Known {
    /// The first read that knows it too.
    generation: u64,
    at: Instant,
    /// The event as it is, or `None` once deleted.
    event: Option<CalendarEvent>,
}

#[derive(Default)]
pub struct ShownEdits {
    moved: HashMap<String, Moved>,
    made: Vec<Made>,
    /// What's known of events changed here, by id, that a read begun before
    /// it doesn't know.
    known: HashMap<String, Known>,
    /// The id each event made here first showed under, by Google's id for
    /// it, so it stays the same box on screen.
    first_ids: HashMap<String, String>,
}

impl ShownEdits {
    /// Shows every copy (`copies`, as last read, of `copy_ids`) at `span`,
    /// the change being made to `changed_copy`.
    pub fn move_copies(
        &mut self,
        copy_ids: &[String],
        copies: &[CalendarEvent],
        changed_copy: &str,
        span: (i64, i64),
    ) {
        for id in copy_ids {
            let before = self.moved.remove(id).filter(|m| m.saved.is_some());
            let moved = Moved {
                span,
                is_changed_copy: id == changed_copy,
                saved: None,
                event: copies.iter().find(|copy| copy.id == *id).cloned(),
                before: before.map(Box::new),
            };
            self.moved.insert(id.clone(), moved);
        }
    }

    /// Shows them as they were before the last move: as last read, or as
    /// saved since.
    pub fn put_back(&mut self, copy_ids: &[String]) {
        for id in copy_ids {
            if let Some(before) = self.moved.remove(id).and_then(|moved| moved.before) {
                self.moved.insert(id.clone(), *before);
            }
        }
    }

    /// Google took the change: reads from `generation` on show it.
    pub fn note_saved(&mut self, copy_ids: &[String], generation: u64, at: Instant) {
        for id in copy_ids {
            if let Some(moved) = self.moved.get_mut(id) {
                moved.saved = Some(SavedAt { generation, at });
                moved.before = None;
            }
        }
    }

    /// Shows an event being made, under an id of its own.
    pub fn add_made(&mut self, event: CalendarEvent) {
        self.made.push(Made { event, saved: None });
    }

    /// Google made the event shown as `first_id`: reads from `generation`
    /// on have it.
    pub fn note_made(
        &mut self,
        first_id: &str,
        event: CalendarEvent,
        generation: u64,
        at: Instant,
    ) {
        let Some(made) = self.made.iter_mut().find(|m| m.event.id == first_id) else {
            return;
        };
        self.first_ids
            .insert(event.id.clone(), first_id.to_string());
        made.event = event;
        made.saved = Some(SavedAt { generation, at });
    }

    pub fn remove_made(&mut self, id: &str) {
        self.made.retain(|made| made.event.id != id);
    }

    /// Deleted: no read begun before `generation` brings it back.
    pub fn note_gone(&mut self, id: &str, generation: u64, at: Instant) {
        self.remove_made(id);
        self.moved.remove(id);
        let known = Known {
            generation,
            at,
            event: None,
        };
        self.known.insert(id.to_string(), known);
    }

    /// Puts right, in a read of `starts_at` to `ends_at` begun as
    /// `generation`, what's been moved or deleted since it began.
    pub fn correct_read(
        &mut self,
        generation: u64,
        events: &mut Vec<CalendarEvent>,
        (starts_at, ends_at): (i64, i64),
        now: Instant,
    ) {
        self.known
            .retain(|_, known| now.saturating_duration_since(known.at) < READS_FINISH);
        for (id, known) in &self.known {
            if known.generation <= generation {
                continue;
            }
            events.retain(|event| event.id != *id);
            events.extend(
                known
                    .event
                    .iter()
                    .filter(|e| e.starts_at < ends_at && e.ends_at > starts_at)
                    .cloned(),
            );
        }
    }

    /// Lets go of what the read of `events` between `starts_at` and
    /// `ends_at`, started as `generation`, makes plain: it says nothing of
    /// the calendars `unread`. The moved copies it settles, as read: any month read earlier
    /// has them as they were.
    pub fn note_read(
        &mut self,
        generation: u64,
        events: &[CalendarEvent],
        (starts_at, ends_at): (i64, i64),
        unread: &BTreeSet<String>,
        now: Instant,
    ) -> Vec<CalendarEvent> {
        let mut settled = Vec::new();
        let known = &mut self.known;
        let mut settle = |id: &String, moved: &Moved| {
            let event = events.iter().find(|event| event.id == *id).cloned();
            let saved = moved.saved.map_or(generation, |saved| saved.generation);
            known.insert(
                id.clone(),
                Known {
                    generation: saved,
                    at: now,
                    event: event.clone(),
                },
            );
            settled.extend(event);
        };
        self.moved.retain(|id, moved| {
            let before = moved.before.take();
            if let Some(before) = before {
                if before.is_settled(id, generation, events, now) {
                    settle(id, &before);
                } else {
                    moved.before = Some(before);
                }
            }
            if moved.is_settled(id, generation, events, now) {
                settle(id, moved);
                return false;
            }
            // Never turned up where it went: it's gone since.
            let is_overdue = moved.saved.is_some_and(|saved| {
                saved.generation <= generation
                    && now.saturating_duration_since(saved.at) > COPIES_CATCH_UP
            });
            let went_here = moved.span.0 < ends_at && moved.span.1 > starts_at;
            let is_read = match &moved.event {
                Some(event) => !unread.contains(&event.calendar_id),
                None => unread.is_empty(),
            };
            !(is_overdue && went_here && is_read)
        });
        self.made.retain(|made| {
            let Some(saved) = made.saved.filter(|s| s.generation <= generation) else {
                return true;
            };
            let is_read = events.iter().any(|event| event.id == made.event.id);
            !is_read && now.saturating_duration_since(saved.at) <= COPIES_CATCH_UP
        });
        settled
    }

    /// Where `event` is shown.
    pub fn find_span(&self, event: &CalendarEvent) -> (i64, i64) {
        self.moved
            .get(&event.id)
            .map_or((event.starts_at, event.ends_at), |moved| moved.span)
    }

    /// `event` as it's shown.
    pub fn apply(&self, event: &CalendarEvent) -> CalendarEvent {
        let (starts_at, ends_at) = self.find_span(event);
        CalendarEvent {
            starts_at,
            ends_at,
            ..event.clone()
        }
    }

    #[cfg(test)]
    fn is_moved(&self, id: &str) -> bool {
        self.moved.contains_key(id)
    }

    pub fn list_made(&self) -> impl Iterator<Item = &CalendarEvent> {
        self.made.iter().map(|made| &made.event)
    }

    /// The moved copy `id`, as it was when it was moved.
    pub fn find_moved(&self, id: &str) -> Option<&CalendarEvent> {
        self.moved.get(id)?.event.as_ref()
    }

    /// The copies moved, with each as it was when it was.
    pub fn list_moved(&self) -> impl Iterator<Item = (&String, Option<&CalendarEvent>)> {
        self.moved
            .iter()
            .map(|(id, moved)| (id, moved.event.as_ref()))
    }

    /// The id to know an event's box by from frame to frame.
    pub fn find_first_id<'a>(&'a self, id: &'a str) -> &'a str {
        self.first_ids.get(id).map_or(id, String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calenbear_core::Participation;

    const NONE: BTreeSet<String> = BTreeSet::new();
    const ALWAYS: (i64, i64) = (i64::MIN, i64::MAX);

    fn event(id: &str, starts_at: i64) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            invite_uid: None,
            calendar_id: "me".into(),
            title: "Squash".into(),
            starts_at,
            ends_at: starts_at + 3600,
            all_day: false,
            location: None,
            notes: None,
            url: None,
            participation: Participation::NotInvited,
            guests: Vec::new(),
            editable: true,
            busy_only: false,
            answerable: false,
            organised_by_you: true,
            from_google: true,
            repeats: false,
        }
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn a_read_begun_before_the_save_doesnt_flick_it_back() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.move_copies(&ids(&["a"]), &[], "a", (900, 4500));
        edits.note_read(5, &[event("a", 0)], ALWAYS, &NONE, now);
        edits.note_saved(&ids(&["a"]), 7, now);
        edits.note_read(6, &[event("a", 0)], ALWAYS, &NONE, now);
        assert_eq!(edits.find_span(&event("a", 0)), (900, 4500));
        edits.note_read(7, &[event("a", 900)], ALWAYS, &NONE, now);
        assert!(!edits.is_moved("a"));
    }

    #[test]
    fn a_read_after_the_save_is_believed_whatever_it_says() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.move_copies(&ids(&["a"]), &[], "a", (900, 4500));
        edits.note_saved(&ids(&["a"]), 7, now);
        // Another month: it says nothing about this event.
        edits.note_read(7, &[event("other", 0)], ALWAYS, &NONE, now);
        assert!(edits.is_moved("a"));
        // Someone moved it again.
        edits.note_read(8, &[event("a", 1800)], ALWAYS, &NONE, now);
        assert_eq!(edits.find_span(&event("a", 1800)), (1800, 5400));
    }

    #[test]
    fn a_slower_copy_stays_with_it_until_it_catches_up() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.move_copies(&ids(&["a", "b"]), &[], "a", (900, 4500));
        edits.note_saved(&ids(&["a", "b"]), 7, now);
        edits.note_read(7, &[event("a", 900), event("b", 0)], ALWAYS, &NONE, now);
        assert_eq!(edits.find_span(&event("b", 0)), (900, 4500));
        edits.note_read(8, &[event("b", 900)], ALWAYS, &NONE, now);
        assert!(!edits.is_moved("b"));
        // One that never hears about it is believed in the end.
        edits.move_copies(&ids(&["b"]), &[], "a", (900, 4500));
        edits.note_saved(&ids(&["b"]), 9, now);
        edits.note_read(
            9,
            &[event("b", 0)],
            ALWAYS,
            &NONE,
            now + Duration::from_secs(121),
        );
        assert!(!edits.is_moved("b"));
    }

    #[test]
    fn an_undo_not_gone_ahead_with_leaves_it_where_it_was_saved() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.move_copies(&ids(&["a"]), &[], "a", (900, 4500));
        edits.note_saved(&ids(&["a"]), 7, now);
        edits.move_copies(&ids(&["a"]), &[], "a", (0, 3600));
        edits.put_back(&ids(&["a"]));
        assert_eq!(edits.find_span(&event("a", 0)), (900, 4500));
        // Read while it was being asked about: the read's right.
        edits.move_copies(&ids(&["a"]), &[], "a", (0, 3600));
        let settled = edits.note_read(7, &[event("a", 900)], ALWAYS, &NONE, now);
        assert_eq!(settled, [event("a", 900)]);
        assert!(edits.is_moved("a"));
        edits.put_back(&ids(&["a"]));
        assert!(!edits.is_moved("a"));
    }

    #[test]
    fn a_made_event_stays_the_same_box_until_its_read() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.add_made(event("new-1", 0));
        edits.note_read(3, &[], ALWAYS, &NONE, now);
        assert_eq!(edits.list_made().count(), 1);
        edits.note_made("new-1", event("google|x", 0), 4, now);
        assert_eq!(edits.find_first_id("google|x"), "new-1");
        edits.note_read(3, &[], ALWAYS, &NONE, now);
        assert_eq!(edits.list_made().count(), 1);
        edits.note_read(4, &[event("google|x", 0)], ALWAYS, &NONE, now);
        assert_eq!(edits.list_made().count(), 0);
        assert_eq!(edits.find_first_id("google|x"), "new-1");
    }

    #[test]
    fn one_moved_to_a_month_not_read_yet_is_still_drawn() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.move_copies(&ids(&["a"]), &[event("a", 0)], "a", (900, 4500));
        edits.note_saved(&ids(&["a"]), 7, now);
        // The month it left, read again without it.
        assert_eq!(edits.note_read(7, &[], ALWAYS, &NONE, now), []);
        assert_eq!(edits.find_moved("a"), Some(&event("a", 0)));
        // The month it went to: any other month's told.
        let settled = edits.note_read(8, &[event("a", 900)], ALWAYS, &NONE, now);
        assert_eq!(settled, [event("a", 900)]);
        // A read of the month it left, begun before the save and only now
        // finished, doesn't bring it back.
        let mut late = vec![event("a", 0)];
        edits.correct_read(6, &mut late, (0, 800), now);
        assert_eq!(late, []);
        let mut late = vec![event("a", 0)];
        edits.correct_read(6, &mut late, (0, 1000), now);
        assert_eq!(late, [event("a", 900)]);
        // One deleted elsewhere meanwhile isn't drawn for ever.
        edits.move_copies(&ids(&["b"]), &[event("b", 0)], "b", (900, 4500));
        edits.note_saved(&ids(&["b"]), 9, now);
        let late = now + Duration::from_secs(121);
        edits.note_read(9, &[], (-9000, 0), &NONE, late);
        assert!(edits.is_moved("b"));
        // Nor taken as deleted when its calendar couldn't be read.
        let unread = [event("b", 0).calendar_id].into();
        edits.note_read(9, &[], ALWAYS, &unread, late);
        assert!(edits.is_moved("b"));
        edits.note_read(9, &[], ALWAYS, &NONE, late);
        assert!(!edits.is_moved("b"));
    }

    #[test]
    fn a_read_begun_before_a_delete_doesnt_bring_it_back() {
        let mut edits = ShownEdits::default();
        let now = Instant::now();
        edits.note_gone("a", 7, now);
        // Undone in Google itself, say: a later read's believed.
        let mut later = vec![event("a", 0)];
        edits.correct_read(7, &mut later, (0, 9000), now);
        assert_eq!(later.len(), 1);
        // One begun before, however late it finishes.
        let mut late = vec![event("a", 0), event("b", 0)];
        edits.correct_read(6, &mut late, (0, 9000), now);
        assert_eq!(late, [event("b", 0)]);
    }
}
