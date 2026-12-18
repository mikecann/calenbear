//! An event's guest list as Details shows it: who sent it first, then who's
//! coming, who might, who hasn't answered and who isn't, with a count of each.

use crate::model::{Guest, GuestAnswer};

/// How many guests gave each answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuestCounts {
    pub accepted: usize,
    pub tentative: usize,
    pub pending: usize,
    pub declined: usize,
}

impl GuestCounts {
    pub fn total(&self) -> usize {
        self.accepted + self.tentative + self.pending + self.declined
    }
}

/// The guests to show, in order: the organizer, then by answer (yes, maybe,
/// not answered, no), required before optional, then by name. Each address
/// once (a calendar can list the organizer twice), and a name that is only
/// the address again dropped.
pub fn list_guests(guests: &[Guest]) -> Vec<Guest> {
    let mut out: Vec<Guest> = Vec::new();
    for guest in guests {
        let mut guest = guest.clone();
        guest.name = guest
            .name
            .take()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .filter(|name| {
                guest
                    .email
                    .as_deref()
                    .is_none_or(|e| !e.eq_ignore_ascii_case(name))
            });
        guest.email = guest
            .email
            .take()
            .map(|email| email.trim().to_string())
            .filter(|email| !email.is_empty());
        let twin = guest.email.as_deref().and_then(|email| {
            out.iter_mut().find(|seen| {
                seen.email
                    .as_deref()
                    .is_some_and(|seen| seen.eq_ignore_ascii_case(email))
            })
        });
        match twin {
            Some(seen) => {
                seen.organizer |= guest.organizer;
                seen.is_me |= guest.is_me;
                seen.optional &= guest.optional;
                if seen.name.is_none() {
                    seen.name = guest.name;
                }
                // An answer beats none.
                if seen.answer == GuestAnswer::Pending {
                    seen.answer = guest.answer;
                }
            }
            None => out.push(guest),
        }
    }
    out.sort_by_cached_key(|guest| {
        (
            !guest.organizer,
            guest.answer,
            guest.optional,
            name_guest(guest).to_lowercase(),
        )
    });
    out
}

/// What to call a guest: their name, else their address.
pub fn name_guest(guest: &Guest) -> String {
    guest
        .name
        .clone()
        .or_else(|| guest.email.clone())
        .unwrap_or_else(|| "Unnamed guest".to_string())
}

pub fn count_guest_answers(guests: &[Guest]) -> GuestCounts {
    let mut counts = GuestCounts::default();
    for guest in guests {
        match guest.answer {
            GuestAnswer::Accepted => counts.accepted += 1,
            GuestAnswer::Tentative => counts.tentative += 1,
            GuestAnswer::Pending => counts.pending += 1,
            GuestAnswer::Declined => counts.declined += 1,
        }
    }
    counts
}

/// "6 guests · 3 yes · 1 maybe · 1 no · 1 awaiting", leaving out answers
/// nobody gave.
pub fn format_guest_counts(counts: GuestCounts) -> String {
    let total = counts.total();
    let mut parts = vec![format!(
        "{total} {}",
        if total == 1 { "guest" } else { "guests" }
    )];
    for (count, word) in [
        (counts.accepted, "yes"),
        (counts.tentative, "maybe"),
        (counts.declined, "no"),
        (counts.pending, "awaiting"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {word}"));
        }
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(name: &str, email: &str, answer: GuestAnswer) -> Guest {
        Guest {
            name: Some(name.into()).filter(|n: &String| !n.is_empty()),
            email: Some(email.into()).filter(|e: &String| !e.is_empty()),
            answer,
            optional: false,
            organizer: false,
            is_me: false,
        }
    }

    #[test]
    fn organizer_first_then_by_answer_then_name() {
        let mut boss = guest("Zoe", "zoe@x.example", GuestAnswer::Accepted);
        boss.organizer = true;
        let mut extra = guest("Amy", "amy@x.example", GuestAnswer::Accepted);
        extra.optional = true;
        let shown = list_guests(&[
            guest("bob", "bob@x.example", GuestAnswer::Declined),
            guest("Cat", "cat@x.example", GuestAnswer::Pending),
            extra,
            guest("Dan", "dan@x.example", GuestAnswer::Tentative),
            guest("ann", "ann@x.example", GuestAnswer::Accepted),
            boss,
        ]);
        let names: Vec<String> = shown.iter().map(name_guest).collect();
        assert_eq!(names, ["Zoe", "ann", "Amy", "Dan", "Cat", "bob"]);
    }

    #[test]
    fn one_entry_per_address_keeping_the_organizer_and_the_answer() {
        let mut organizer = guest("", "Sam@X.example", GuestAnswer::Pending);
        organizer.organizer = true;
        let shown = list_guests(&[
            organizer,
            guest("Sam Rivera", "sam@x.example", GuestAnswer::Accepted),
        ]);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].organizer);
        assert_eq!(shown[0].answer, GuestAnswer::Accepted);
        assert_eq!(name_guest(&shown[0]), "Sam Rivera");
    }

    #[test]
    fn a_name_that_is_the_address_is_dropped() {
        let shown = list_guests(&[guest(
            " ann@x.example ",
            "ann@x.example",
            GuestAnswer::Accepted,
        )]);
        assert_eq!(shown[0].name, None);
        assert_eq!(name_guest(&shown[0]), "ann@x.example");
        let nameless = list_guests(&[guest("", "", GuestAnswer::Pending)]);
        assert_eq!(name_guest(&nameless[0]), "Unnamed guest");
    }

    #[test]
    fn counts_leave_out_answers_nobody_gave() {
        let guests = [
            guest("a", "a@x", GuestAnswer::Accepted),
            guest("b", "b@x", GuestAnswer::Accepted),
            guest("c", "c@x", GuestAnswer::Pending),
        ];
        assert_eq!(
            format_guest_counts(count_guest_answers(&guests)),
            "3 guests · 2 yes · 1 awaiting"
        );
        assert_eq!(
            format_guest_counts(count_guest_answers(&guests[..1])),
            "1 guest · 1 yes"
        );
    }
}
