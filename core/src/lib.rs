//! Calenbear's calendar logic, free of Apple frameworks and of the UI, so it
//! can be tested on its own and moved into Threadbear later as it is.

mod layout;
mod merge;
mod model;
mod month;
mod notes;
mod upcoming;
mod week;

pub use layout::{layout_day, PlacedEvent};
pub use merge::{list_visible_events, merge_duplicate_invites};
pub use model::{CalendarEvent, CalendarInfo, CalendarKind, MergedEvent, Participation};
pub use month::{fit_row, list_month_weeks, place_in_lanes, FittedRow, RowSpan};
pub use notes::notes_to_plain_text;
pub use upcoming::{list_upcoming, UpcomingDay};
pub use week::{find_week_start, get_local_midnight, list_days, list_week_days, DaySpan};
