use crate::model::{CalendarEvent, MergedEvent, Participation};

/// Folds copies of the same occurrence held by different calendars into one
/// event, so an invite sent to both your personal and work addresses shows
/// once.
///
/// Two copies are the same occurrence when they share the invite's UID and
/// start time (the UID alone would fold every week of a repeating meeting into
/// one), or failing that when they start and end together and have the same
/// title. A "Busy" block that starts and ends with a real event is that event
/// seen through a free/busy-only share, and folds into it too. Copies in the
/// same calendar are never folded: those are two real events.
///
/// The result is in start order.
pub fn merge_duplicate_invites(mut events: Vec<CalendarEvent>) -> Vec<MergedEvent> {
    events.sort_by(|a, b| {
        (a.starts_at, a.ends_at, &a.calendar_id, &a.id).cmp(&(
            b.starts_at,
            b.ends_at,
            &b.calendar_id,
            &b.id,
        ))
    });
    let mut merged: Vec<MergedEvent> = Vec::new();
    for event in events {
        let twin = merged
            .iter_mut()
            .rev()
            .take_while(|m| m.shown.starts_at == event.starts_at)
            .find(|m| {
                !m.calendar_ids.contains(&event.calendar_id) && is_same_occurrence(&m.shown, &event)
            });
        match twin {
            Some(existing) => fold_copy_into(existing, event),
            None => merged.push(MergedEvent {
                calendar_ids: vec![event.calendar_id.clone()],
                copy_ids: vec![event.id.clone()],
                editable_id: event.editable.then(|| event.id.clone()),
                participation: event.participation,
                shown: event,
            }),
        }
    }
    merged
}

/// The events to draw: merged, with the ones every copy of which you
/// declined left out.
pub fn list_visible_events(events: Vec<CalendarEvent>) -> Vec<MergedEvent> {
    merge_duplicate_invites(events)
        .into_iter()
        .filter(|event| event.participation != Participation::Declined)
        .collect()
}

fn is_same_occurrence(a: &CalendarEvent, b: &CalendarEvent) -> bool {
    if a.starts_at != b.starts_at || a.all_day != b.all_day {
        return false;
    }
    if let (Some(uid_a), Some(uid_b)) = (&a.invite_uid, &b.invite_uid) {
        if uid_a == uid_b {
            return true;
        }
    }
    if a.ends_at != b.ends_at {
        return false;
    }
    let (title_a, title_b) = (normalize_title(&a.title), normalize_title(&b.title));
    title_a == title_b || is_busy_block(&title_a) || is_busy_block(&title_b)
}

fn fold_copy_into(existing: &mut MergedEvent, mut copy: CalendarEvent) {
    existing.participation = existing.participation.max(copy.participation);
    let copy_is_better = is_better_copy(&copy, &existing.shown);
    if existing.editable_id.is_none() && copy.editable {
        existing.editable_id = Some(copy.id.clone());
    }
    if copy_is_better {
        share_guest_list(&mut copy, &existing.shown);
        existing.calendar_ids.insert(0, copy.calendar_id.clone());
        existing.copy_ids.insert(0, copy.id.clone());
        existing.shown = copy;
    } else {
        share_guest_list(&mut existing.shown, &copy);
        existing.copy_ids.push(copy.id.clone());
        existing.calendar_ids.push(copy.calendar_id);
    }
}

/// Each copy of an invite sent to two of your addresses marks only its own
/// address as you; the copy shown marks both. A copy without a guest list
/// (a free/busy shadow) takes the other's.
fn share_guest_list(shown: &mut CalendarEvent, other: &CalendarEvent) {
    if shown.guests.is_empty() {
        shown.guests = other.guests.clone();
        return;
    }
    for me in other.guests.iter().filter(|guest| guest.is_me) {
        let Some(email) = me.email.as_deref() else {
            continue;
        };
        for guest in &mut shown.guests {
            if guest
                .email
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case(email))
            {
                guest.is_me = true;
            }
        }
    }
}

/// A real title beats "Busy"; then an answered copy beats a declined one;
/// then more detail (place, notes, link) wins. Ties keep the first copy.
fn is_better_copy(candidate: &CalendarEvent, current: &CalendarEvent) -> bool {
    let rank = |event: &CalendarEvent| {
        (
            !is_busy_block(&normalize_title(&event.title)),
            event.participation != Participation::Declined,
            event.detail_score(),
        )
    };
    rank(candidate) > rank(current)
}

fn normalize_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn is_busy_block(normalized_title: &str) -> bool {
    normalized_title == "busy" || normalized_title.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, calendar: &str, title: &str, starts_at: i64, ends_at: i64) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            invite_uid: None,
            calendar_id: calendar.into(),
            title: title.into(),
            starts_at,
            ends_at,
            all_day: false,
            location: None,
            notes: None,
            url: None,
            participation: Participation::NotInvited,
            guests: Vec::new(),
            editable: false,
        }
    }

    fn with_uid(mut event: CalendarEvent, uid: &str) -> CalendarEvent {
        event.invite_uid = Some(uid.into());
        event
    }

    #[test]
    fn folds_an_invite_sent_to_both_addresses() {
        let personal = with_uid(event("p1", "gmail", "Interview", 100, 200), "uid-1");
        let mut work = with_uid(event("w1", "convex", "Interview", 100, 200), "uid-1");
        work.url = Some("https://zoom.example/1".into());
        let merged = merge_duplicate_invites(vec![personal, work]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].shown.id, "w1", "the copy with the link is shown");
        assert_eq!(merged[0].calendar_ids, vec!["convex", "gmail"]);
    }

    #[test]
    fn the_shown_copy_marks_both_of_your_addresses() {
        use crate::model::{Guest, GuestAnswer};
        let guests = |me: &str| -> Vec<Guest> {
            ["boss@x.example", "me@home.example", "me@work.example"]
                .into_iter()
                .map(|email| Guest {
                    name: None,
                    email: Some(email.into()),
                    answer: GuestAnswer::Accepted,
                    optional: false,
                    organizer: false,
                    is_me: email == me,
                })
                .collect()
        };
        let mut personal = with_uid(event("p1", "gmail", "Interview", 100, 200), "uid-1");
        personal.guests = guests("me@home.example");
        let mut work = with_uid(event("w1", "convex", "Interview", 100, 200), "uid-1");
        work.guests = guests("me@work.example");
        let merged = merge_duplicate_invites(vec![personal, work]);
        let mine: Vec<_> = merged[0]
            .shown
            .guests
            .iter()
            .filter(|g| g.is_me)
            .filter_map(|g| g.email.as_deref())
            .collect();
        assert_eq!(mine, ["me@home.example", "me@work.example"]);
    }

    #[test]
    fn keeps_each_week_of_a_repeating_meeting() {
        let week_one = with_uid(event("a", "convex", "Standup", 100, 200), "uid-r");
        let week_two = with_uid(event("b", "convex", "Standup", 700, 800), "uid-r");
        let week_one_personal = with_uid(event("c", "gmail", "Standup", 100, 200), "uid-r");
        let merged = merge_duplicate_invites(vec![week_one, week_two, week_one_personal]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].calendar_ids.len(), 2);
        assert_eq!(merged[1].calendar_ids, vec!["convex"]);
    }

    #[test]
    fn folds_a_busy_block_into_the_real_event() {
        let busy = event("b", "convex-free-busy", "busy", 100, 200);
        let real = event("r", "gmail", "Interview - Riley", 100, 200);
        let merged = merge_duplicate_invites(vec![busy, real]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].shown.title, "Interview - Riley");
    }

    #[test]
    fn folds_matching_titles_without_a_shared_uid() {
        let a = with_uid(event("a", "gmail", "Team  Sync", 100, 200), "uid-a");
        let b = with_uid(event("b", "convex", "team sync", 100, 200), "uid-b");
        assert_eq!(merge_duplicate_invites(vec![a, b]).len(), 1);
    }

    #[test]
    fn keeps_two_real_events_in_one_calendar() {
        let a = event("a", "gmail", "Bins", 100, 200);
        let b = event("b", "gmail", "Bins", 100, 200);
        assert_eq!(merge_duplicate_invites(vec![a, b]).len(), 2);
    }

    #[test]
    fn keeps_different_events_at_the_same_time() {
        let a = event("a", "gmail", "Squash", 100, 200);
        let b = event("b", "convex", "Standup", 100, 200);
        assert_eq!(merge_duplicate_invites(vec![a, b]).len(), 2);
    }

    #[test]
    fn hides_an_event_only_when_every_copy_is_declined() {
        let mut declined_work = with_uid(event("w", "convex", "Offsite", 100, 200), "uid-o");
        declined_work.participation = Participation::Declined;
        let mut accepted_personal = with_uid(event("p", "gmail", "Offsite", 100, 200), "uid-o");
        accepted_personal.participation = Participation::Accepted;
        let visible = list_visible_events(vec![declined_work.clone(), accepted_personal]);
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].shown.id, "p");

        let mut declined_personal = with_uid(event("p2", "gmail", "Offsite", 100, 200), "uid-o");
        declined_personal.participation = Participation::Declined;
        assert!(list_visible_events(vec![declined_work, declined_personal]).is_empty());
    }

    #[test]
    fn does_not_fold_an_all_day_event_into_a_timed_one() {
        let mut all_day = event("a", "gmail", "Holiday", 0, 86_400);
        all_day.all_day = true;
        let timed = event("t", "convex", "Holiday", 0, 86_400);
        assert_eq!(merge_duplicate_invites(vec![all_day, timed]).len(), 2);
    }
}
