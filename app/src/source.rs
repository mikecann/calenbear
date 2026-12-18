//! Where the calendars come from: the Mac's calendar store, or made-up demo
//! data (`CALENBEAR_DEMO=1`) for screenshots and checks, so nobody but you
//! ever sees your real events, agents included.

use calenbear_core::{CalendarEvent, CalendarInfo};

use crate::demo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mac,
    Demo,
}

impl Source {
    pub fn from_env() -> Self {
        match std::env::var("CALENBEAR_DEMO").as_deref() {
            Ok("1") => Source::Demo,
            _ => Source::Mac,
        }
    }

    pub fn list_calendars(self) -> Result<Vec<CalendarInfo>, String> {
        match self {
            Source::Mac => calenbear_eventkit::list_calendars().map_err(|e| e.to_string()),
            Source::Demo => Ok(demo::list_demo_calendars()),
        }
    }

    pub fn list_events(self, starts_at: i64, ends_at: i64) -> Result<Vec<CalendarEvent>, String> {
        match self {
            Source::Mac => {
                calenbear_eventkit::list_events(starts_at, ends_at).map_err(|e| e.to_string())
            }
            Source::Demo => Ok(demo::list_demo_events(starts_at, ends_at)),
        }
    }
}
