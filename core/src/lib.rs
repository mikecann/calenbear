//! Calenbear's calendar logic, free of Apple frameworks and of the UI, so it
//! can be tested on its own and moved into Threadbear later as it is.

mod edit;
mod guests;
mod layout;
mod links;
mod merge;
mod model;
mod month;
mod notes;
mod now;
mod slot;
mod upcoming;
mod week;

pub use edit::{
    format_date, format_time, parse_date, parse_time, read_when, when_to_text, DateProblem,
    EventDraft, WhenText,
};
pub use guests::{count_guest_answers, format_guest_counts, list_guests, name_guest, GuestCounts};
pub use layout::{layout_day, PlacedEvent};
pub use links::{
    find_call_service, find_event_link, find_link_host, find_shown_link, is_call_link,
    is_web_address, CallService,
};
pub use merge::{list_visible_events, merge_duplicate_invites};
pub use model::{
    AccountKind, CalendarEvent, CalendarInfo, CalendarKind, Guest, GuestAnswer, MergedEvent,
    Participation,
};
pub use month::{
    find_finished_to_hide, fit_row, list_month_weeks, place_in_lanes, FittedRow, RowSpan,
};
pub use notes::{
    find_note_problems, list_html_tags, list_note_links, notes_to_html, notes_to_text, parse_notes,
    read_copy_link, shorten_link, NoteLine, NoteLineKind, NoteProblems, NoteSpan, COPY_ICON,
    COPY_SCHEME,
};
pub use now::{find_day_progress, find_next_up, format_starts_in};
pub use slot::{
    cover_slots, find_time, find_warmth, move_span, snap_minute, stretch_span, Swipe, SwipePhase,
    Swiped, SLOT_MINUTES, WARM_FOR,
};
pub use upcoming::{list_upcoming, UpcomingDay};
pub use week::{find_week_start, get_local_midnight, list_days, list_week_days, DaySpan};
