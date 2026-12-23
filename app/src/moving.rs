//! Moving or stretching one of your own events by hand: one state per event
//! on the go, and every move between states in one place. Nobody's emailed
//! about it without being asked for (`Moving::Asking`) first.

use crate::access::RefusedMove;

/// An event put somewhere else, or made longer or shorter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    /// The copy that's changed (`MergedEvent::editable_id`).
    pub copy_id: String,
    /// Every copy of it, all shown in the new place.
    pub copy_ids: Vec<String>,
    pub title: String,
    /// Its start and end before and after.
    pub was: (i64, i64),
    pub now: (i64, i64),
    /// Who'd get an email about it, by address: all you've said yes to when
    /// it's sent.
    pub guests: Vec<String>,
    /// One of a repeating event's: only this one moves.
    pub repeats: bool,
    pub is_undo: bool,
}

impl Move {
    /// Only its end changed.
    pub fn is_stretch(&self) -> bool {
        self.was.0 == self.now.0
    }

    /// Back where it was.
    pub fn undo(&self) -> Self {
        Self {
            was: self.now,
            now: self.was,
            is_undo: true,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moving {
    /// It has guests: shown in its new place, waiting for a yes before
    /// anything's sent.
    Asking(Move),
    /// On its way to Google: nobody'd be emailed but the guests it names,
    /// and you've said yes to those.
    Saving(Move),
    // How it ended.
    Saved(Move),
    PutBack(Move),
    Failed {
        what: Move,
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MovingEvent {
    /// "Move it".
    Confirmed,
    /// "Put it back".
    PutBack,
    /// Google's copy has guests you haven't been asked about: all of them.
    GuestsFound(Vec<String>),
    Saved(Result<(), String>),
}

impl Moving {
    /// Where a move starts: with a question, if anyone would be emailed.
    pub fn start(what: Move) -> Self {
        if what.guests.is_empty() {
            Moving::Saving(what)
        } else {
            Moving::Asking(what)
        }
    }

    pub fn what(&self) -> &Move {
        match self {
            Moving::Asking(what)
            | Moving::Saving(what)
            | Moving::Saved(what)
            | Moving::PutBack(what)
            | Moving::Failed { what, .. } => what,
        }
    }
}

pub fn transition_moving(state: Moving, event: MovingEvent) -> Result<Moving, RefusedMove> {
    match (state, event) {
        (Moving::Asking(what), MovingEvent::Confirmed) => Ok(Moving::Saving(what)),
        (Moving::Asking(what), MovingEvent::PutBack) => Ok(Moving::PutBack(what)),
        (Moving::Saving(what), MovingEvent::GuestsFound(guests)) => {
            Ok(Moving::Asking(Move { guests, ..what }))
        }
        (Moving::Saving(what), MovingEvent::Saved(Ok(()))) => Ok(Moving::Saved(what)),
        (Moving::Saving(what), MovingEvent::Saved(Err(reason))) => {
            Ok(Moving::Failed { what, reason })
        }
        _ => Err(RefusedMove),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_move(guests: &[&str]) -> Move {
        Move {
            copy_id: "a".into(),
            copy_ids: vec!["a".into(), "b".into()],
            title: "Squash".into(),
            was: (0, 3600),
            now: (900, 4500),
            guests: guests.iter().map(|g| g.to_string()).collect(),
            repeats: false,
            is_undo: false,
        }
    }

    #[test]
    fn nothing_with_guests_is_sent_without_a_yes() {
        let asking = Moving::start(create_move(&["sam@x.example"]));
        assert!(matches!(asking, Moving::Asking(_)));
        assert_eq!(
            transition_moving(asking.clone(), MovingEvent::Saved(Ok(()))),
            Err(RefusedMove)
        );
        assert!(matches!(
            transition_moving(asking.clone(), MovingEvent::Confirmed),
            Ok(Moving::Saving(_))
        ));
        assert!(matches!(
            transition_moving(asking, MovingEvent::PutBack),
            Ok(Moving::PutBack(_))
        ));
    }

    #[test]
    fn guests_you_werent_asked_about_are_asked_about() {
        let saving = Moving::start(create_move(&[]));
        assert!(matches!(saving, Moving::Saving(_)));
        let found = MovingEvent::GuestsFound(vec!["sam@x.example".into()]);
        let asking = transition_moving(saving, found).unwrap();
        assert!(matches!(&asking, Moving::Asking(what) if what.guests == ["sam@x.example"]));
        // Another was added while you were being asked.
        let saving = transition_moving(asking, MovingEvent::Confirmed).unwrap();
        let both = vec!["sam@x.example".to_string(), "alex@x.example".to_string()];
        let again = transition_moving(saving, MovingEvent::GuestsFound(both.clone())).unwrap();
        assert!(matches!(again, Moving::Asking(what) if what.guests == both));
    }

    #[test]
    fn a_move_on_its_way_cant_be_put_back_or_sent_twice() {
        let saving = Moving::start(create_move(&[]));
        for event in [MovingEvent::PutBack, MovingEvent::Confirmed] {
            assert_eq!(transition_moving(saving.clone(), event), Err(RefusedMove));
        }
        let failed = transition_moving(saving, MovingEvent::Saved(Err("offline".into())));
        assert!(matches!(failed, Ok(Moving::Failed { .. })));
    }

    #[test]
    fn undoing_a_move_asks_the_guests_question_again() {
        let undo = create_move(&["sam@x.example", "alex@x.example"]).undo();
        assert_eq!((undo.was, undo.now), ((900, 4500), (0, 3600)));
        assert!(matches!(Moving::start(undo), Moving::Asking(_)));
    }
}
