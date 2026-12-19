//! What every panel shares: whether Calenbear can read the calendars, the
//! calendars and which are hidden, events read a month at a time, and the
//! picked event. Panels ask for the dates they show; the store reads the
//! months those cover, once, and again when the calendars change.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Duration;

use calenbear_core::{
    get_local_midnight, list_visible_events, notes_to_text, CalendarEvent, CalendarInfo,
    EventDraft, MergedEvent, Participation,
};
use chrono::{Datelike, Local, Months, NaiveDate, TimeZone};
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use gpui_kit::*;

use crate::access::{transition_access, Access, AccessEvent};
use crate::editing::{transition_editing, EditSession, Editing, EditingEvent};
use crate::month_load::{transition_month, MonthLoad, MonthLoadEvent};
use crate::settings::Settings;
use crate::source::Source;
use crate::theme;

/// Calendar changes come in bursts; one reload per burst.
const CHANGE_SETTLE: Duration = Duration::from_millis(300);
/// How often the panels redraw for the time passing (the now line, "in 5
/// min").
const CLOCK_TICK: Duration = Duration::from_secs(30);
/// How often Google is asked again: it doesn't say when something changes,
/// as the Mac's calendar store does.
const GOOGLE_POLL: Duration = Duration::from_secs(90);
/// How long a Google sign-in waits for the browser to come back.
const SIGN_IN_WAIT: Duration = Duration::from_secs(300);

/// Where adding a Google account is up to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoogleSignIn {
    Idle,
    /// The browser is open on Google's page.
    Waiting,
    Failed(String),
}

/// What answering an invite is up to, for the event being answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answering {
    Idle,
    Sending {
        event_id: String,
        answer: AnswerChoice,
    },
    Failed {
        event_id: String,
        reason: String,
    },
}

/// Yes, maybe or no, as the Details buttons offer them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerChoice {
    Yes,
    Maybe,
    No,
}

impl AnswerChoice {
    fn to_google(self) -> calenbear_google::Answer {
        match self {
            AnswerChoice::Yes => calenbear_google::Answer::Yes,
            AnswerChoice::Maybe => calenbear_google::Answer::Maybe,
            AnswerChoice::No => calenbear_google::Answer::No,
        }
    }

    fn to_participation(self) -> Participation {
        match self {
            AnswerChoice::Yes => Participation::Accepted,
            AnswerChoice::Maybe => Participation::Tentative,
            AnswerChoice::No => Participation::Declined,
        }
    }
}

/// A month, by its first day.
type MonthKey = NaiveDate;

/// Something a panel or the window should react to.
pub enum StoreEvent {
    /// An event was picked: the Details panel should show.
    Picked,
    /// A day was picked in the Month panel: a Week panel should show it.
    ShowWeekOf(NaiveDate),
}

pub struct CalendarStore {
    source: Source,
    access: Access,
    settings: Settings,
    calendars: Vec<CalendarInfo>,
    months: BTreeMap<MonthKey, MonthLoad>,
    /// Every month a panel has asked for, read once access is granted and
    /// again whenever the calendars change.
    wanted: BTreeSet<MonthKey>,
    next_generation: u64,
    picked: Option<MergedEvent>,
    google_sign_in: GoogleSignIn,
    /// Labels of the OAuth clients in google-client.json, read at launch.
    google_clients: Vec<String>,
    answering: Answering,
    editing: Editing,
    reads: Vec<Task<()>>,
    background_tasks: Vec<Task<()>>,
}

impl EventEmitter<StoreEvent> for CalendarStore {}

impl CalendarStore {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let settings = Settings::load();
        let source = Source::from_env(&settings.google_accounts);
        let mut store = Self {
            source: source.clone(),
            access: Access::Checking,
            settings,
            calendars: Vec::new(),
            months: BTreeMap::new(),
            wanted: BTreeSet::new(),
            next_generation: 0,
            picked: None,
            google_sign_in: GoogleSignIn::Idle,
            google_clients: crate::source::load_clients()
                .into_iter()
                .enumerate()
                .map(|(i, c)| c.label.unwrap_or_else(|| format!("Google {}", i + 1)))
                .collect(),
            answering: Answering::Idle,
            editing: Editing::Idle,
            reads: Vec::new(),
            background_tasks: Vec::new(),
        };
        let status = match source {
            Source::Mac(_) => calenbear_eventkit::read_access_status(),
            Source::Demo => calenbear_eventkit::AccessStatus::Granted,
        };
        store.move_access(AccessEvent::StatusRead(status), cx);
        store.tick_clock(cx);
        store
    }

    pub fn access(&self) -> Access {
        self.access
    }

    fn move_access(&mut self, event: AccessEvent, cx: &mut Context<Self>) {
        let Ok(next) = transition_access(self.access, event) else {
            return;
        };
        self.access = next;
        if next == Access::Granted {
            self.watch_calendar_changes(cx);
            self.poll_google(cx);
            self.read_everything(cx);
        }
        cx.notify();
    }

    pub fn ask_for_access(&mut self, cx: &mut Context<Self>) {
        if transition_access(self.access, AccessEvent::AskClicked).is_err() {
            return;
        }
        self.move_access(AccessEvent::AskClicked, cx);
        let (answer_tx, answer_rx) = oneshot::channel();
        calenbear_eventkit::request_access(move |granted| {
            let _ = answer_tx.send(granted);
        });
        let task = cx.spawn(async move |this, cx| {
            let granted = answer_rx.await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| {
                this.move_access(AccessEvent::Answered { granted }, cx)
            });
        });
        self.background_tasks.push(task);
    }

    /// Redraws every panel now and then, for the time passing.
    fn tick_clock(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CLOCK_TICK).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        self.background_tasks.push(task);
    }

    /// Reads everything again whenever the calendar store changes (a sync,
    /// an edit in another app), once per burst of changes.
    fn watch_calendar_changes(&mut self, cx: &mut Context<Self>) {
        if !self.source.is_mac() {
            return;
        }
        let (changed_tx, mut changed_rx) = mpsc::unbounded::<()>();
        calenbear_eventkit::watch_changes(move || {
            let _ = changed_tx.unbounded_send(());
        });
        let task = cx.spawn(async move |this, cx| {
            while changed_rx.next().await.is_some() {
                cx.background_executor().timer(CHANGE_SETTLE).await;
                while changed_rx.try_recv().is_ok() {}
                if this
                    .update(cx, |this, cx| this.read_everything(cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.background_tasks.push(task);
    }

    /// Reads everything again every so often while Google accounts are
    /// signed in.
    fn poll_google(&mut self, cx: &mut Context<Self>) {
        if !self.source.is_mac() {
            return;
        }
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(GOOGLE_POLL).await;
            let alive = this.update(cx, |this, cx| {
                if !this.settings.google_accounts.is_empty() {
                    this.read_everything(cx);
                }
            });
            if alive.is_err() {
                break;
            }
        });
        self.background_tasks.push(task);
    }

    fn read_everything(&mut self, cx: &mut Context<Self>) {
        self.read_calendars(cx);
        let wanted: Vec<MonthKey> = self.wanted.iter().copied().collect();
        for month in wanted {
            self.read_month(month, cx);
        }
    }

    fn read_calendars(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { source.list_calendars() })
                .await;
            let _ = this.update(cx, |this, cx| {
                // A failed read keeps the list it had; the months say why.
                let Ok(read) = read else { return };
                let mut calendars = read.calendars;
                calendars.sort_by(|a, b| (&a.account, &a.title).cmp(&(&b.account, &b.title)));
                let had_new = calendars
                    .iter()
                    .any(|c| !this.settings.seen_calendar_ids.contains(&c.id));
                if this
                    .settings
                    .note_new_calendars(&calendars, &read.took_over)
                {
                    this.settings.save();
                }
                // Months read before Google's calendars were known lack them.
                if had_new {
                    let wanted: Vec<MonthKey> = this.wanted.iter().copied().collect();
                    for month in wanted {
                        this.read_month(month, cx);
                    }
                }
                this.calendars = calendars;
                cx.notify();
            });
        });
        self.reads.push(task);
    }

    fn read_month(&mut self, month: MonthKey, cx: &mut Context<Self>) {
        self.next_generation += 1;
        let generation = self.next_generation;
        let started = transition_month(
            self.months.get(&month),
            MonthLoadEvent::ReadStarted { generation },
        );
        let Ok(state) = started else { return };
        self.months.insert(month, state);
        let (starts_at, ends_at) = find_month_bounds(month);
        let source = self.source.clone();
        let hidden = self.settings.hidden_calendar_ids.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { source.list_events(starts_at, ends_at, &hidden) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let finished = transition_month(
                    this.months.get(&month),
                    MonthLoadEvent::ReadFinished { generation, result },
                );
                if let Ok(state) = finished {
                    this.months.insert(month, state);
                    this.refresh_picked();
                    cx.notify();
                }
            });
        });
        // Finished reads drop out as new ones start.
        self.reads.retain(|t| !t.is_ready());
        self.reads.push(task);
        cx.notify();
    }

    /// Makes sure the months covering `starts_at..ends_at` are read. Panels
    /// call this whenever the dates they show change.
    pub fn want_dates(&mut self, starts_at: i64, ends_at: i64, cx: &mut Context<Self>) {
        for month in list_months_between(starts_at, ends_at) {
            if self.wanted.insert(month) && self.access == Access::Granted {
                self.read_month(month, cx);
            }
        }
    }

    /// The events to show between `starts_at` and `ends_at`, from shown
    /// calendars, double invites merged and fully declined ones left out.
    pub fn list_visible_between(&self, starts_at: i64, ends_at: i64) -> Vec<MergedEvent> {
        let hidden = &self.settings.hidden_calendar_ids;
        let mut seen: HashSet<&str> = HashSet::new();
        let copies: Vec<CalendarEvent> = list_months_between(starts_at, ends_at)
            .into_iter()
            .filter_map(|month| self.months.get(&month))
            .flat_map(MonthLoad::list_events)
            .filter(|e| e.starts_at < ends_at && e.ends_at > starts_at)
            .filter(|e| !hidden.contains(&e.calendar_id))
            // An event over a month's end is in both months' reads.
            .filter(|e| seen.insert(e.id.as_str()))
            .cloned()
            .collect();
        list_visible_events(copies)
    }

    pub fn is_reading_between(&self, starts_at: i64, ends_at: i64) -> bool {
        list_months_between(starts_at, ends_at)
            .iter()
            .any(|month| self.months.get(month).is_none_or(MonthLoad::is_reading))
    }

    pub fn find_failure_between(&self, starts_at: i64, ends_at: i64) -> Option<&str> {
        list_months_between(starts_at, ends_at)
            .iter()
            .find_map(|month| self.months.get(month)?.find_failure())
    }

    pub fn calendars(&self) -> &[CalendarInfo] {
        &self.calendars
    }

    pub fn find_calendar(&self, id: &str) -> Option<&CalendarInfo> {
        self.calendars.iter().find(|c| c.id == id)
    }

    pub fn find_color(&self, calendar_id: &str) -> u32 {
        self.find_calendar(calendar_id)
            .map_or(theme::MUTED, |c| c.color)
    }

    pub fn is_hidden(&self, calendar_id: &str) -> bool {
        self.settings.hidden_calendar_ids.contains(calendar_id)
    }

    pub fn toggle_calendar(&mut self, calendar_id: &str, cx: &mut Context<Self>) {
        let hidden = &mut self.settings.hidden_calendar_ids;
        let shown = hidden.remove(calendar_id);
        if !shown {
            hidden.insert(calendar_id.to_string());
        }
        self.settings.save();
        // Hidden Google calendars aren't read, so one turned on is read now.
        if shown && calendar_id.starts_with("google|") {
            self.read_everything(cx);
        }
        self.refresh_picked();
        cx.notify();
    }

    pub fn google_accounts(&self) -> &[String] {
        &self.settings.google_accounts
    }

    /// Whether a Google account can be added here (not on demo data).
    pub fn can_sign_in_to_google(&self) -> bool {
        self.source.is_mac()
    }

    pub fn google_sign_in(&self) -> &GoogleSignIn {
        &self.google_sign_in
    }

    /// What last went wrong reading each Google account.
    pub fn google_problems(&self) -> Vec<(String, String)> {
        match &self.source {
            Source::Mac(mac) => mac.problems(),
            Source::Demo => Vec::new(),
        }
    }

    pub fn answering(&self) -> &Answering {
        &self.answering
    }

    /// Whether `event` can be answered from here: an invite in a Google
    /// account (or demo data, where answers stay in memory).
    pub fn can_answer(&self, event: &MergedEvent) -> bool {
        event.participation != Participation::NotInvited
            && match &self.source {
                Source::Mac(_) => event.copy_ids.iter().any(|id| {
                    self.settings
                        .google_accounts
                        .iter()
                        .any(|email| calenbear_google::is_from_account(email, id))
                }),
                Source::Demo => true,
            }
    }

    /// Opens Google's sign-in page in the browser, and adds the account once
    /// it comes back.
    /// Labels of the places a Google account can be signed in from
    /// ("Personal", "Convex"), one sign-in button each.
    pub fn google_clients(&self) -> &[String] {
        &self.google_clients
    }

    pub fn sign_in_to_google(&mut self, client: usize, cx: &mut Context<Self>) {
        let Source::Mac(mac) = self.source.clone() else {
            return;
        };
        if self.google_sign_in == GoogleSignIn::Waiting {
            return;
        }
        let Some(client) = crate::source::load_clients().into_iter().nth(client) else {
            self.google_sign_in = GoogleSignIn::Failed(
                "Google sign-in isn't set up: there's no google-client.json".into(),
            );
            cx.notify();
            return;
        };
        let pending = match calenbear_google::start_sign_in(&client, None) {
            Ok(pending) => pending,
            Err(reason) => {
                self.google_sign_in = GoogleSignIn::Failed(reason);
                cx.notify();
                return;
            }
        };
        cx.open_url(&pending.url);
        self.google_sign_in = GoogleSignIn::Waiting;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { pending.finish(SIGN_IN_WAIT) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(email) => {
                        this.google_sign_in = GoogleSignIn::Idle;
                        if !this.settings.google_accounts.contains(&email) {
                            this.settings.google_accounts.push(email);
                            this.settings.save();
                        }
                        mac.sign_in_accounts(&this.settings.google_accounts);
                        this.read_everything(cx);
                    }
                    Err(reason) => this.google_sign_in = GoogleSignIn::Failed(reason),
                }
                cx.notify();
            });
        });
        self.background_tasks.push(task);
    }

    pub fn sign_out_of_google(&mut self, email: &str, cx: &mut Context<Self>) {
        let Source::Mac(mac) = self.source.clone() else {
            return;
        };
        self.settings.google_accounts.retain(|e| e != email);
        self.settings.save();
        calenbear_google::forget_account(email);
        mac.sign_in_accounts(&self.settings.google_accounts);
        self.read_everything(cx);
        cx.notify();
    }

    /// Answers the picked invite (every copy of it in a Google account).
    /// Shows the answer straight away, and puts it back if Google says no.
    pub fn answer(&mut self, event: &MergedEvent, choice: AnswerChoice, cx: &mut Context<Self>) {
        if matches!(self.answering, Answering::Sending { .. }) {
            return;
        }
        let event_id = event.shown.id.clone();
        let copy_ids = event.copy_ids.clone();
        let before: Vec<(String, Participation)> =
            self.set_participation(&copy_ids, choice.to_participation());
        self.answering = Answering::Sending {
            event_id: event_id.clone(),
            answer: choice,
        };
        self.refresh_picked();
        cx.notify();
        let source = self.source.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match &source {
                        Source::Mac(mac) => mac.answer(&copy_ids, choice.to_google()).map(|_| ()),
                        Source::Demo => Ok(()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.answering = Answering::Idle;
                        if this.source.is_mac() {
                            this.read_everything(cx);
                        }
                    }
                    Err(reason) => {
                        for (id, participation) in before {
                            this.set_participation(&[id], participation);
                        }
                        this.answering = Answering::Failed { event_id, reason };
                    }
                }
                this.refresh_picked();
                cx.notify();
            });
        });
        self.background_tasks.push(task);
    }

    /// Sets your answer on these copies in the months read, returning what
    /// each had.
    fn set_participation(
        &mut self,
        copy_ids: &[String],
        participation: Participation,
    ) -> Vec<(String, Participation)> {
        let mut before = Vec::new();
        for load in self.months.values_mut() {
            load.edit_events(|event| {
                if copy_ids.contains(&event.id) {
                    before.push((event.id.clone(), event.participation));
                    event.participation = participation;
                    for guest in event.guests.iter_mut().filter(|g| g.is_me) {
                        guest.answer = match participation {
                            Participation::Accepted => calenbear_core::GuestAnswer::Accepted,
                            Participation::Tentative => calenbear_core::GuestAnswer::Tentative,
                            Participation::Declined => calenbear_core::GuestAnswer::Declined,
                            _ => calenbear_core::GuestAnswer::Pending,
                        };
                    }
                }
            });
        }
        before.dedup_by(|a, b| a.0 == b.0);
        before
    }

    pub fn editing(&self) -> &Editing {
        &self.editing
    }

    /// Whether `event` is yours to change from here.
    pub fn can_edit(&self, event: &MergedEvent) -> bool {
        event.editable_id.is_some()
    }

    fn move_editing(&mut self, event: EditingEvent, cx: &mut Context<Self>) -> bool {
        let Ok(next) = transition_editing(self.editing.clone(), event) else {
            return false;
        };
        self.editing = next;
        cx.notify();
        true
    }

    /// Opens the edit form for `event`, read fresh from Google so the form
    /// starts from what's there now.
    pub fn start_editing(&mut self, event: &MergedEvent, cx: &mut Context<Self>) {
        let Some(copy_id) = event.editable_id.clone() else {
            return;
        };
        if !self.move_editing(
            EditingEvent::EditClicked {
                copy_id: copy_id.clone(),
            },
            cx,
        ) {
            return;
        }
        let source = self.source.clone();
        let demo_copy = self.find_copy(&copy_id);
        let task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    match &source {
                        Source::Mac(mac) => {
                            let google = mac.read_for_editing(&copy_id)?;
                            Ok(EditSession {
                                copy_id,
                                was: google.draft.clone(),
                                has_guests: google.has_guests,
                                google: Some(google),
                            })
                        }
                        Source::Demo => {
                            let copy = demo_copy.ok_or("it's gone")?;
                            Ok(EditSession {
                                copy_id,
                                was: EventDraft {
                                    title: copy.title,
                                    place: copy.location.unwrap_or_default(),
                                    notes: notes_to_text(&copy.notes.unwrap_or_default()),
                                    starts_at: copy.starts_at,
                                    ends_at: copy.ends_at,
                                    all_day: copy.all_day,
                                },
                                has_guests: copy.guests.iter().any(|g| !g.is_me),
                                google: None,
                            })
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.move_editing(EditingEvent::Read(read.map(Box::new)), cx);
            });
        });
        self.background_tasks.push(task);
    }

    pub fn close_editing(&mut self, cx: &mut Context<Self>) {
        self.move_editing(EditingEvent::Closed, cx);
    }

    /// Saves the form (`now`) to Google, emailing any guests, and shows the
    /// change straight away.
    pub fn save_edit(&mut self, now: EventDraft, cx: &mut Context<Self>) {
        let Some(session) = self.editing.session().cloned() else {
            return;
        };
        if !self.move_editing(EditingEvent::SaveClicked, cx) {
            return;
        }
        let source = self.source.clone();
        let saving = now.clone();
        let copy_id = session.copy_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move {
                    match (&source, &session.google) {
                        (Source::Mac(mac), Some(google)) => {
                            mac.save_edit(&session.copy_id, google, &saving)
                        }
                        (Source::Mac(_), None) => Err("it wasn't read from Google".into()),
                        (Source::Demo, _) => Ok(()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if saved.is_ok() {
                    this.show_edit(&copy_id, &now);
                }
                this.move_editing(EditingEvent::Saved(saved), cx);
                if this.source.is_mac() {
                    this.read_everything(cx);
                }
                this.refresh_picked();
                cx.notify();
            });
        });
        self.background_tasks.push(task);
    }

    /// The copy `copy_id` from the months read.
    fn find_copy(&self, copy_id: &str) -> Option<CalendarEvent> {
        self.months
            .values()
            .flat_map(|load| load.list_events())
            .find(|event| event.id == copy_id)
            .cloned()
    }

    /// A saved edit, shown before Google's copy is read again.
    fn show_edit(&mut self, copy_id: &str, now: &EventDraft) {
        let was = self.editing.session().map(|s| s.was.clone());
        for load in self.months.values_mut() {
            load.edit_events(|event| {
                if event.id != copy_id {
                    return;
                }
                event.title = now.title.trim().to_string();
                event.location = Some(now.place.trim().to_string()).filter(|p| !p.is_empty());
                event.starts_at = now.starts_at;
                event.ends_at = now.ends_at;
                // Unchanged notes keep the call details Google adds.
                if was
                    .as_ref()
                    .is_none_or(|was| was.notes.trim_end() != now.notes.trim_end())
                {
                    event.notes = Some(now.notes.trim_end().to_string()).filter(|n| !n.is_empty());
                }
            });
        }
    }

    pub fn picked(&self) -> Option<&MergedEvent> {
        self.picked.as_ref()
    }

    pub fn is_picked(&self, event_id: &str) -> bool {
        self.picked.as_ref().is_some_and(|p| p.shown.id == event_id)
    }

    pub fn pick(&mut self, event: Option<MergedEvent>, cx: &mut Context<Self>) {
        let picked_something = event.is_some();
        let still_editing = event.as_ref().is_some_and(|event| {
            self.editing
                .copy_id()
                .is_some_and(|id| event.copy_ids.iter().any(|c| c == id))
        });
        if !still_editing {
            self.move_editing(EditingEvent::Closed, cx);
        }
        self.picked = event;
        if picked_something {
            cx.emit(StoreEvent::Picked);
        }
        cx.notify();
    }

    pub fn show_week_of(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        cx.emit(StoreEvent::ShowWeekOf(date));
    }

    /// After a read, the picked event as it now is: changed, merged with
    /// another copy, or gone (deleted, or its calendar hidden).
    fn refresh_picked(&mut self) {
        let Some(picked) = &self.picked else { return };
        let (starts_at, ends_at) = (
            picked.shown.starts_at,
            picked.shown.ends_at.max(picked.shown.starts_at + 1),
        );
        if self.is_reading_between(starts_at, ends_at) {
            return;
        }
        let id = picked.shown.id.clone();
        let calendar_ids = picked.calendar_ids.clone();
        self.picked = self
            .list_visible_between(starts_at, ends_at)
            .into_iter()
            .find(|e| {
                e.shown.id == id || e.calendar_ids == calendar_ids && e.shown.starts_at == starts_at
            });
    }
}

/// The first of each month the dates `starts_at..ends_at` touch.
fn list_months_between(starts_at: i64, ends_at: i64) -> Vec<MonthKey> {
    let (Some(first), Some(last)) = (
        Local.timestamp_opt(starts_at, 0).earliest(),
        Local
            .timestamp_opt((ends_at - 1).max(starts_at), 0)
            .earliest(),
    ) else {
        return Vec::new();
    };
    let mut month = first.date_naive().with_day(1).unwrap_or(first.date_naive());
    let last = last.date_naive();
    let mut months = Vec::new();
    while month <= last {
        months.push(month);
        match month.checked_add_months(Months::new(1)) {
            Some(next) => month = next,
            None => break,
        }
    }
    months
}

/// A month's bounds in unix seconds, local midnight to local midnight.
fn find_month_bounds(month: MonthKey) -> (i64, i64) {
    let next = month.checked_add_months(Months::new(1)).unwrap_or(month);
    (
        get_local_midnight(month, &Local),
        get_local_midnight(next, &Local),
    )
}
