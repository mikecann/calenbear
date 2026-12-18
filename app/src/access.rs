//! Whether Calenbear can read the calendars: one state, and every move
//! between states in one place.

use calenbear_eventkit::AccessStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Reading what macOS says, at launch.
    Checking,
    /// Never asked: the window offers to ask.
    NeedsAsking,
    /// macOS's prompt is up.
    Asking,
    Granted,
    /// Said no, or turned off; only System Settings can change it now.
    Refused,
}

#[derive(Clone, Copy, Debug)]
pub enum AccessEvent {
    StatusRead(AccessStatus),
    AskClicked,
    Answered { granted: bool },
}

/// A move the current state doesn't allow (a second click while macOS's
/// prompt is up, say). The state stays as it was.
#[derive(Debug, PartialEq, Eq)]
pub struct RefusedMove;

pub fn transition_access(state: Access, event: AccessEvent) -> Result<Access, RefusedMove> {
    match (state, event) {
        (Access::Checking, AccessEvent::StatusRead(status)) => Ok(match status {
            AccessStatus::NotAsked => Access::NeedsAsking,
            AccessStatus::Granted => Access::Granted,
            AccessStatus::Denied | AccessStatus::Restricted | AccessStatus::WriteOnly => {
                Access::Refused
            }
        }),
        (Access::NeedsAsking, AccessEvent::AskClicked) => Ok(Access::Asking),
        (Access::Asking, AccessEvent::Answered { granted }) => Ok(if granted {
            Access::Granted
        } else {
            Access::Refused
        }),
        _ => Err(RefusedMove),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_and_lands_on_the_answer() {
        let state = transition_access(
            Access::Checking,
            AccessEvent::StatusRead(AccessStatus::NotAsked),
        )
        .unwrap();
        assert_eq!(state, Access::NeedsAsking);
        let state = transition_access(state, AccessEvent::AskClicked).unwrap();
        assert_eq!(state, Access::Asking);
        assert_eq!(
            transition_access(state, AccessEvent::AskClicked),
            Err(RefusedMove)
        );
        assert_eq!(
            transition_access(state, AccessEvent::Answered { granted: true }),
            Ok(Access::Granted)
        );
        assert_eq!(
            transition_access(state, AccessEvent::Answered { granted: false }),
            Ok(Access::Refused)
        );
    }

    #[test]
    fn write_only_access_is_no_use() {
        assert_eq!(
            transition_access(
                Access::Checking,
                AccessEvent::StatusRead(AccessStatus::WriteOnly)
            ),
            Ok(Access::Refused)
        );
    }

    #[test]
    fn granted_and_refused_are_final() {
        for state in [Access::Granted, Access::Refused] {
            assert_eq!(
                transition_access(state, AccessEvent::AskClicked),
                Err(RefusedMove)
            );
            assert_eq!(
                transition_access(state, AccessEvent::Answered { granted: true }),
                Err(RefusedMove)
            );
        }
    }
}
