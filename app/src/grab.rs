//! What the pointer has hold of in a Week, from press to release: one
//! state, and every move between states in one place. Where things land is
//! `calenbear_core`'s (`move_span` and friends); saving is the store's.

use calenbear_core::{cover_slots, move_span, stretch_span};
use chrono::Local;

/// Pixels the pointer moves before a press is a drag, so a click with a
/// shaky hand is still a click.
const SLOP: f32 = 5.;

/// Where the pointer is: in the window, and in the week (the day from 0,
/// and minutes from midnight).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hand {
    pub x: f32,
    pub y: f32,
    pub day: i64,
    pub minute: f64,
}

/// What was pressed.
#[derive(Clone, Debug, PartialEq)]
pub enum Pressed<K> {
    Event(K),
    /// The bottom edge of one that can be stretched.
    EventEnd(K),
    /// Empty time.
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Grab<K> {
    Idle,
    /// Pressed, and not moved far enough to be a drag.
    Pressed {
        what: Pressed<K>,
        from: Hand,
    },
    /// Carrying an event.
    Moving {
        key: K,
        from: Hand,
        to: Hand,
    },
    /// Pulling its end.
    Stretching {
        key: K,
        from: Hand,
        to: Hand,
    },
    /// Pulling at one that won't come.
    Tugging {
        key: K,
        from: Hand,
        to: Hand,
    },
    /// Covering empty time, for a new event.
    Covering {
        from: Hand,
        to: Hand,
    },
}

/// What letting go does.
#[derive(Clone, Debug, PartialEq)]
pub enum Dropped<K> {
    Nothing,
    Clicked(K),
    ClickedEmpty,
    /// Moved or stretched to where the hand is.
    Changed(K),
    /// Empty time to put a new event on: the day, and from and to minutes.
    Covered {
        day: i64,
        from: i64,
        to: i64,
    },
}

fn is_far(from: Hand, to: Hand) -> bool {
    (to.x - from.x).hypot(to.y - from.y) >= SLOP
}

impl<K: Clone + PartialEq> Grab<K> {
    pub fn is_idle(&self) -> bool {
        matches!(self, Grab::Idle)
    }

    /// Whether something's being dragged, not just pressed.
    pub fn is_dragging(&self) -> bool {
        !matches!(self, Grab::Idle | Grab::Pressed { .. })
    }

    /// Whether `hand` is far enough from where it pressed to be a drag.
    pub fn has_moved(&self, hand: Hand) -> bool {
        match self {
            Grab::Idle => false,
            Grab::Pressed { from, .. } => is_far(*from, hand),
            _ => true,
        }
    }

    /// Takes hold, if nothing has been already: an event's edge is pressed
    /// before the event under it, and that before the empty time behind.
    pub fn press(&mut self, what: Pressed<K>, at: Hand) {
        if self.is_idle() {
            *self = Grab::Pressed { what, from: at };
        }
    }

    /// The hand moves. `is_fixed` says whether an event won't come along.
    /// Whether that began a drag.
    pub fn follow(&mut self, hand: Hand, is_fixed: impl Fn(&K) -> bool) -> bool {
        let (what, from) = match self {
            Grab::Idle => return false,
            Grab::Moving { to, .. }
            | Grab::Stretching { to, .. }
            | Grab::Tugging { to, .. }
            | Grab::Covering { to, .. } => {
                *to = hand;
                return false;
            }
            Grab::Pressed { what, from } => (what.clone(), *from),
        };
        if !is_far(from, hand) {
            return false;
        }
        *self = match what {
            Pressed::Event(key) | Pressed::EventEnd(key) if is_fixed(&key) => Grab::Tugging {
                key,
                from,
                to: hand,
            },
            Pressed::Event(key) => Grab::Moving {
                key,
                from,
                to: hand,
            },
            Pressed::EventEnd(key) => Grab::Stretching {
                key,
                from,
                to: hand,
            },
            Pressed::Empty => Grab::Covering { from, to: hand },
        };
        true
    }

    pub fn release(&mut self) -> Dropped<K> {
        match std::mem::replace(self, Grab::Idle) {
            Grab::Idle | Grab::Tugging { .. } => Dropped::Nothing,
            Grab::Pressed { what, .. } => match what {
                Pressed::Event(key) | Pressed::EventEnd(key) => Dropped::Clicked(key),
                Pressed::Empty => Dropped::ClickedEmpty,
            },
            Grab::Moving { key, .. } | Grab::Stretching { key, .. } => Dropped::Changed(key),
            Grab::Covering { from, to } => {
                let (first, last) = cover_slots(from.minute, to.minute);
                Dropped::Covered {
                    day: from.day,
                    from: first,
                    to: last,
                }
            }
        }
    }

    /// Lets go without doing anything (Escape). Whether there was a drag.
    pub fn cancel(&mut self) -> bool {
        let was_dragging = self.is_dragging();
        *self = Grab::Idle;
        was_dragging
    }

    /// The event in the hand, moved or stretched.
    pub fn held(&self) -> Option<&K> {
        match self {
            Grab::Moving { key, .. } | Grab::Stretching { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Where the event in the hand would land, from `span`, its start and
    /// end. `None` when that's where it is.
    pub fn find_landing(&self, span: (i64, i64)) -> Option<(i64, i64)> {
        match self {
            Grab::Moving { from, to, .. } => {
                move_span(span, to.day - from.day, to.minute - from.minute, &Local)
            }
            Grab::Stretching { from, to, .. } => {
                stretch_span(span, to.minute - from.minute, &Local)
            }
            _ => None,
        }
    }

    /// How far one that won't come has been pulled at, in pixels.
    pub fn find_tug(&self) -> Option<(&K, f32, f32)> {
        match self {
            Grab::Tugging { key, from, to } => Some((key, to.x - from.x, to.y - from.y)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(x: f32, y: f32) -> Hand {
        Hand {
            x,
            y,
            day: (x / 100.) as i64,
            minute: f64::from(y),
        }
    }

    fn press(what: Pressed<&'static str>) -> Grab<&'static str> {
        let mut grab = Grab::Idle;
        grab.press(what, hand(150., 600.));
        grab
    }

    #[test]
    fn a_shaky_click_is_a_click() {
        let mut grab = press(Pressed::Event("a"));
        assert!(!grab.follow(hand(152., 603.), |_| false));
        assert_eq!(grab.release(), Dropped::Clicked("a"));
        assert!(grab.is_idle());
        let mut empty = press(Pressed::Empty);
        assert_eq!(empty.release(), Dropped::ClickedEmpty);
    }

    #[test]
    fn the_first_thing_pressed_keeps_hold() {
        let mut grab = press(Pressed::EventEnd("a"));
        grab.press(Pressed::Event("a"), hand(150., 600.));
        grab.press(Pressed::Empty, hand(150., 600.));
        assert!(grab.follow(hand(150., 640.), |_| false));
        assert!(matches!(grab, Grab::Stretching { key: "a", .. }));
    }

    #[test]
    fn a_dragged_event_is_dropped_and_one_that_wont_come_isnt() {
        let mut grab = press(Pressed::Event("a"));
        assert!(grab.follow(hand(250., 640.), |_| false));
        assert_eq!(grab.held(), Some(&"a"));
        assert_eq!(grab.release(), Dropped::Changed("a"));
        let mut fixed = press(Pressed::Event("b"));
        fixed.follow(hand(250., 640.), |_| true);
        assert_eq!(fixed.held(), None);
        assert_eq!(fixed.find_tug(), Some((&"b", 100., 40.)));
        assert_eq!(fixed.release(), Dropped::Nothing);
    }

    #[test]
    fn covering_empty_time_stays_on_the_day_it_began() {
        let mut grab = press(Pressed::Empty);
        grab.follow(hand(350., 655.), |_| false);
        assert_eq!(
            grab.release(),
            Dropped::Covered {
                day: 1,
                from: 600,
                to: 660
            }
        );
    }

    #[test]
    fn escape_drops_it_where_it_was() {
        let mut grab = press(Pressed::Event("a"));
        assert!(!grab.clone().cancel());
        grab.follow(hand(250., 640.), |_| false);
        assert!(grab.cancel());
        assert_eq!(grab.release(), Dropped::Nothing);
    }
}
