//! What every panel shares: whether Calenbear can read the calendars, the
//! calendars and which are hidden, events read a month at a time, and the
//! picked event. Panels ask for the dates they show; the store reads the
//! months those cover, once, and again when the calendars change.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use calenbear_core::{
    get_local_midnight, list_visible_events, merge_duplicate_invites, notes_to_text, CalendarEvent,
    CalendarInfo, EventDraft, MergedEvent, Participation,
};
use calenbear_google::ClientFileProblem;
use chrono::{Datelike, Local, Months, NaiveDate, TimeZone};
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use gpui_kit::*;

use crate::access::{transition_access, Access, AccessEvent};
use crate::editing::{transition_editing, EditSession, Editing, EditingEvent};
use crate::month_load::{transition_month, MonthLoad, MonthLoadEvent};
use crate::settings::Settings;
use crate::sign_in::{transition_sign_in, GoogleSignIn, SignInEvent};
use crate::source::{AccountProblem, AnswerOutcome, Source};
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
    /// The months each panel shows, by panel: read when a panel first shows
    /// one, and again whenever the calendars change or Google is polled.
    /// A month no panel shows any more keeps its last read, unread again.
    viewers: HashMap<EntityId, BTreeSet<MonthKey>>,
    next_generation: u64,
    picked: Option<MergedEvent>,
    google_sign_in: GoogleSignIn,
    /// Set to stop the sign-in being waited for (Cancel).
    sign_in_cancelled: Arc<AtomicBool>,
    next_sign_in_attempt: u64,
    /// Labels of the OAuth clients in google-client.json, read at launch,
    /// or why there are none.
    google_clients: Result<Vec<String>, ClientFileProblem>,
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
            viewers: HashMap::new(),
            next_generation: 0,
            picked: None,
            google_sign_in: GoogleSignIn::Idle,
            sign_in_cancelled: Arc::new(AtomicBool::new(false)),
            next_sign_in_attempt: 0,
            google_clients: crate::source::load_clients().map(|clients| {
                clients
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| c.label.unwrap_or_else(|| format!("Google {}", i + 1)))
                    .collect()
            }),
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
        if store.source.is_mac() {
            store.watch_calendar_changes(cx);
            store.poll_google(cx);
        }
        // Google accounts are read whether or not the Mac's calendars can be.
        store.read_everything(cx);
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
        let was = self.access;
        if next == was {
            return;
        }
        self.access = next;
        // The launch read comes after this; later, access turned on or off
        // changes what's read.
        let is_granted = next == Access::Granted;
        if was != Access::Checking && (was == Access::Granted) != is_granted {
            if is_granted && self.source.is_mac() {
                calenbear_eventkit::reset_store();
            }
            self.read_everything(cx);
        }
        cx.notify();
    }

    /// Reads macOS's answer again, for access changed in System Settings
    /// while Calenbear wasn't in front.
    pub fn recheck_access(&mut self, cx: &mut Context<Self>) {
        if self.source.is_mac() {
            let status = calenbear_eventkit::read_access_status();
            self.move_access(AccessEvent::StatusRead(status), cx);
        }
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
    /// an edit in another app), once per burst of changes. Called once: with
    /// no access yet, nothing changes until there is.
    fn watch_calendar_changes(&mut self, cx: &mut Context<Self>) {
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

    /// Reads the calendars, then every month a panel shows: Google's
    /// calendars have to be known before their events can be read.
    fn read_everything(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let store_access = self.access == Access::Granted;
        let task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { source.list_calendars(store_access) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // A failed read keeps the list it had; the months say why.
                if let Ok(read) = read {
                    let mut calendars = read.calendars;
                    calendars.sort_by(|a, b| (&a.account, &a.title).cmp(&(&b.account, &b.title)));
                    if this
                        .settings
                        .note_new_calendars(&calendars, &read.took_over)
                    {
                        this.settings.save();
                    }
                    this.calendars = calendars;
                }
                for month in this.list_wanted_months() {
                    this.read_month(month, cx);
                }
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
        let store_access = self.access == Access::Granted;
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { source.list_events(starts_at, ends_at, &hidden, store_access) })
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

    /// Makes sure the months covering `starts_at..ends_at` are read, for
    /// the panel `viewer`, in place of what it showed before. Panels call
    /// this whenever the dates they show change.
    pub fn want_dates(
        &mut self,
        viewer: EntityId,
        starts_at: i64,
        ends_at: i64,
        cx: &mut Context<Self>,
    ) {
        let before = self.list_wanted_months();
        let months = list_months_between(starts_at, ends_at)
            .into_iter()
            .collect();
        self.viewers.insert(viewer, months);
        for month in self.list_wanted_months().difference(&before) {
            self.read_month(*month, cx);
        }
        self.forget_unwanted_problems();
    }

    /// Whether the panel `viewer` has said what it shows (and hasn't been
    /// closed since).
    pub fn is_viewing(&self, viewer: EntityId) -> bool {
        self.viewers.contains_key(&viewer)
    }

    /// A panel closed: its months aren't read again for it.
    pub fn forget_viewer(&mut self, viewer: EntityId) {
        if self.viewers.remove(&viewer).is_some() {
            self.forget_unwanted_problems();
        }
    }

    /// Problems reading months no panel shows won't be cleared by reading
    /// them again, so they go.
    fn forget_unwanted_problems(&self) {
        if let Source::Mac(mac) = &self.source {
            let starts = self
                .list_wanted_months()
                .into_iter()
                .map(|month| find_month_bounds(month).0)
                .collect();
            mac.forget_problems_for_months_except(&starts);
        }
    }

    /// Every month some panel shows.
    fn list_wanted_months(&self) -> BTreeSet<MonthKey> {
        self.viewers.values().flatten().copied().collect()
    }

    /// The events to show between `starts_at` and `ends_at`, from shown
    /// calendars, double invites merged and fully declined ones left out.
    pub fn list_visible_between(&self, starts_at: i64, ends_at: i64) -> Vec<MergedEvent> {
        list_visible_events(self.list_copies_between(starts_at, ends_at))
    }

    /// Every copy between `starts_at` and `ends_at` on shown calendars.
    fn list_copies_between(&self, starts_at: i64, ends_at: i64) -> Vec<CalendarEvent> {
        let hidden = &self.settings.hidden_calendar_ids;
        let mut seen: HashSet<&str> = HashSet::new();
        list_months_between(starts_at, ends_at)
            .into_iter()
            .filter_map(|month| self.months.get(&month))
            .flat_map(MonthLoad::list_events)
            .filter(|e| is_between(e, starts_at, ends_at))
            .filter(|e| !hidden.contains(&e.calendar_id))
            // An event over a month's end is in both months' reads.
            .filter(|e| seen.insert(e.id.as_str()))
            .cloned()
            .collect()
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

    /// What's wrong reading each Google account.
    pub fn google_problems(&self) -> Vec<(String, AccountProblem)> {
        match &self.source {
            Source::Mac(mac) => mac.problems(),
            Source::Demo => Vec::new(),
        }
    }

    pub fn answering(&self) -> &Answering {
        &self.answering
    }

    /// Whether `event` can be answered from here: it has a copy that's an
    /// invite to you that can be answered (from Google, on your own
    /// calendar; or demo data, where answers stay in memory). Whatever the
    /// merged event says of where you stand: your own event that your other
    /// address declined is still that address's to answer again.
    pub fn can_answer(&self, event: &MergedEvent) -> bool {
        !event.answer_ids.is_empty()
    }

    /// Whether some of `event`'s answerable copies already have `choice`
    /// (lit), and whether some don't (it can be clicked).
    pub fn get_answer_state(&self, event: &MergedEvent, choice: AnswerChoice) -> AnswerState {
        let copies = self.list_answer_copies(event);
        let wanted = choice.to_participation();
        AnswerState {
            is_given: copies.iter().any(|(_, now)| *now == Some(wanted)),
            is_needed: !list_copies_needing(&copies, wanted).is_empty(),
        }
    }

    /// The answerable copies of `event`, each with its answer as read
    /// (`None` when it isn't in the months read).
    fn list_answer_copies(&self, event: &MergedEvent) -> Vec<(String, Option<Participation>)> {
        event
            .answer_ids
            .iter()
            .map(|id| (id.clone(), self.find_copy(id).map(|c| c.participation)))
            .collect()
    }

    fn list_copies_to_answer(&self, event: &MergedEvent, choice: AnswerChoice) -> Vec<String> {
        list_copies_needing(&self.list_answer_copies(event), choice.to_participation())
    }

    /// Labels of the places a Google account can be signed in from
    /// ("Personal", "Convex"), one sign-in button each, or why there are
    /// none.
    pub fn google_clients(&self) -> &Result<Vec<String>, ClientFileProblem> {
        &self.google_clients
    }

    fn move_sign_in(&mut self, event: SignInEvent, cx: &mut Context<Self>) -> bool {
        let Ok(next) = transition_sign_in(self.google_sign_in.clone(), event) else {
            return false;
        };
        self.google_sign_in = next;
        cx.notify();
        true
    }

    /// Opens Google's sign-in page in the browser, with the client of
    /// `google_clients` at `client`, suggesting `hint` as the address, and
    /// adds the account once it comes back.
    pub fn sign_in_to_google(&mut self, client: usize, hint: Option<&str>, cx: &mut Context<Self>) {
        let Source::Mac(mac) = self.source.clone() else {
            return;
        };
        if matches!(self.google_sign_in, GoogleSignIn::Waiting { .. }) {
            return;
        }
        let client = match crate::source::load_clients() {
            Ok(clients) => clients.into_iter().nth(client),
            Err(problem) => {
                let reason = format!("Google sign-in isn't set up: {problem}");
                self.move_sign_in(SignInEvent::StartFailed(reason), cx);
                return;
            }
        };
        let Some(client) = client else {
            let reason = "that client isn't in google-client.json any more".to_string();
            self.move_sign_in(SignInEvent::StartFailed(reason), cx);
            return;
        };
        let pending = match calenbear_google::start_sign_in(&client, hint) {
            Ok(pending) => pending,
            Err(reason) => {
                self.move_sign_in(SignInEvent::StartFailed(reason), cx);
                return;
            }
        };
        self.next_sign_in_attempt += 1;
        let attempt = self.next_sign_in_attempt;
        if !self.move_sign_in(SignInEvent::Started { attempt }, cx) {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sign_in_cancelled = cancelled.clone();
        cx.open_url(&pending.url);
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { pending.finish(SIGN_IN_WAIT, &cancelled) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let email = result.as_ref().ok().cloned();
                if !this.move_sign_in(SignInEvent::Finished { attempt, result }, cx) {
                    return;
                }
                if let Some(email) = email {
                    if !this.settings.google_accounts.contains(&email) {
                        this.settings.google_accounts.push(email);
                        this.settings.save();
                    }
                    mac.sign_in_accounts(&this.settings.google_accounts);
                    this.read_everything(cx);
                }
            });
        });
        self.background_tasks.push(task);
    }

    /// Signs `email` in again (its sign-in lapsed, or isn't on this Mac),
    /// with the client it signed in with before if that's known.
    pub fn sign_in_again(&mut self, email: &str, cx: &mut Context<Self>) {
        let Source::Mac(mac) = &self.source else {
            return;
        };
        let client_id = mac.find_client_id(email);
        let index = crate::source::load_clients()
            .ok()
            .and_then(|clients| {
                clients
                    .iter()
                    .position(|c| Some(&c.client_id) == client_id.as_ref())
            })
            .unwrap_or(0);
        self.sign_in_to_google(index, Some(email), cx);
    }

    /// Stops waiting for the browser.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.move_sign_in(SignInEvent::CancelClicked, cx) {
            self.sign_in_cancelled.store(true, Ordering::Relaxed);
        }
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

    /// Answers the picked invite: every copy of it that can be answered
    /// (`MergedEvent::answer_ids`), each whatever the others do. Shows the
    /// answer straight away on those copies, and puts it back on any Google
    /// refused.
    pub fn answer(&mut self, event: &MergedEvent, choice: AnswerChoice, cx: &mut Context<Self>) {
        if matches!(self.answering, Answering::Sending { .. }) {
            return;
        }
        let event_id = event.shown.id.clone();
        // Only the copies that don't have this answer yet.
        let copy_ids = self.list_copies_to_answer(event, choice);
        if copy_ids.is_empty() {
            return;
        }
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
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    match &source {
                        Source::Mac(mac) => mac.answer(&copy_ids, choice.to_google()),
                        Source::Demo => AnswerOutcome {
                            answered: copy_ids,
                            failed: Vec::new(),
                        },
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Only the copies that weren't answered go back.
                for (id, participation) in before {
                    if outcome.failed.iter().any(|(failed, _)| *failed == id) {
                        this.set_participation(&[id], participation);
                    }
                }
                this.answering = match outcome.describe_failure() {
                    Some(reason) => Answering::Failed { event_id, reason },
                    None => Answering::Idle,
                };
                if this.source.is_mac() {
                    this.read_everything(cx);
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
    /// The meeting's other copies lose a place or notes the edit cleared,
    /// or the shown copy would borrow them straight back (until the next
    /// read of a Mac copy that hasn't caught up).
    fn show_edit(&mut self, copy_id: &str, now: &EventDraft) {
        let was = self.editing.session().map(|s| s.was.clone());
        let notes_changed = was
            .as_ref()
            .is_none_or(|was| was.notes.trim_end() != now.notes.trim_end());
        let place_changed = was
            .as_ref()
            .is_none_or(|was| was.place.trim() != now.place.trim());
        let other_ids = self.list_other_copy_ids(copy_id);
        for load in self.months.values_mut() {
            load.edit_events(|event| {
                if other_ids.contains(&event.id) {
                    clear_cleared_details(event, now, place_changed, notes_changed);
                }
                if event.id != copy_id {
                    return;
                }
                event.title = now.title.trim().to_string();
                event.location = Some(now.place.trim().to_string()).filter(|p| !p.is_empty());
                event.starts_at = now.starts_at;
                event.ends_at = now.ends_at;
                // Unchanged notes keep the call details Google adds.
                if notes_changed {
                    event.notes = Some(now.notes.trim_end().to_string()).filter(|n| !n.is_empty());
                }
            });
        }
    }

    /// The ids of the other copies merged with `copy_id`, as it's shown now.
    fn list_other_copy_ids(&self, copy_id: &str) -> HashSet<String> {
        let Some(copy) = self.find_copy(copy_id) else {
            return HashSet::new();
        };
        let (starts_at, ends_at) = find_own_span(&copy);
        merge_duplicate_invites(self.list_copies_between(starts_at, ends_at))
            .into_iter()
            .find(|merged| merged.copy_ids.iter().any(|id| id == copy_id))
            .map(|merged| {
                merged
                    .copy_ids
                    .into_iter()
                    .filter(|id| id != copy_id)
                    .collect()
            })
            .unwrap_or_default()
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
        let (starts_at, ends_at) = find_own_span(&picked.shown);
        if self.is_reading_between(starts_at, ends_at) {
            return;
        }
        let id = picked.shown.id.clone();
        let copy_ids = picked.copy_ids.clone();
        // Declined ones too: one just declined stays picked, so Details can
        // say if Google wouldn't take the answer.
        let merged = merge_duplicate_invites(self.list_copies_between(starts_at, ends_at));
        if let Some(same) = find_same_event(merged, &id, &copy_ids) {
            self.picked = Some(same);
            return;
        }
        // Moved: wherever a copy of it is read now.
        let Some(moved) = copy_ids.iter().find_map(|copy_id| self.find_copy(copy_id)) else {
            self.picked = None;
            return;
        };
        let (starts_at, ends_at) = find_own_span(&moved);
        if self.is_reading_between(starts_at, ends_at) {
            return;
        }
        let merged = merge_duplicate_invites(self.list_copies_between(starts_at, ends_at));
        self.picked = find_same_event(merged, &id, &copy_ids);
    }
}

/// Of `merged`, the event shown as `id`, or else one holding any of
/// `copy_ids` (merged with another copy since).
fn find_same_event(
    mut merged: Vec<MergedEvent>,
    id: &str,
    copy_ids: &[String],
) -> Option<MergedEvent> {
    let index = merged.iter().position(|e| e.shown.id == id).or_else(|| {
        merged
            .iter()
            .position(|e| e.copy_ids.iter().any(|c| copy_ids.contains(c)))
    })?;
    Some(merged.swap_remove(index))
}

/// Whether `event` is in `[starts_at, ends_at)`: it overlaps it, or it's
/// a copy of no length that starts in it (which overlaps nothing).
fn is_between(event: &CalendarEvent, starts_at: i64, ends_at: i64) -> bool {
    event.starts_at < ends_at && (event.ends_at > starts_at || event.starts_at >= starts_at)
}

/// The span to look in for `copy`'s other copies, which all start when it
/// does: its own, at least a second long.
fn find_own_span(copy: &CalendarEvent) -> (i64, i64) {
    (copy.starts_at, copy.ends_at.max(copy.starts_at + 1))
}

/// On another copy of an edited meeting: the place and notes the edit
/// cleared (changed to nothing), cleared here too. Nothing else changes.
fn clear_cleared_details(
    event: &mut CalendarEvent,
    now: &EventDraft,
    place_changed: bool,
    notes_changed: bool,
) {
    if place_changed && now.place.trim().is_empty() {
        event.location = None;
    }
    if notes_changed && now.notes.trim().is_empty() {
        event.notes = None;
    }
}

/// How one answer stands on an invite's copies, for its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnswerState {
    /// Some copy has this answer: the button's lit.
    pub is_given: bool,
    /// Some copy doesn't: the button answers those.
    pub is_needed: bool,
}

/// The copies (id, answer as read) that don't have `wanted` yet, so an
/// answer goes only where it changes something.
fn list_copies_needing(
    copies: &[(String, Option<Participation>)],
    wanted: Participation,
) -> Vec<String> {
    copies
        .iter()
        .filter(|(_, now)| *now != Some(wanted))
        .map(|(id, _)| id.clone())
        .collect()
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

#[cfg(test)]
mod tests {
    // Not a glob: gpui_kit has a `test` of its own.
    use super::{
        clear_cleared_details, find_own_span, find_same_event, is_between, list_copies_needing,
        list_months_between, Participation,
    };
    use calenbear_core::{merge_duplicate_invites, CalendarEvent, EventDraft};
    use chrono::{Local, NaiveDate, TimeZone};

    fn copy(id: &str, starts_at: i64, ends_at: i64) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            invite_uid: Some("uid".into()),
            calendar_id: id.into(),
            title: "Review".into(),
            starts_at,
            ends_at,
            all_day: false,
            location: None,
            notes: None,
            url: None,
            participation: Participation::Accepted,
            guests: Vec::new(),
            editable: false,
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
        }
    }

    #[test]
    fn every_copy_starting_with_a_picked_or_edited_one_is_looked_at() {
        let ten = 36_000;
        // A copy of no length, picked or merged with a longer one.
        for shown in [copy("empty", ten, ten), copy("long", ten, ten + 1800)] {
            let (starts_at, ends_at) = find_own_span(&shown);
            for other in [copy("empty", ten, ten), copy("long", ten, ten + 1800)] {
                assert!(is_between(&other, starts_at, ends_at), "{}", other.id);
            }
        }
        // Nor does a copy of no length elsewhere count.
        let (starts_at, ends_at) = find_own_span(&copy("long", ten, ten + 1800));
        assert!(!is_between(
            &copy("later", ten + 1800, ten + 1800),
            starts_at,
            ends_at
        ));
        assert!(!is_between(
            &copy("before", ten - 1, ten - 1),
            starts_at,
            ends_at
        ));
    }

    #[test]
    fn a_picked_event_moved_earlier_is_found_at_its_new_time() {
        let ten = 36_000;
        let was = copy("moved", ten, ten + 1800);
        let picked = merge_duplicate_invites(vec![was.clone()]).remove(0);
        // Moved to 9:30 to 10:00: no longer in its old span...
        let now = copy("moved", ten - 1800, ten);
        let (starts_at, ends_at) = find_own_span(&was);
        assert!(!is_between(&now, starts_at, ends_at));
        // ...but in its new one, found by its copy's id.
        let (starts_at, ends_at) = find_own_span(&now);
        assert!(is_between(&now, starts_at, ends_at));
        let merged = merge_duplicate_invites(vec![now]);
        let found = find_same_event(merged, &picked.shown.id, &picked.copy_ids).unwrap();
        assert_eq!(found.shown.starts_at, ten - 1800);
    }

    #[test]
    fn an_event_at_midnight_on_the_1st_looks_only_at_its_own_month() {
        // January's read may still hold a record of it from before it
        // moved (31 Jan 11:30 pm to 12:15 am): it isn't looked at.
        let midnight = Local
            .with_ymd_and_hms(2026, 2, 1, 0, 0, 0)
            .earliest()
            .unwrap()
            .timestamp();
        let (starts_at, ends_at) = find_own_span(&copy("moved", midnight, midnight + 3600));
        assert_eq!(
            list_months_between(starts_at, ends_at),
            vec![NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()]
        );
    }

    #[test]
    fn a_cleared_place_is_cleared_on_the_other_copies_too() {
        let mut exchange = CalendarEvent {
            id: "x".into(),
            invite_uid: Some("uid".into()),
            calendar_id: "exchange".into(),
            title: "Review".into(),
            starts_at: 0,
            ends_at: 60,
            all_day: false,
            location: Some("Room 1".into()),
            notes: Some("Agenda".into()),
            url: Some("https://zoom.example/1".into()),
            participation: Participation::Accepted,
            guests: Vec::new(),
            editable: false,
            busy_only: false,
            answerable: false,
            organised_by_you: false,
            from_google: false,
        };
        let now = EventDraft {
            title: "Review".into(),
            place: " ".into(),
            notes: "Agenda".into(),
            starts_at: 0,
            ends_at: 60,
            all_day: false,
        };
        // Notes untouched: they stay.
        clear_cleared_details(&mut exchange, &now, true, false);
        assert_eq!(exchange.location, None);
        assert_eq!(exchange.notes.as_deref(), Some("Agenda"));
        // A place that was already empty wasn't cleared by the edit.
        let mut other = exchange.clone();
        other.location = Some("Room 2".into());
        clear_cleared_details(&mut other, &now, false, false);
        assert_eq!(other.location.as_deref(), Some("Room 2"));
        // Notes cleared.
        let cleared = EventDraft {
            notes: String::new(),
            ..now
        };
        clear_cleared_details(&mut other, &cleared, false, true);
        assert_eq!(other.notes, None);
        assert!(other.url.is_some(), "the link isn't part of the form");
    }

    #[test]
    fn an_answer_goes_only_to_copies_without_it() {
        let copies = [
            ("going".to_string(), Some(Participation::Accepted)),
            ("pending".to_string(), Some(Participation::Pending)),
            ("unread".to_string(), None),
        ];
        assert_eq!(
            list_copies_needing(&copies, Participation::Accepted),
            ["pending", "unread"]
        );
        assert_eq!(
            list_copies_needing(&copies, Participation::Declined).len(),
            3
        );
    }
}
