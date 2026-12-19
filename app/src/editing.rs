//! Changing one of your own events from Details: one state, and every move
//! between states in one place. The form's text lives in the Details panel;
//! this is where the edit is up to.

use calenbear_core::EventDraft;
use calenbear_google::EditableEvent;

use crate::access::RefusedMove;

/// The event being edited, as read when the form opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditSession {
    /// The copy that's changed (`MergedEvent::editable_id`).
    pub copy_id: String,
    pub was: EventDraft,
    /// Others are invited, so saving emails them.
    pub has_guests: bool,
    /// Google's copy as read, for saving safely. `None` on demo data.
    pub google: Option<EditableEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Editing {
    Idle,
    /// Reading the event fresh from Google for the form.
    Opening {
        copy_id: String,
    },
    /// The form is open.
    Open(EditSession),
    Saving(EditSession),
    /// Saving failed: the form stays open with what was typed, to try again.
    SaveFailed {
        session: EditSession,
        reason: String,
    },
    /// Reading it for the form failed.
    OpenFailed {
        copy_id: String,
        reason: String,
    },
}

#[derive(Clone, Debug)]
pub enum EditingEvent {
    EditClicked {
        copy_id: String,
    },
    Read(Result<Box<EditSession>, String>),
    SaveClicked,
    Saved(Result<(), String>),
    /// Cancel, or another event picked.
    Closed,
}

impl Editing {
    /// The copy this is about, if any.
    pub fn copy_id(&self) -> Option<&str> {
        match self {
            Editing::Idle => None,
            Editing::Opening { copy_id } | Editing::OpenFailed { copy_id, .. } => Some(copy_id),
            Editing::Open(session)
            | Editing::Saving(session)
            | Editing::SaveFailed { session, .. } => Some(&session.copy_id),
        }
    }

    /// The form's session, while the form shows.
    pub fn session(&self) -> Option<&EditSession> {
        match self {
            Editing::Open(session)
            | Editing::Saving(session)
            | Editing::SaveFailed { session, .. } => Some(session),
            _ => None,
        }
    }
}

pub fn transition_editing(state: Editing, event: EditingEvent) -> Result<Editing, RefusedMove> {
    match (state, event) {
        // Saving can't be walked away from: the change is on its way.
        (Editing::Saving(_), EditingEvent::Closed | EditingEvent::EditClicked { .. }) => {
            Err(RefusedMove)
        }
        (_, EditingEvent::EditClicked { copy_id }) => Ok(Editing::Opening { copy_id }),
        (_, EditingEvent::Closed) => Ok(Editing::Idle),
        (Editing::Opening { copy_id }, EditingEvent::Read(read)) => Ok(match read {
            Ok(session) if session.copy_id == copy_id => Editing::Open(*session),
            Ok(_) => return Err(RefusedMove),
            Err(reason) => Editing::OpenFailed { copy_id, reason },
        }),
        (
            Editing::Open(session) | Editing::SaveFailed { session, .. },
            EditingEvent::SaveClicked,
        ) => Ok(Editing::Saving(session)),
        (Editing::Saving(session), EditingEvent::Saved(saved)) => Ok(match saved {
            Ok(()) => Editing::Idle,
            Err(reason) => Editing::SaveFailed { session, reason },
        }),
        _ => Err(RefusedMove),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(copy_id: &str) -> EditSession {
        EditSession {
            copy_id: copy_id.into(),
            was: EventDraft {
                title: "Squash".into(),
                place: String::new(),
                notes: String::new(),
                starts_at: 0,
                ends_at: 3600,
                all_day: false,
            },
            has_guests: false,
            google: None,
        }
    }

    fn step(state: Editing, event: EditingEvent) -> Editing {
        transition_editing(state, event).unwrap()
    }

    #[test]
    fn opens_saves_and_closes() {
        let state = step(
            Editing::Idle,
            EditingEvent::EditClicked {
                copy_id: "a".into(),
            },
        );
        let state = step(state, EditingEvent::Read(Ok(Box::new(session("a")))));
        assert_eq!(state, Editing::Open(session("a")));
        let state = step(state, EditingEvent::SaveClicked);
        assert_eq!(state, Editing::Saving(session("a")));
        assert_eq!(step(state, EditingEvent::Saved(Ok(()))), Editing::Idle);
    }

    #[test]
    fn a_failed_save_keeps_the_form_to_try_again() {
        let state = Editing::Saving(session("a"));
        let state = step(state, EditingEvent::Saved(Err("offline".into())));
        assert_eq!(state.session(), Some(&session("a")));
        assert_eq!(
            step(state, EditingEvent::SaveClicked),
            Editing::Saving(session("a"))
        );
    }

    #[test]
    fn a_save_on_its_way_cant_be_closed_or_doubled() {
        let saving = Editing::Saving(session("a"));
        for event in [
            EditingEvent::Closed,
            EditingEvent::SaveClicked,
            EditingEvent::EditClicked {
                copy_id: "b".into(),
            },
        ] {
            assert_eq!(transition_editing(saving.clone(), event), Err(RefusedMove));
        }
    }

    #[test]
    fn a_late_read_for_another_event_is_dropped() {
        let state = Editing::Opening {
            copy_id: "b".into(),
        };
        assert_eq!(
            transition_editing(
                state.clone(),
                EditingEvent::Read(Ok(Box::new(session("a"))))
            ),
            Err(RefusedMove)
        );
        let closed = step(state, EditingEvent::Closed);
        assert_eq!(
            transition_editing(closed, EditingEvent::Read(Ok(Box::new(session("b"))))),
            Err(RefusedMove)
        );
    }
}
