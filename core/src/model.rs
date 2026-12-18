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
    /// Declined only when every copy is declined.
    pub participation: Participation,
}
