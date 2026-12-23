//! Reading one month of events from the calendars: its states, and every
//! move between them in one place. Events are read a month at a time, so
//! panels showing the same dates share one read, and panels months apart
//! don't read everything in between.

use std::rc::Rc;

use calenbear_core::CalendarEvent;

use crate::source::EventRead;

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
        result: Result<EventRead, String>,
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
            // A calendar that couldn't be read this time keeps what it had,
            // rather than its events vanishing; the sidebar says why.
            (Ok(read), stale) => {
                let mut events = read.events;
                if let Some(stale) = stale {
                    events.extend(
                        stale
                            .iter()
                            .filter(|e| read.unread_calendar_ids.contains(&e.calendar_id))
                            .cloned(),
                    );
                }
                MonthLoad::Ready {
                    events: Rc::new(events),
                }
            }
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

    /// Has an event read since in another month as that has it: moved, in, or
    /// out of this month (`starts_at` to `ends_at`) altogether.
    pub fn correct_event(&mut self, event: &CalendarEvent, (starts_at, ends_at): (i64, i64)) {
        self.remove_event(&event.id);
        if event.starts_at < ends_at && event.ends_at > starts_at {
            if let MonthLoad::Ready { events }
            | MonthLoad::Reading {
                stale: Some(events),
                ..
            } = self
            {
                Rc::make_mut(events).push(event.clone());
            }
        }
    }

    /// Drops an event deleted here, before the next read does.
    pub fn remove_event(&mut self, id: &str) {
        if let MonthLoad::Ready { events }
        | MonthLoad::Reading {
            stale: Some(events),
            ..
        } = self
        {
            Rc::make_mut(events).retain(|event| event.id != id);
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
        MonthLoadEvent::ReadFinished {
            generation,
            result: result.map(|events| EventRead {
                events,
                unread_calendar_ids: Default::default(),
            }),
        }
    }

    fn event(id: &str, calendar: &str) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            invite_uid: None,
            calendar_id: calendar.into(),
            title: String::new(),
            starts_at: 0,
            ends_at: 60,
            all_day: false,
            location: None,
            notes: None,
            url: None,
            participation: calenbear_core::Participation::NotInvited,
            guests: Vec::new(),
            editable: false,
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
            repeats: false,
        }
    }

    #[test]
    fn a_calendar_that_failed_keeps_its_last_events() {
        let ready = MonthLoad::Ready {
            events: Rc::new(vec![
                event("old-team", "team"),
                event("old-home", "home"),
                event("old-gone", "gone"),
            ]),
        };
        let state = transition_month(Some(&ready), read(2)).unwrap();
        let read = EventRead {
            events: vec![event("new-home", "home")],
            unread_calendar_ids: ["team".to_string()].into(),
        };
        let state = transition_month(
            Some(&state),
            MonthLoadEvent::ReadFinished {
                generation: 2,
                result: Ok(read),
            },
        )
        .unwrap();
        let mut ids: Vec<&str> = state.list_events().iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["new-home", "old-team"]);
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

    #[test]
    fn one_moved_shows_in_every_month_its_now_in_and_no_other() {
        let at = |starts_at| CalendarEvent {
            starts_at,
            ends_at: starts_at + 3600,
            ..event("a", "cal")
        };
        let mut month = MonthLoad::Ready {
            events: Rc::new(Vec::new()),
        };
        month.correct_event(&at(900), (1000, 9000));
        month.correct_event(&at(1800), (1000, 9000));
        assert_eq!(month.list_events(), [at(1800)]);
        month.correct_event(&at(9000), (1000, 9000));
        assert_eq!(month.list_events(), []);
    }
}
