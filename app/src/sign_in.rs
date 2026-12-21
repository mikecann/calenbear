//! Adding a Google account: one state, and every move between states in
//! one place. The browser does the signing in; this is where it's up to.

use crate::access::RefusedMove;

/// Where adding a Google account is up to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoogleSignIn {
    Idle,
    /// The browser is open on Google's page. `attempt` tells this sign-in's
    /// answer from a cancelled one's.
    Waiting {
        attempt: u64,
    },
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum SignInEvent {
    /// The browser was sent to Google's page.
    Started {
        attempt: u64,
    },
    /// It couldn't be started (no client, no port to listen on).
    StartFailed(String),
    CancelClicked,
    /// The browser came back, or the wait ran out: the address signed in,
    /// or why not.
    Finished {
        attempt: u64,
        result: Result<String, String>,
    },
}

pub fn transition_sign_in(
    state: GoogleSignIn,
    event: SignInEvent,
) -> Result<GoogleSignIn, RefusedMove> {
    match (state, event) {
        (GoogleSignIn::Idle | GoogleSignIn::Failed(_), SignInEvent::Started { attempt }) => {
            Ok(GoogleSignIn::Waiting { attempt })
        }
        (GoogleSignIn::Idle | GoogleSignIn::Failed(_), SignInEvent::StartFailed(reason)) => {
            Ok(GoogleSignIn::Failed(reason))
        }
        (GoogleSignIn::Waiting { .. }, SignInEvent::CancelClicked) => Ok(GoogleSignIn::Idle),
        (GoogleSignIn::Waiting { attempt: waiting }, SignInEvent::Finished { attempt, result })
            if waiting == attempt =>
        {
            Ok(match result {
                Ok(_) => GoogleSignIn::Idle,
                Err(reason) => GoogleSignIn::Failed(reason),
            })
        }
        // A second click while waiting, or a cancelled sign-in's late answer.
        _ => Err(RefusedMove),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(state: GoogleSignIn, event: SignInEvent) -> Result<GoogleSignIn, RefusedMove> {
        transition_sign_in(state, event)
    }

    #[test]
    fn waits_for_the_browser_and_lands_on_the_answer() {
        let waiting = step(GoogleSignIn::Idle, SignInEvent::Started { attempt: 1 }).unwrap();
        assert_eq!(waiting, GoogleSignIn::Waiting { attempt: 1 });
        assert_eq!(
            step(waiting.clone(), SignInEvent::Started { attempt: 2 }),
            Err(RefusedMove)
        );
        let done = SignInEvent::Finished {
            attempt: 1,
            result: Ok("me@x".into()),
        };
        assert_eq!(step(waiting.clone(), done), Ok(GoogleSignIn::Idle));
        let failed = SignInEvent::Finished {
            attempt: 1,
            result: Err("no".into()),
        };
        assert_eq!(step(waiting, failed), Ok(GoogleSignIn::Failed("no".into())));
    }

    #[test]
    fn a_cancelled_sign_ins_late_answer_is_dropped() {
        let waiting = GoogleSignIn::Waiting { attempt: 1 };
        let idle = step(waiting, SignInEvent::CancelClicked).unwrap();
        assert_eq!(idle, GoogleSignIn::Idle);
        let late = SignInEvent::Finished {
            attempt: 1,
            result: Err("the sign-in was cancelled".into()),
        };
        assert_eq!(step(idle.clone(), late.clone()), Err(RefusedMove));
        // Nor does it end the next one.
        let next = step(idle, SignInEvent::Started { attempt: 2 }).unwrap();
        assert_eq!(step(next, late), Err(RefusedMove));
    }
}
