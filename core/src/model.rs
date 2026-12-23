use serde::{Deserialize, Serialize};

/// One calendar the Mac knows about, from any account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarInfo {
    /// The calendar store's id for it, stable across launches.
    pub id: String,
    pub title: String,
    /// The account it belongs to, as the Mac names it (for Google, the address).
    pub account: String,
    /// 0xRRGGBB.
    pub color: u32,
    pub kind: CalendarKind,
    /// Hidden until you turn it on: a Google calendar you've added but
    /// don't show in Google either.
    #[serde(default)]
    pub starts_hidden: bool,
    /// Google lets you change its events: a Google calendar you own or can
    /// edit. The Mac's calendars are read only.
    #[serde(default)]
    pub writable: bool,
    /// Yours: your own Google calendar, or one you own, where a change is
    /// made as you. Only events here are edited from Calenbear; on a
    /// colleague's or a team's calendar you can merely write to, an event
    /// organised from it isn't yours.
    #[serde(default)]
    pub owned: bool,
    /// For the Mac's calendars, the kind of account EventKit says it's in.
    /// `None` for Google's own and demo calendars.
    #[serde(default)]
    pub account_kind: Option<AccountKind>,
    /// For the Mac's calendars, EventKit's id for the account, so two
    /// accounts with the same name stay apart. Empty for Google's own and
    /// demo calendars.
    #[serde(default)]
    pub account_id: String,
}

/// The kind of account one of the Mac's calendars is in, as EventKit has it.
/// Google accounts added to the Mac are CalDAV, as iCloud is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountKind {
    Local,
    Exchange,
    CalDav,
    Subscribed,
    Birthdays,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalendarKind {
    Regular,
    Subscription,
    Birthdays,
}

/// Where you stand on an event, from your own entry in its guest list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Participation {
    // Ordered worst to best, so the best copy of a double invite wins.
    Declined,
    /// No guest list, or you aren't on it: your own event.
    NotInvited,
    Pending,
    Tentative,
    Accepted,
}

/// Where one guest stands on an invite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GuestAnswer {
    // In the order the guest list shows them.
    Accepted,
    Tentative,
    /// Not answered yet, or the calendar doesn't say.
    Pending,
    Declined,
}

/// One entry in an event's guest list. People and groups only: rooms and
/// equipment are left out by the calendar store reader.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    /// As the invite names them; absent when it only has an address.
    pub name: Option<String>,
    pub email: Option<String>,
    pub answer: GuestAnswer,
    /// Invited as optional.
    #[serde(default)]
    pub optional: bool,
    /// Sent the invite.
    #[serde(default)]
    pub organizer: bool,
    /// One of your own addresses.
    #[serde(default)]
    pub is_me: bool,
}

/// One copy of one occurrence of an event, as one calendar holds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    /// Unique to this copy and occurrence.
    pub id: String,
    /// The invite's iCalendar UID, shared by every copy of it and every
    /// occurrence of a repeating one.
    pub invite_uid: Option<String>,
    pub calendar_id: String,
    pub title: String,
    /// Unix seconds.
    pub starts_at: i64,
    /// Unix seconds.
    pub ends_at: i64,
    pub all_day: bool,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub url: Option<String>,
    pub participation: Participation,
    /// The guest list, empty for an event with no guests.
    #[serde(default)]
    pub guests: Vec<Guest>,
    /// Yours to change from Calenbear: the organiser's copy (or nobody's
    /// invited), on a calendar of yours (`CalendarInfo::owned`).
    #[serde(default)]
    pub editable: bool,
    /// Times only, from a calendar you can see but not change with no title
    /// on it: a free/busy share's shadow of some real event, folded into
    /// that event when the two line up.
    #[serde(default)]
    pub busy_only: bool,
    /// An invite to you that Calenbear can answer: read from Google, on
    /// your own calendar, with you on its guest list.
    #[serde(default)]
    pub answerable: bool,
    /// The organiser's own copy, and the organiser is you: read from a
    /// calendar of yours that the event was organised from.
    #[serde(default)]
    pub organised_by_you: bool,
    /// Read from Google itself rather than the Mac's calendar store, whose
    /// copy can lag behind.
    #[serde(default)]
    pub from_google: bool,
    /// One of a repeating event's occurrences (as Google says): moving it
    /// moves this one alone.
    #[serde(default)]
    pub repeats: bool,
}

impl CalendarEvent {
    /// How much a copy carries beyond its title, for picking which copy of a
    /// double invite to show.
    pub(crate) fn detail_score(&self) -> usize {
        [&self.location, &self.notes, &self.url]
            .iter()
            .filter(|field| field.as_deref().is_some_and(|text| !text.trim().is_empty()))
            .count()
    }
}

/// An event as shown: one copy, plus every calendar that had a copy of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedEvent {
    /// The copy shown: the best answered, then the one with the most detail.
    pub shown: CalendarEvent,
    /// Every calendar with a copy, the shown one first.
    pub calendar_ids: Vec<String>,
    /// Every copy's `CalendarEvent::id`, the shown one first: answering an
    /// invite sent to two of your addresses answers both.
    pub copy_ids: Vec<String>,
    /// The copy that editing changes: the organiser's copy of your own
    /// event, or else the first one that's yours to change.
    pub editable_id: Option<String>,
    /// The copies answering the invite answers (`CalendarEvent::answerable`).
    pub answer_ids: Vec<String>,
    /// Declined only when every copy is declined.
    pub participation: Participation,
}
