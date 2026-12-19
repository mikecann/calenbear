//! Reading one month of events from the calendars: its states, and every
//! move between them in one place. Events are read a month at a time, so
//! panels showing the same dates share one read, and panels months apart
//! don't read everything in between.

use std::rc::Rc;

use calenbear_core::CalendarEvent;

#[derive(Clone, Debug)]
pub enum MonthLoad {
    /// Being read. `stale` is the last read, shown until this one lands, so
    /// a calendar sync doesn't blank the panels.
    Reading {
        generation: u64,
        stale: Option<Rc<Vec<CalendarEvent>>>,
    },
    Ready {
        events: Rc<Vec<CalendarEvent>>,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug)]
pub enum MonthLoadEvent {
    /// A read started: the first, or again after the calendars changed.
    ReadStarted { generation: u64 },
    /// A read finished.
    ReadFinished {
        generation: u64,
        result: Result<Vec<CalendarEvent>, String>,
    },
}

/// A move the state doesn't allow: an older read finishing after a newer
/// one started, say. The state stays as it was.
#[derive(Debug, PartialEq, Eq)]
pub struct RefusedMove;

/// `state` is None for a month never read.
pub fn transition_month(
    state: Option<&MonthLoad>,
    event: MonthLoadEvent,
) -> Result<MonthLoad, RefusedMove> {
    match (state, event) {
        (None | Some(MonthLoad::Failed { .. }), MonthLoadEvent::ReadStarted { generation }) => {
            Ok(MonthLoad::Reading {
                generation,
                stale: None,
            })
        }
        (Some(MonthLoad::Ready { events }), MonthLoadEvent::ReadStarted { generation }) => {
            Ok(MonthLoad::Reading {
                generation,
                stale: Some(events.clone()),
            })
        }
        (Some(MonthLoad::Reading { stale, .. }), MonthLoadEvent::ReadStarted { generation }) => {
            Ok(MonthLoad::Reading {
                generation,
                stale: stale.clone(),
            })
        }
        (
            Some(MonthLoad::Reading {
                generation: reading,
                stale,
            }),
            MonthLoadEvent::ReadFinished { generation, result },
        ) if *reading == generation => Ok(match (result, stale) {
            (Ok(events), _) => MonthLoad::Ready {
                events: Rc::new(events),
            },
            // A read again that failed (Google out of reach for a moment)
            // keeps the last one; the sidebar says what went wrong.
            (Err(_), Some(events)) => MonthLoad::Ready {
                events: events.clone(),
            },
            (Err(message), None) => MonthLoad::Failed { message },
        }),
        _ => Err(RefusedMove),
    }
}

impl MonthLoad {
    /// The events to show now: the read, or the last one while reading again.
    pub fn list_events(&self) -> &[CalendarEvent] {
        match self {
            MonthLoad::Ready { events }
            | MonthLoad::Reading {
                stale: Some(events),
                ..
            } => events,
            MonthLoad::Reading { stale: None, .. } | MonthLoad::Failed { .. } => &[],
        }
    }

    /// Changes the events held (an answer shown before Google confirms it).
    pub fn edit_events(&mut self, mut edit: impl FnMut(&mut CalendarEvent)) {
        if let MonthLoad::Ready { events }
        | MonthLoad::Reading {
            stale: Some(events),
            ..
        } = self
        {
            for event in Rc::make_mut(events) {
                edit(event);
            }
        }
    }

    pub fn is_reading(&self) -> bool {
        matches!(self, MonthLoad::Reading { .. })
    }

    pub fn find_failure(&self) -> Option<&str> {
        match self {
            MonthLoad::Failed { message } => Some(message),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(generation: u64) -> MonthLoadEvent {
        MonthLoadEvent::ReadStarted { generation }
    }

    fn finished(generation: u64, result: Result<Vec<CalendarEvent>, String>) -> MonthLoadEvent {
        MonthLoadEvent::ReadFinished { generation, result }
    }

    #[test]
    fn a_read_lands() {
        let state = transition_month(None, read(1)).unwrap();
        assert!(state.is_reading());
        let state = transition_month(Some(&state), finished(1, Ok(Vec::new()))).unwrap();
        assert!(matches!(state, MonthLoad::Ready { .. }));
    }

    #[test]
    fn reading_again_keeps_showing_the_last_read() {
        let ready = MonthLoad::Ready {
            events: Rc::new(Vec::new()),
        };
        let state = transition_month(Some(&ready), read(2)).unwrap();
        assert!(matches!(state, MonthLoad::Reading { stale: Some(_), .. }));
    }

    #[test]
    fn an_older_read_finishing_late_is_ignored() {
        let state = transition_month(None, read(1)).unwrap();
        let state = transition_month(Some(&state), read(2)).unwrap();
        assert_eq!(
            transition_month(Some(&state), finished(1, Ok(Vec::new()))).err(),
            Some(RefusedMove)
        );
        let state = transition_month(Some(&state), finished(2, Err("no".into()))).unwrap();
        assert_eq!(state.find_failure(), Some("no"));
    }

    #[test]
    fn a_failed_read_again_keeps_the_last_read() {
        let ready = MonthLoad::Ready {
            events: Rc::new(Vec::new()),
        };
        let state = transition_month(Some(&ready), read(2)).unwrap();
        let state = transition_month(Some(&state), finished(2, Err("offline".into()))).unwrap();
        assert!(matches!(state, MonthLoad::Ready { .. }));
    }

    #[test]
    fn a_finished_read_with_nothing_reading_is_refused() {
        let ready = MonthLoad::Ready {
            events: Rc::new(Vec::new()),
        };
        assert!(transition_month(Some(&ready), finished(1, Ok(Vec::new()))).is_err());
        assert!(transition_month(None, finished(1, Ok(Vec::new()))).is_err());
    }
}
