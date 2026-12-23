use crate::links::{find_shown_link, is_call_link};
use crate::model::{CalendarEvent, MergedEvent, Participation};

/// Folds copies of the same occurrence held by different calendars into one
/// event, so an invite sent to both your personal and work addresses shows
/// once.
///
/// Two copies are the same occurrence when they share the invite's UID and
/// start time (the UID alone would fold every week of a repeating meeting into
/// one), or, when either UID is unknown, when they start and end together and
/// have the same title. Real copies are grouped first: a copy joins a group
/// when it's the same occurrence as a copy in it, and never when the group
/// would then hold two different known UIDs (those are different invites,
/// however alike, and one answer mustn't go to both). Free/busy shadows
/// (`CalendarEvent::busy_only`) come after, so the order calendars are read
/// in can't decide what they join (`find_shadow_group`), and a shadow never
/// links two meetings: its times say nothing about which meeting it is. A
/// shadow is never what's edited or answered, and doesn't change where you
/// stand. The copy shown takes what it lacks from the others
/// (`fill_missing_details`). Copies in the same calendar are never folded:
/// those are two real events.
///
/// The result is in start order.
pub fn merge_duplicate_invites(mut events: Vec<CalendarEvent>) -> Vec<MergedEvent> {
    events.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    let (shadows, real): (Vec<_>, Vec<_>) = events.into_iter().partition(|e| e.busy_only);
    let mut groups: Vec<Vec<CalendarEvent>> = Vec::new();
    for event in real {
        let group = groups
            .iter_mut()
            .rev()
            .take_while(|group| group[0].starts_at == event.starts_at)
            .find(|group| can_join(group, &event));
        match group {
            Some(group) => group.push(event),
            None => groups.push(vec![event]),
        }
    }
    // Those with a UID first, so where one without goes can't depend on
    // which were placed before it.
    let (named, unnamed): (Vec<_>, Vec<_>) =
        shadows.into_iter().partition(|s| s.invite_uid.is_some());
    for shadow in named.into_iter().chain(unnamed) {
        match find_shadow_group(&groups, &shadow) {
            Some(index) => groups[index].push(shadow),
            None => groups.push(vec![shadow]),
        }
    }
    groups.sort_by(|a, b| sort_key(&a[0]).cmp(&sort_key(&b[0])));
    groups.into_iter().filter_map(merge_group).collect()
}

fn sort_key(event: &CalendarEvent) -> (i64, i64, &str, &str) {
    (
        event.starts_at,
        event.ends_at,
        &event.calendar_id,
        &event.id,
    )
}

/// The events to draw: merged, with the ones every copy of which you
/// declined left out.
pub fn list_visible_events(events: Vec<CalendarEvent>) -> Vec<MergedEvent> {
    merge_duplicate_invites(events)
        .into_iter()
        .filter(|event| event.participation != Participation::Declined)
        .collect()
}

/// Whether the real copy `event` is another copy of the occurrence `group`
/// (of real copies) holds.
fn can_join(group: &[CalendarEvent], event: &CalendarEvent) -> bool {
    can_hold(group, event) && group.iter().any(|copy| is_same_occurrence(copy, event))
}

/// Whether `group` has room for `event`: no copy from its calendar, and
/// no copy of a different known invite.
fn can_hold(group: &[CalendarEvent], event: &CalendarEvent) -> bool {
    group.iter().all(|copy| {
        copy.calendar_id != event.calendar_id
            && !matches!((&copy.invite_uid, &event.invite_uid), (Some(a), Some(b)) if a != b)
    })
}

/// The group (of `groups`, real copies grouped) a shadow belongs in. One
/// with a UID goes with the copies with its UID: a real one's group, else
/// other shadows'. One without goes with a real copy that starts and ends
/// with it, else with other shadows at its times. Of several groups that
/// could take it, the one whose smallest real copy id is smallest (for a
/// group of shadows, smallest copy id), so the order calendars sort in
/// can't decide it.
fn find_shadow_group(groups: &[Vec<CalendarEvent>], shadow: &CalendarEvent) -> Option<usize> {
    let is_match = |copy: &CalendarEvent| match &shadow.invite_uid {
        Some(uid) => {
            copy.invite_uid.as_ref() == Some(uid)
                && copy.starts_at == shadow.starts_at
                && copy.all_day == shadow.all_day
        }
        None => is_same_occurrence(copy, shadow),
    };
    let find_best = |real: bool| {
        groups
            .iter()
            .enumerate()
            .filter(|(_, group)| group.iter().any(|copy| !copy.busy_only) == real)
            .filter(|(_, group)| can_hold(group, shadow))
            .filter(|(_, group)| group.iter().filter(|c| c.busy_only != real).any(is_match))
            // By its own copies, not shadows that joined it: an earlier
            // shadow mustn't steer a later one.
            .min_by_key(|(_, group)| {
                group
                    .iter()
                    .filter(|c| c.busy_only != real)
                    .map(|copy| copy.id.as_str())
                    .min()
            })
            .map(|(index, _)| index)
    };
    find_best(true).or_else(|| find_best(false))
}

fn is_same_occurrence(a: &CalendarEvent, b: &CalendarEvent) -> bool {
    if a.starts_at != b.starts_at || a.all_day != b.all_day {
        return false;
    }
    let both_uids_known = match (&a.invite_uid, &b.invite_uid) {
        (Some(uid_a), Some(uid_b)) if uid_a == uid_b => return true,
        (Some(_), Some(_)) => true,
        _ => false,
    };
    if a.ends_at != b.ends_at {
        return false;
    }
    if a.busy_only || b.busy_only {
        return true;
    }
    !both_uids_known && normalize_title(&a.title) == normalize_title(&b.title)
}

/// One occurrence's copies as one event.
fn merge_group(mut copies: Vec<CalendarEvent>) -> Option<MergedEvent> {
    // The best copy is shown (ties keep the first); the rest keep their order.
    let mut best = 0;
    for (index, copy) in copies.iter().enumerate().skip(1) {
        if is_better_copy(copy, &copies[best]) {
            best = index;
        }
    }
    let mut shown = copies.remove(best);
    copies.insert(0, shown.clone());
    for other in &copies[1..] {
        share_guest_list(&mut shown, other);
    }
    fill_missing_details(&mut shown, &copies[1..]);
    // A shadow is shown at most, never changed or answered.
    let real = || copies.iter().filter(|copy| !copy.busy_only);
    // Your own organiser's copy first, then any other copy that's yours.
    let editable: Vec<&CalendarEvent> = real().filter(|copy| copy.editable).collect();
    let editable_id = editable
        .iter()
        .find(|copy| copy.organised_by_you)
        .or(editable.first())
        .map(|copy| copy.id.clone());
    let answer_ids = real()
        .filter(|copy| copy.answerable)
        .map(|copy| copy.id.clone())
        .collect();
    let participation = find_participation(&copies)?;
    Some(MergedEvent {
        calendar_ids: copies.iter().map(|c| c.calendar_id.clone()).collect(),
        copy_ids: copies.iter().map(|c| c.id.clone()).collect(),
        editable_id,
        answer_ids,
        participation,
        shown,
    })
}

/// Where you stand on an occurrence: the best answer among the copies that
/// say (invites to you, and the organiser's copy of your own event). A copy
/// that doesn't (a free/busy shadow, a copy you're not on the guest list
/// of, a colleague's event you merely can change) can't bring back a
/// meeting you declined. Declined only when every copy that says is.
fn find_participation(copies: &[CalendarEvent]) -> Option<Participation> {
    let says = |copy: &&CalendarEvent| {
        !copy.busy_only
            && (copy.participation != Participation::NotInvited || copy.organised_by_you)
    };
    copies
        .iter()
        .filter(says)
        .map(|copy| copy.participation)
        .max()
        .or_else(|| copies.iter().map(|copy| copy.participation).max())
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

/// The shown copy's empty notes, place and link, each from the best other
/// copy that has it: Google's copy of an invite can be bare where the
/// Mac's Exchange or iCloud copy of it isn't. What it has stays. A field
/// is only borrowed when the link the event opens (`find_shown_link`)
/// stays the same, or it had none, or it had no call link and gets one:
/// a borrowed agenda page mustn't take the place of a call link. Fields
/// are borrowed in the order that link looks at them backwards (notes,
/// then place, then link), each judged by what's been borrowed so far.
fn fill_missing_details(shown: &mut CalendarEvent, others: &[CalendarEvent]) {
    let mut others: Vec<&CalendarEvent> = others.iter().collect();
    others.sort_by_key(|copy| std::cmp::Reverse(rank_copy(copy)));
    let is_empty = |field: &Option<String>| field.as_deref().is_none_or(|t| t.trim().is_empty());
    let is_call = |link: &Option<String>| link.as_deref().is_some_and(is_call_link);
    for detail in [Detail::Notes, Detail::Place, Detail::Link] {
        for other in &others {
            if !is_empty(detail.field_of(shown)) || is_empty(&detail.read(other)) {
                continue;
            }
            let before = find_shown_link(shown);
            let mut tried = shown.clone();
            detail.field_of(&mut tried).clone_from(&detail.read(other));
            let after = find_shown_link(&tried);
            if after == before || before.is_none() || (!is_call(&before) && is_call(&after)) {
                *shown = tried;
            }
        }
    }
}

/// A detail a copy can lend another.
#[derive(Clone, Copy)]
enum Detail {
    Notes,
    Place,
    Link,
}

impl Detail {
    fn read(self, event: &CalendarEvent) -> Option<String> {
        match self {
            Detail::Notes => event.notes.clone(),
            Detail::Place => event.location.clone(),
            Detail::Link => event.url.clone(),
        }
    }

    fn field_of(self, event: &mut CalendarEvent) -> &mut Option<String> {
        match self {
            Detail::Notes => &mut event.notes,
            Detail::Place => &mut event.location,
            Detail::Link => &mut event.url,
        }
    }
}

/// A real event beats a free/busy shadow; then an answered copy beats a
/// declined one; then a copy read from Google beats the Mac store's copy of
/// it, which can lag behind (an edit just saved shows at once); then more
/// detail (place, notes, link) wins. Ties keep the first copy.
fn is_better_copy(candidate: &CalendarEvent, current: &CalendarEvent) -> bool {
    rank_copy(candidate) > rank_copy(current)
}

fn rank_copy(event: &CalendarEvent) -> (bool, bool, bool, usize) {
    (
        !event.busy_only,
        event.participation != Participation::Declined,
        event.from_google,
        event.detail_score(),
    )
}

fn normalize_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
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
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
            repeats: false,
        }
    }

    fn shadow(id: &str, calendar: &str, starts_at: i64, ends_at: i64) -> CalendarEvent {
        let mut busy = event(id, calendar, "busy", starts_at, ends_at);
        busy.busy_only = true;
        busy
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
        let busy = shadow("b", "convex-free-busy", 100, 200);
        let real = with_uid(event("r", "gmail", "Interview - Riley", 100, 200), "uid-r");
        let merged = merge_duplicate_invites(vec![busy, real]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].shown.title, "Interview - Riley");
    }

    #[test]
    fn a_shadow_is_never_what_is_edited_or_answered() {
        // Sorted by calendar, the shadow comes first and starts the merge.
        let mut busy = shadow("b", "a-free-busy", 100, 200);
        busy.editable = true;
        busy.answerable = true;
        let mut real = event("r", "gmail", "Interview", 100, 200);
        real.editable = true;
        real.answerable = true;
        let merged = merge_duplicate_invites(vec![busy, real]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].editable_id.as_deref(), Some("r"));
        assert_eq!(merged[0].answer_ids, vec!["r"]);
    }

    #[test]
    fn an_untitled_event_of_your_own_is_not_a_shadow() {
        let mut untitled = event("u", "gmail", "", 100, 200);
        untitled.editable = true;
        let other = event("m", "convex", "Standup", 100, 200);
        let merged = merge_duplicate_invites(vec![untitled, other]);
        assert_eq!(merged.len(), 2);
        let standup = merged.iter().find(|m| m.shown.id == "m").unwrap();
        assert_eq!(standup.editable_id, None);
    }

    #[test]
    fn folds_matching_titles_when_a_uid_is_unknown() {
        let a = with_uid(event("a", "gmail", "Team  Sync", 100, 200), "uid-a");
        let b = event("b", "convex", "team sync", 100, 200);
        assert_eq!(merge_duplicate_invites(vec![a, b]).len(), 1);
    }

    #[test]
    fn keeps_two_invites_with_different_uids_apart() {
        // Two organisers' "Weekly sync" at the same time: one answer
        // mustn't go to both.
        let mut a = with_uid(event("a", "gmail", "Weekly sync", 100, 200), "uid-a");
        a.answerable = true;
        let mut b = with_uid(event("b", "convex", "Weekly sync", 100, 200), "uid-b");
        b.answerable = true;
        let merged = merge_duplicate_invites(vec![a, b]);
        assert_eq!(merged.len(), 2);
        assert!(merged.iter().all(|m| m.answer_ids.len() == 1));
    }

    #[test]
    fn answering_covers_every_answerable_copy() {
        let mut personal = with_uid(event("p", "gmail", "Offsite", 100, 200), "uid-o");
        personal.answerable = true;
        let mac_copy = with_uid(event("m", "icloud", "Offsite", 100, 200), "uid-o");
        let mut work = with_uid(event("w", "convex", "Offsite", 100, 200), "uid-o");
        work.answerable = true;
        let merged = merge_duplicate_invites(vec![personal, mac_copy, work]);
        assert_eq!(merged.len(), 1);
        let mut answered = merged[0].answer_ids.clone();
        answered.sort();
        assert_eq!(answered, vec!["p", "w"]);
    }

    #[test]
    fn a_copy_without_a_uid_cant_join_two_different_invites() {
        // The Mac's copy has no UID and matches both by title; the two
        // Google invites mustn't end up answered together through it.
        let mac = event("m", "a-mac", "Weekly sync", 100, 200);
        let mut first = with_uid(event("g1", "gmail", "Weekly sync", 100, 200), "uid-1");
        first.answerable = true;
        let mut second = with_uid(event("g2", "work", "Weekly sync", 100, 200), "uid-2");
        second.answerable = true;
        let merged = merge_duplicate_invites(vec![mac, first, second]);
        assert_eq!(merged.len(), 2);
        assert!(merged.iter().all(|m| m.answer_ids.len() <= 1));
    }

    #[test]
    fn a_copy_that_isnt_an_invite_to_you_cant_undo_a_decline() {
        let mut declined = with_uid(event("d", "gmail", "Offsite", 100, 200), "uid-o");
        declined.participation = Participation::Declined;
        // The same meeting seen on a shared calendar you're not listed on.
        let not_listed = with_uid(event("n", "team", "Offsite", 100, 200), "uid-o");
        let busy = shadow("b", "free-busy", 100, 200);
        let merged = merge_duplicate_invites(vec![declined, not_listed, busy]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].participation, Participation::Declined);
    }

    #[test]
    fn your_own_event_stays_however_your_other_address_answered() {
        let mut organised = with_uid(event("o", "gmail", "Dinner", 100, 200), "uid-d");
        organised.editable = true;
        organised.organised_by_you = true;
        let mut declined = with_uid(event("d", "work", "Dinner", 100, 200), "uid-d");
        declined.participation = Participation::Declined;
        declined.answerable = true;
        let merged = merge_duplicate_invites(vec![organised, declined]);
        assert_eq!(merged[0].participation, Participation::NotInvited);
        // Your work address can still change its mind.
        assert_eq!(merged[0].answer_ids, vec!["d"]);
    }

    #[test]
    fn editing_prefers_the_organisers_copy() {
        let mut other = with_uid(event("a", "a-second", "Review", 100, 200), "uid-r");
        other.editable = true;
        let mut organiser = with_uid(event("b", "b-primary", "Review", 100, 200), "uid-r");
        organiser.editable = true;
        organiser.organised_by_you = true;
        let merged = merge_duplicate_invites(vec![other, organiser]);
        assert_eq!(merged[0].editable_id.as_deref(), Some("b"));
    }

    #[test]
    fn editability_alone_cant_undo_a_decline() {
        // A colleague's event on a team calendar you can change, and your
        // own declined invite to the same meeting.
        let mut team = with_uid(event("t", "team", "Planning", 100, 200), "uid-p");
        team.editable = true;
        let mut declined = with_uid(event("d", "gmail", "Planning", 100, 200), "uid-p");
        declined.participation = Participation::Declined;
        let merged = merge_duplicate_invites(vec![team, declined]);
        assert_eq!(merged[0].participation, Participation::Declined);
    }

    #[test]
    fn googles_copy_is_shown_over_the_macs_copy_of_it() {
        // The Mac store's copy sorts first and says as much, but may be
        // from before an edit.
        let mut mac = with_uid(event("M", "0-mac", "Review", 100, 200), "uid-r");
        mac.location = Some("Room 1".into());
        let mut google = with_uid(event("g", "google", "Review", 100, 200), "uid-r");
        google.location = Some("Room 2".into());
        google.from_google = true;
        let merged = merge_duplicate_invites(vec![mac, google]);
        assert_eq!(merged[0].shown.id, "g");
    }

    #[test]
    fn a_busy_block_with_its_own_uid_is_another_event() {
        // A real "Busy" on a read-only Mac calendar, at a meeting's times.
        let busy = with_uid(shadow("b", "a-mac-read-only", 100, 200), "uid-busy");
        let meeting = with_uid(event("m", "gmail", "Review", 100, 200), "uid-m");
        assert_eq!(merge_duplicate_invites(vec![busy, meeting]).len(), 2);
        // Its UID matching the meeting's, it's the meeting's shadow.
        let busy = with_uid(shadow("b", "a-mac-read-only", 100, 200), "uid-m");
        let meeting = with_uid(event("m", "gmail", "Review", 100, 200), "uid-m");
        assert_eq!(merge_duplicate_invites(vec![busy, meeting]).len(), 1);
    }

    #[test]
    fn the_shown_copy_takes_what_it_lacks_from_the_others() {
        let mut google = with_uid(event("g", "google", "Review", 100, 200), "uid-r");
        google.from_google = true;
        google.notes = Some("Agenda".into());
        google.location = Some("  ".into());
        let mut exchange = with_uid(event("x", "0-exchange", "Review", 100, 200), "uid-r");
        exchange.location = Some("Room 1".into());
        exchange.notes = Some("Old agenda".into());
        exchange.url = Some("https://zoom.example/1".into());
        let mut icloud = with_uid(event("i", "1-icloud", "Review", 100, 200), "uid-r");
        icloud.location = Some("Room 2".into());
        // The Exchange copy has more, so it's the better one to fill from.
        icloud.url = None;
        let merged = merge_duplicate_invites(vec![exchange, icloud, google]);
        let shown = &merged[0].shown;
        assert_eq!(shown.id, "g");
        assert_eq!(shown.notes.as_deref(), Some("Agenda"), "what it has stays");
        assert_eq!(shown.location.as_deref(), Some("Room 1"));
        assert_eq!(shown.url.as_deref(), Some("https://zoom.example/1"));
    }

    /// Every order of `names` as calendar ids: each named calendar gets a
    /// prefix ("0-", "1-", ...) by its place in one ordering.
    fn list_calendar_orders<const N: usize>(names: [&str; N]) -> Vec<[String; N]> {
        fn list_orders(n: usize) -> Vec<Vec<usize>> {
            if n == 0 {
                return vec![Vec::new()];
            }
            let mut orders = Vec::new();
            for shorter in list_orders(n - 1) {
                for at in 0..=shorter.len() {
                    let mut order = shorter.clone();
                    order.insert(at, n - 1);
                    orders.push(order);
                }
            }
            orders
        }
        list_orders(N)
            .into_iter()
            .map(|order| std::array::from_fn(|i| format!("{}-{}", order[i], names[i])))
            .collect()
    }

    /// The copy ids of each group, sorted, for comparing.
    fn list_groups(merged: &[MergedEvent]) -> Vec<Vec<String>> {
        let mut groups: Vec<Vec<String>> = merged
            .iter()
            .map(|m| {
                let mut ids = m.copy_ids.clone();
                ids.sort();
                ids
            })
            .collect();
        groups.sort();
        groups
    }

    #[test]
    fn a_shadow_with_the_invites_uid_joins_it_whatever_the_order() {
        for [mac, busy, google] in list_calendar_orders(["mac", "busy", "google"]) {
            let merged = merge_duplicate_invites(vec![
                event("m", &mac, "Review", 100, 200),
                with_uid(shadow("b", &busy, 100, 200), "uid-review"),
                with_uid(event("g", &google, "Review", 100, 200), "uid-review"),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["b", "g", "m"]],
                "{mac} {busy}"
            );
        }
    }

    #[test]
    fn shadows_with_and_without_a_uid_both_join_the_invite() {
        for [plain, named, google] in list_calendar_orders(["plain", "named", "google"]) {
            let merged = merge_duplicate_invites(vec![
                shadow("p", &plain, 100, 200),
                with_uid(shadow("n", &named, 100, 200), "uid-review"),
                with_uid(event("g", &google, "Review", 100, 200), "uid-review"),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["g", "n", "p"]],
                "{plain} {named}"
            );
        }
    }

    #[test]
    fn a_busy_block_with_its_own_uid_stays_apart_whatever_the_order() {
        for [busy, mac, google] in list_calendar_orders(["busy", "mac", "google"]) {
            let merged = merge_duplicate_invites(vec![
                with_uid(shadow("b", &busy, 100, 200), "uid-busy"),
                event("m", &mac, "Review", 100, 200),
                with_uid(event("g", &google, "Review", 100, 200), "uid-review"),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["b".to_string()], vec!["g".into(), "m".into()]],
                "{busy} {mac}"
            );
        }
    }

    #[test]
    fn a_shadow_never_joins_two_meetings_together() {
        for [busy, mac, google] in list_calendar_orders(["busy", "mac", "google"]) {
            let mut standup = with_uid(event("s", &google, "Standup", 100, 200), "uid-s");
            standup.answerable = true;
            let merged = merge_duplicate_invites(vec![
                shadow("b", &busy, 100, 200),
                event("d", &mac, "Dentist", 100, 200),
                standup,
            ]);
            assert_eq!(merged.len(), 2, "{busy} {mac}");
            assert!(
                merged.iter().all(
                    |m| !(m.copy_ids.contains(&"d".into()) && m.copy_ids.contains(&"s".into()))
                ),
                "{busy} {mac}"
            );
            let dentist = merged.iter().find(|m| m.shown.id == "d").unwrap();
            assert!(dentist.answer_ids.is_empty());
        }
    }

    #[test]
    fn a_decline_hides_the_invite_with_its_mac_copy_and_shadow() {
        for [google, mac, busy] in list_calendar_orders(["google", "mac", "busy"]) {
            let mut declined = with_uid(event("g", &google, "Review", 100, 200), "uid-review");
            declined.participation = Participation::Declined;
            let events = vec![
                declined,
                event("m", &mac, "Review", 100, 200),
                with_uid(shadow("b", &busy, 100, 200), "uid-review"),
            ];
            assert_eq!(merge_duplicate_invites(events.clone()).len(), 1);
            assert!(list_visible_events(events).is_empty(), "{google} {mac}");
        }
    }

    #[test]
    fn shadows_without_a_real_copy_group_the_same_whatever_the_order() {
        for [a, b, c] in list_calendar_orders(["a", "b", "c"]) {
            let merged = merge_duplicate_invites(vec![
                with_uid(shadow("s1", &a, 100, 200), "uid-1"),
                shadow("s3", &b, 100, 300),
                with_uid(shadow("s2", &c, 100, 300), "uid-1"),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["s1", "s2", "s3"]],
                "{a} {b}"
            );
        }
    }

    #[test]
    fn a_shadow_without_a_uid_picks_its_meeting_whatever_the_order() {
        for [a, z, m] in list_calendar_orders(["a", "z", "m"]) {
            let mut accepted = with_uid(event("ia", &a, "Lunch", 100, 200), "uid-a");
            accepted.participation = Participation::Accepted;
            let mut declined = with_uid(event("ib", &z, "Review", 100, 200), "uid-b");
            declined.participation = Participation::Declined;
            let merged = merge_duplicate_invites(vec![
                accepted,
                declined,
                shadow("sm", &m, 100, 200),
                with_uid(shadow("sb", &m, 100, 200), "uid-b"),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["ia", "sm"], vec!["ib", "sb"]],
                "{a} {z} {m}"
            );
        }
    }

    #[test]
    fn a_shadow_that_joined_a_meeting_doesnt_steer_the_next_one_there() {
        // One with a UID joins the second meeting; the next, without one,
        // still goes by the meetings' own copies.
        for [one, two, m, n] in list_calendar_orders(["one", "two", "m", "n"]) {
            let merged = merge_duplicate_invites(vec![
                with_uid(event("r1", &one, "Lunch", 100, 200), "uid-1"),
                with_uid(event("r2", &two, "Review", 100, 200), "uid-2"),
                with_uid(shadow("a", &m, 100, 200), "uid-2"),
                shadow("s", &n, 100, 200),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["a", "r2"], vec!["r1", "s"]],
                "{one} {two} {m} {n}"
            );
        }
    }

    #[test]
    fn a_shadow_turned_away_from_one_meeting_doesnt_steer_the_next() {
        // The first meeting already has m's shadow (by UID), so m's other
        // shadow goes to the second; n's still goes to the first.
        for [one, two, m, n] in list_calendar_orders(["one", "two", "m", "n"]) {
            let merged = merge_duplicate_invites(vec![
                with_uid(event("r1", &one, "Lunch", 100, 200), "uid-1"),
                with_uid(event("r2", &two, "Review", 100, 200), "uid-2"),
                with_uid(shadow("x", &m, 100, 200), "uid-1"),
                shadow("b", &m, 100, 200),
                shadow("s", &n, 100, 200),
            ]);
            assert_eq!(
                list_groups(&merged),
                vec![vec!["b", "r2"], vec!["r1", "s", "x"]],
                "{one} {two} {m} {n}"
            );
        }
    }

    const MEET: &str = "https://meet.google.com/abc-defg-hij";

    #[test]
    fn a_borrowed_link_never_displaces_a_call_link_in_the_notes() {
        let mut google = with_uid(event("g", "google", "Sync", 100, 200), "uid-s");
        google.from_google = true;
        // As Google writes it: the address entity-encoded in the link.
        google.notes = Some(
            "<p><a href=\"https&#58;//meet.google.com/abc-defg-hij\">Join the call</a></p>".into(),
        );
        let mut exchange = with_uid(event("x", "0-exchange", "Sync", 100, 200), "uid-s");
        exchange.url = Some("https://example.com/agenda".into());
        let merged = merge_duplicate_invites(vec![exchange.clone(), google.clone()]);
        assert_eq!(merged[0].shown.id, "g");
        assert_eq!(merged[0].shown.url, None);
        assert_eq!(find_shown_link(&merged[0].shown).as_deref(), Some(MEET));
        // With no link of its own, it borrows one.
        google.notes = Some("Bring numbers".into());
        let merged = merge_duplicate_invites(vec![exchange, google]);
        assert_eq!(
            merged[0].shown.url.as_deref(),
            Some("https://example.com/agenda")
        );
    }

    #[test]
    fn a_borrowed_web_address_place_never_displaces_a_call_link() {
        let mut google = with_uid(event("g", "google", "Sync", 100, 200), "uid-s");
        google.from_google = true;
        google.notes = Some(format!("Join: {MEET}"));
        let mut exchange = with_uid(event("x", "0-exchange", "Sync", 100, 200), "uid-s");
        exchange.location = Some("https://example.com/room".into());
        let merged = merge_duplicate_invites(vec![exchange, google]);
        assert_eq!(merged[0].shown.location, None);
        assert_eq!(find_shown_link(&merged[0].shown).as_deref(), Some(MEET));
    }

    #[test]
    fn what_was_borrowed_counts_when_judging_the_next_borrow() {
        // A bare Google copy; one other copy has the call in its notes,
        // another an agenda page as its link.
        for [google, icloud, exchange] in list_calendar_orders(["google", "icloud", "exchange"]) {
            let mut bare = with_uid(event("g", &google, "Sync", 100, 200), "uid-s");
            bare.from_google = true;
            let mut with_call = with_uid(event("i", &icloud, "Sync", 100, 200), "uid-s");
            with_call.notes = Some(format!("Join: {MEET}"));
            let mut with_agenda = with_uid(event("x", &exchange, "Sync", 100, 200), "uid-s");
            with_agenda.url = Some("https://example.com/agenda".into());
            let merged = merge_duplicate_invites(vec![bare, with_call, with_agenda]);
            let shown = &merged[0].shown;
            assert_eq!(shown.id, "g");
            assert_eq!(shown.url, None, "{google} {icloud}");
            assert_eq!(find_shown_link(shown).as_deref(), Some(MEET));
        }
    }

    #[test]
    fn a_download_link_in_the_notes_doesnt_stop_a_call_link_being_borrowed() {
        let mut google = with_uid(event("g", "google", "Sync", 100, 200), "uid-s");
        google.from_google = true;
        google.notes = Some("Install Zoom: https://zoom.us/download".into());
        let mut exchange = with_uid(event("x", "0-exchange", "Sync", 100, 200), "uid-s");
        exchange.url = Some("https://zoom.us/j/123456789".into());
        let merged = merge_duplicate_invites(vec![exchange.clone(), google.clone()]);
        assert_eq!(
            find_shown_link(&merged[0].shown).as_deref(),
            Some("https://zoom.us/j/123456789")
        );
        // The download page in notes it borrows, the meeting from another.
        google.notes = None;
        let mut icloud = with_uid(event("i", "1-icloud", "Sync", 100, 200), "uid-s");
        icloud.notes = Some("Install Zoom: https://zoom.us/download".into());
        let merged = merge_duplicate_invites(vec![exchange, icloud, google]);
        assert_eq!(merged[0].shown.id, "g");
        assert_eq!(
            find_shown_link(&merged[0].shown).as_deref(),
            Some("https://zoom.us/j/123456789")
        );
    }

    #[test]
    fn a_place_mentioning_a_web_address_doesnt_stop_a_call_link_being_borrowed() {
        let mut google = with_uid(event("g", "google", "Sync", 100, 200), "uid-s");
        google.from_google = true;
        google.location = Some("Room 1 (https:// pending)".into());
        let mut exchange = with_uid(event("x", "0-exchange", "Sync", 100, 200), "uid-s");
        exchange.url = Some("https://us02web.zoom.us/j/1".into());
        let merged = merge_duplicate_invites(vec![exchange, google]);
        assert_eq!(
            merged[0].shown.url.as_deref(),
            Some("https://us02web.zoom.us/j/1")
        );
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
