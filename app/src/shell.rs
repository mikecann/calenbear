//! The window: the calendars down the left, and the panels (Week, Month,
//! Upcoming, Details) in a dock beside them, arranged however you drag them
//! and remembered between launches.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use calenbear_core::CalendarInfo;
use calenbear_google::ClientFileProblem;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use threadbear_dock::{
    DockContent, DockDrop, DockEdge, DockGroup, DockLayout, DockMenuItem, DockModel, DockNode,
    DockOptions, DockSplit, DockView, SplitAxis,
};

use crate::access::Access;
use crate::panels::{PanelKind, PanelView};
use crate::settings::find_settings_folder;
use crate::sign_in::GoogleSignIn;
use crate::source::{client_file_path, AccountProblem};
use crate::store::{CalendarStore, StoreEvent};
use crate::theme::{self, solid};

actions!(
    calenbear,
    [PreviousPeriod, NextPeriod, GoToToday, ClearPick]
);

const SIDEBAR_WIDTH: f32 = 232.;
/// The strip under the traffic lights, which moves the window.
const GRIP_HEIGHT: f32 = 52.;
const DOCK_BAR_HEIGHT: f32 = 34.;

/// The panel views, by panel id, made the first time the dock draws each.
type PanelViews = Rc<RefCell<HashMap<String, PanelView>>>;

pub struct Shell {
    store: Entity<CalendarStore>,
    model: Entity<DockModel>,
    dock: Entity<DockView>,
    panels: PanelViews,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.new(CalendarStore::new);
        let model = cx.new(|_| {
            let mut model = DockModel::new(load_layout().unwrap_or_else(create_starting_layout));
            model.on_change(|layout, _| save_layout(layout));
            model
        });
        let panels: PanelViews = Rc::default();
        let content = Rc::new(CalenbearPanels {
            store: store.clone(),
            model: model.clone(),
            panels: panels.clone(),
        });
        let options = DockOptions {
            header_height: DOCK_BAR_HEIGHT,
            // The traffic lights are over the sidebar, not a panel.
            traffic_lights: 0.,
            // The bars are the window's top edge: a plain drag there moves
            // the window and a double-click zooms it, as a title bar's
            // would; holding a moment first picks the panel up.
            bars_move_window: true,
            // Dragging over the calendar shouldn't pick a panel up.
            background_moves_panel: false,
            accent: Some(solid(theme::ACCENT).into()),
            ..DockOptions::default()
        };
        let dock = cx.new(|cx| DockView::new(model.clone(), content, options, cx));
        let store_events = cx.subscribe(&store, |this, _, event: &StoreEvent, cx| match event {
            StoreEvent::Picked => this.show_details(cx),
            StoreEvent::ShowWeekOf(date) => this.show_week_of(*date, cx),
        });
        let store_changed = cx.observe(&store, |_, _, cx| cx.notify());
        // Calendar access may have been turned on in System Settings while
        // Calenbear was behind it.
        let activated = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.store.update(cx, |store, cx| store.recheck_access(cx));
            }
        });
        let layout_changed = cx.observe(&model, |this, _, cx| this.forget_closed_panels(cx));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            store,
            model,
            dock,
            panels,
            focus,
            _subscriptions: vec![store_events, store_changed, activated, layout_changed],
        }
    }

    fn list_open_panels(&self, cx: &App) -> Vec<String> {
        self.model.read(cx).layout().panels()
    }

    /// Panels closed in the dock stop asking for their months to be read.
    /// A view is kept, so one opened again (or only moved) picks up where
    /// it was and asks again when it next draws.
    fn forget_closed_panels(&mut self, cx: &mut Context<Self>) {
        let open = self.list_open_panels(cx);
        let closed: Vec<EntityId> = self
            .panels
            .borrow()
            .iter()
            .filter(|(id, _)| !open.contains(id))
            .map(|(_, view)| view.entity_id())
            .collect();
        if closed.is_empty() {
            return;
        }
        self.store.update(cx, |store, _| {
            for viewer in closed {
                store.forget_viewer(viewer);
            }
        });
    }

    /// Opens another panel of a kind, from the View menu.
    pub fn add_panel(&mut self, kind: PanelKind, cx: &mut Context<Self>) {
        open_new_panel(&self.model, kind, None, cx);
    }

    pub fn reset_layout(&mut self, cx: &mut Context<Self>) {
        self.model.update(cx, |model, cx| {
            model.set_layout(create_starting_layout(), cx)
        });
    }

    /// Brings the Details panel up for an event just picked.
    fn show_details(&mut self, cx: &mut Context<Self>) {
        let model = self.model.read(cx);
        if model.is_showing("details") {
            return;
        }
        let layout = model.layout();
        let drop = if layout.contains("details") {
            None
        } else {
            let under_upcoming = layout
                .panels()
                .iter()
                .filter(|p| PanelKind::find_for_panel(p) == Some(PanelKind::Upcoming))
                .find_map(|p| layout.group_containing(p))
                .map(|group| DockDrop::edge(group.id, DockEdge::Bottom));
            Some(under_upcoming.unwrap_or(DockDrop::window(DockEdge::Right)))
        };
        self.model.update(cx, |model, cx| match drop {
            None => model.select("details", cx),
            Some(drop) => model.open("details", drop, cx),
        });
    }

    /// A day picked in the Month panel: the Week panel last used shows its
    /// week, opened if there's none.
    fn show_week_of(&mut self, date: chrono::NaiveDate, cx: &mut Context<Self>) {
        let open = self.list_open_panels(cx);
        let week = open
            .iter()
            .find(|p| PanelKind::find_for_panel(p) == Some(PanelKind::Week))
            .cloned();
        let id = match week {
            Some(id) => {
                self.model.update(cx, |model, cx| model.select(&id, cx));
                id
            }
            None => {
                let id = PanelKind::Week.create_panel_id(&open);
                self.model.update(cx, |model, cx| {
                    model.open(&id, DockDrop::window(DockEdge::Left), cx)
                });
                id
            }
        };
        let view = find_or_create_panel(&self.panels, &self.store, &id, cx);
        if let Some(PanelView::Week(week)) = view {
            week.update(cx, |week, cx| week.show_week_of(date, cx));
        }
    }

    /// The panel the arrow keys move: the one with the keyboard focus, or
    /// else the first Week open.
    fn find_key_panel(&self, window: &Window, cx: &App) -> Option<PanelView> {
        let open = self.list_open_panels(cx);
        let panels = self.panels.borrow();
        let focused = open.iter().find_map(|id| {
            let view = panels.get(id)?;
            view.focus_handle(cx)
                .contains_focused(window, cx)
                .then(|| view.clone())
        });
        focused.or_else(|| {
            open.iter()
                .filter(|p| PanelKind::find_for_panel(p) == Some(PanelKind::Week))
                .find_map(|id| panels.get(id).cloned())
        })
    }

    fn step_key_panel(&mut self, step: i32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = self.find_key_panel(window, cx) {
            view.step(step, cx);
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let access = store.access();
        // Google accounts don't need the Mac's calendars: with one signed
        // in, the panels show, and missing access is a strip along the top.
        let has_google = !store.google_accounts().is_empty();
        let main = if access == Access::Granted {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.dock.clone())
                .into_any_element()
        } else if has_google && access != Access::Checking {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(self.render_access_strip(access))
                .child(div().flex_1().min_h_0().child(self.dock.clone()))
                .into_any_element()
        } else {
            self.render_access_gate(access).into_any_element()
        };
        div()
            .id("calenbear")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &PreviousPeriod, window, cx| {
                this.step_key_panel(-1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextPeriod, window, cx| this.step_key_panel(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &GoToToday, window, cx| this.step_key_panel(0, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ClearPick, _, cx| {
                this.store.update(cx, |store, cx| store.pick(None, cx));
            }))
            .flex()
            .flex_row()
            .size_full()
            .bg(solid(theme::WINDOW))
            .text_color(solid(theme::TEXT))
            .text_sm()
            .child(self.render_sidebar(cx))
            .child(main)
    }
}

// The sidebar: every calendar by account, each a tick to show or hide it.
// Opening more panels is in the View menu and a tab's right-click menu.
impl Shell {
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let calendars: Vec<CalendarInfo> = store.calendars().to_vec();
        let google_accounts: Vec<String> = store.google_accounts().to_vec();
        let mut by_account: BTreeMap<&str, Vec<&CalendarInfo>> = BTreeMap::new();
        // A Google account with no calendars read (its sign-in lapsed)
        // still shows, to say so and sign in again.
        for email in &google_accounts {
            if !calendars
                .iter()
                .any(|c| c.account.eq_ignore_ascii_case(email))
            {
                by_account.entry(email.as_str()).or_default();
            }
        }
        for calendar in &calendars {
            by_account
                .entry(calendar.account.as_str())
                .or_default()
                .push(calendar);
        }
        let can_sign_in = store.can_sign_in_to_google();
        let problems = store.google_problems();
        let groups: Vec<AnyElement> = by_account
            .into_iter()
            .map(|(account, calendars)| {
                let is_google = google_accounts
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case(account));
                let problem = problems
                    .iter()
                    .find(|(email, _)| email.eq_ignore_ascii_case(account))
                    .map(|(_, problem)| problem.clone());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .mb(px(14.))
                    .child(self.render_account_heading(account, is_google))
                    .children(problem.map(|problem| self.render_problem(account, problem)))
                    .children(
                        calendars
                            .into_iter()
                            .map(|calendar| self.render_calendar_row(calendar, cx)),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(solid(theme::SIDEBAR))
            .border_r_1()
            .border_color(solid(theme::LINE))
            .child(
                div()
                    .id("sidebar-grip")
                    .h(px(GRIP_HEIGHT))
                    .flex_none()
                    .on_mouse_down(MouseButton::Left, move_or_zoom_window),
            )
            .child(
                div()
                    .id("sidebar")
                    .flex_1()
                    .min_h_0()
                    .px(px(10.))
                    .overflow_y_scroll()
                    .children(groups)
                    .when(can_sign_in, |list| {
                        list.child(self.render_google_sign_in(cx))
                    }),
            )
    }

    /// An account's name over its calendars; a Google account read from
    /// Google says so, with a way to sign out on hover.
    fn render_account_heading(&self, account: &str, is_google: bool) -> impl IntoElement {
        let email = account.to_string();
        let store = self.store.clone();
        div()
            .id(SharedString::from(format!("account-{account}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(6.))
            .pb(px(4.))
            .text_xs()
            .text_color(solid(theme::MUTED))
            .child(div().min_w_0().truncate().child(account.to_string()))
            .when(is_google, |heading| {
                heading.child(
                    div()
                        .id(SharedString::from(format!("sign-out-{account}")))
                        .flex_none()
                        .text_color(solid(theme::FAINT))
                        .cursor_pointer()
                        .hover(|tag| tag.text_color(solid(theme::TEXT)))
                        .tooltip(|_, cx| {
                            cx.new(|_| {
                                crate::ui::TipText("Read from Google. Click to sign out.".into())
                            })
                            .into()
                        })
                        .on_click(move |_, _, cx| {
                            store.update(cx, |store, cx| store.sign_out_of_google(&email, cx));
                        })
                        .child("Google"),
                )
            })
    }

    /// What's wrong reading a Google account, with a way to sign in again
    /// when that's what it needs.
    fn render_problem(&self, account: &str, problem: AccountProblem) -> impl IntoElement {
        let email = account.to_string();
        let store = self.store.clone();
        div()
            .px(px(6.))
            .pb(px(4.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_xs()
            .child(div().text_color(solid(0xE5675C)).child(problem.message))
            .when(problem.signed_out, |note| {
                note.child(
                    div()
                        .id(SharedString::from(format!("sign-in-again-{account}")))
                        .text_color(solid(theme::MUTED))
                        .cursor_pointer()
                        .hover(|link| link.text_color(solid(theme::TEXT)))
                        .on_click(move |_, _, cx| {
                            store.update(cx, |store, cx| store.sign_in_again(&email, cx));
                        })
                        .child("Sign in again"),
                )
            })
    }

    /// "Connect a Google account", and where a sign-in is up to; or, with
    /// no OAuth client to sign in with, why not and where it goes.
    fn render_google_sign_in(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store_ref = self.store.read(cx);
        let state = store_ref.google_sign_in().clone();
        let (clients, setup_note) = match store_ref.google_clients() {
            Ok(clients) => (clients.clone(), None),
            Err(problem) => (Vec::new(), Some(describe_client_problem(problem))),
        };
        let note = match &state {
            GoogleSignIn::Idle => None,
            GoogleSignIn::Waiting { .. } => Some("Finish signing in in your browser.".to_string()),
            GoogleSignIn::Failed(reason) => Some(reason.clone()),
        };
        let is_waiting = matches!(state, GoogleSignIn::Waiting { .. });
        let cancel_store = self.store.clone();
        let several = clients.len() > 1;
        let buttons = clients.into_iter().enumerate().map(|(index, client)| {
            let store = self.store.clone();
            let label = if several {
                format!("+ Connect Google ({client})")
            } else {
                "+ Connect a Google account".to_string()
            };
            div()
                .id(("google-sign-in", index))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(6.))
                .text_xs()
                .text_color(solid(theme::MUTED))
                .cursor_pointer()
                .hover(|b| b.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT)))
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.sign_in_to_google(index, None, cx));
                })
                .child(label)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .mb(px(14.))
            .children(buttons)
            .children(setup_note.map(|note| {
                div()
                    .px(px(6.))
                    .text_xs()
                    .text_color(solid(theme::FAINT))
                    .child(note)
            }))
            .children(note.map(|note| {
                div()
                    .px(px(6.))
                    .text_xs()
                    .text_color(solid(match state {
                        GoogleSignIn::Failed(_) => 0xE5675C,
                        _ => theme::FAINT,
                    }))
                    .child(note)
            }))
            .when(is_waiting, |section| {
                section.child(
                    div()
                        .id("cancel-sign-in")
                        .px(px(6.))
                        .text_xs()
                        .text_color(solid(theme::MUTED))
                        .cursor_pointer()
                        .hover(|link| link.text_color(solid(theme::TEXT)))
                        .on_click(move |_, _, cx| {
                            cancel_store.update(cx, |store, cx| store.cancel_sign_in(cx));
                        })
                        .child("Cancel"),
                )
            })
    }

    fn render_calendar_row(
        &self,
        calendar: &CalendarInfo,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_shown = !self.store.read(cx).is_hidden(&calendar.id);
        let calendar_id = calendar.id.clone();
        let tick = div()
            .size(px(12.))
            .flex_none()
            .rounded(px(3.))
            .border_1()
            .border_color(solid(calendar.color))
            .when(is_shown, |tick| tick.bg(solid(calendar.color)));
        let store = self.store.clone();
        div()
            .id(SharedString::from(format!("calendar-{}", calendar.id)))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .py(px(4.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|row| row.bg(solid(theme::HOVER)))
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.toggle_calendar(&calendar_id, cx));
            })
            .child(tick)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(solid(if is_shown { theme::TEXT } else { theme::FAINT }))
                    .child(calendar.title.clone()),
            )
    }

    /// Calendar access, filling the window when there's nothing else to
    /// show.
    fn render_access_gate(&self, access: Access) -> impl IntoElement {
        let (message, button) = describe_access(access);
        div()
            .id("access-gate")
            .on_mouse_down(MouseButton::Left, move_or_zoom_window)
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .text_color(solid(theme::MUTED))
                    .child(message),
            )
            .children(
                button.map(|(label, enabled)| self.render_access_button(access, label, enabled)),
            )
    }

    /// Calendar access, as a strip over the panels while Google accounts
    /// show without it.
    fn render_access_strip(&self, access: Access) -> impl IntoElement {
        let (message, button) = describe_access(access);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(8.))
            .border_b_1()
            .border_color(solid(theme::LINE))
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(solid(theme::MUTED))
                    .child(message),
            )
            .children(
                button.map(|(label, enabled)| self.render_access_button(access, label, enabled)),
            )
    }

    fn render_access_button(
        &self,
        access: Access,
        label: &'static str,
        enabled: bool,
    ) -> impl IntoElement {
        let store = self.store.clone();
        div()
            .id("access-button")
            .occlude()
            .flex_none()
            .px(px(14.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(solid(if enabled { 0x3A6FF0 } else { theme::HOVER }))
            .text_color(solid(if enabled { 0xFFFFFF } else { theme::MUTED }))
            .when(enabled, |b| {
                b.cursor_pointer().hover(|b| b.bg(solid(0x4A7BFF)))
            })
            .on_click(move |_, _, cx| match access {
                Access::NeedsAsking => store.update(cx, |store, cx| store.ask_for_access(cx)),
                Access::Refused => cx.open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
                ),
                _ => {}
            })
            .child(label)
    }
}

/// What to say about calendar access, and the button that moves it on
/// (its label, and whether it can be clicked).
fn describe_access(access: Access) -> (&'static str, Option<(&'static str, bool)>) {
    match access {
        Access::Checking => ("Opening your calendars…", None),
        Access::NeedsAsking => (
            "Calenbear shows the calendars on this Mac. It doesn't send them anywhere.",
            Some(("Allow access", true)),
        ),
        Access::Asking => (
            "Answer macOS's question to carry on.",
            Some(("Waiting for macOS…", false)),
        ),
        Access::Refused => (
            "Calenbear can't read your calendars. Turn it on in System Settings, Privacy & Security, Calendars.",
            Some(("Open System Settings", true)),
        ),
        Access::Granted => ("", None),
    }
}

/// Why there's no Google sign-in button, and where the OAuth client goes.
fn describe_client_problem(problem: &ClientFileProblem) -> String {
    let path = client_file_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Calenbear's settings folder".into());
    match problem {
        ClientFileProblem::Missing => format!(
            "Google sign-in isn't set up: put an OAuth client in {path} (see \"Google accounts\" in the README)."
        ),
        ClientFileProblem::Unreadable(_) => format!(
            "Google sign-in isn't working: {problem}. It's at {path} (see \"Google accounts\" in the README)."
        ),
    }
}

/// The strip under the traffic lights: drag moves the window, double-click
/// zooms it, and another puts it back, as a Mac title bar does. The dock's
/// zoom, so this and the panels' bars agree on whether it's zoomed.
fn move_or_zoom_window(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    if event.click_count == 2 {
        threadbear_dock::platform::toggle_zoom(window, cx);
    } else {
        window.start_window_move();
    }
}

/// What the dock shows for each panel.
struct CalenbearPanels {
    store: Entity<CalendarStore>,
    model: Entity<DockModel>,
    panels: PanelViews,
}

impl DockContent for CalenbearPanels {
    fn title(&self, panel: &str, _: &App) -> SharedString {
        match PanelKind::find_for_panel(panel) {
            Some(kind) => kind.name().into(),
            None => panel.to_string().into(),
        }
    }

    fn icon(&self, panel: &str, _: &mut Window, _: &mut App) -> Option<AnyElement> {
        let kind = PanelKind::find_for_panel(panel)?;
        Some(
            svg()
                .path(kind.icon().path())
                .size(px(12.))
                .text_color(solid(theme::MUTED))
                .into_any_element(),
        )
    }

    fn view(&self, panel: &str, ghost: bool, _: &mut Window, cx: &mut App) -> AnyElement {
        // The ghost that follows a drag is a plain card: the real panel
        // can only be drawn once a frame.
        if ghost {
            return div()
                .size_full()
                .bg(solid(theme::WINDOW))
                .p(px(16.))
                .text_color(solid(theme::MUTED))
                .child(self.title(panel, cx))
                .into_any_element();
        }
        match find_or_create_panel(&self.panels, &self.store, panel, cx) {
            Some(view) => view.to_any_element(),
            None => div().into_any_element(),
        }
    }

    /// Right-clicking a tab, or the bar beside the tabs, offers a new tab
    /// of each kind in that group.
    fn menu_items(&self, panel: &str, _: &App) -> Vec<DockMenuItem> {
        PanelKind::ADDABLE
            .into_iter()
            .map(|kind| {
                let model = self.model.clone();
                let beside = panel.to_string();
                DockMenuItem {
                    label: format!("New {} Tab", kind.name()).into(),
                    icon: Some(kind.icon()),
                    on_click: Rc::new(move |_, cx| open_new_panel(&model, kind, Some(&beside), cx)),
                }
            })
            .collect()
    }
}

/// Opens another panel of a kind. With `tab_beside`, as a tab in that
/// panel's group; otherwise beside a panel of the same kind already open,
/// so two Weeks sit side by side, or along the window's edge.
fn open_new_panel(
    model: &Entity<DockModel>,
    kind: PanelKind,
    tab_beside: Option<&str>,
    cx: &mut App,
) {
    let layout = model.read(cx).layout();
    let open = layout.panels();
    let id = kind.create_panel_id(&open);
    let tab_group = tab_beside.and_then(|panel| layout.group_containing(panel));
    let drop = match tab_group {
        Some(group) => DockDrop::tab(group.id.clone()),
        None => open
            .iter()
            .filter(|p| PanelKind::find_for_panel(p) == Some(kind))
            .find_map(|p| layout.group_containing(p))
            .map(|group| DockDrop::edge(group.id.clone(), DockEdge::Right))
            .unwrap_or(DockDrop::window(DockEdge::Right)),
    };
    model.update(cx, |model, cx| model.open(&id, drop, cx));
}

fn find_or_create_panel(
    panels: &PanelViews,
    store: &Entity<CalendarStore>,
    panel: &str,
    cx: &mut App,
) -> Option<PanelView> {
    if let Some(view) = panels.borrow().get(panel) {
        return Some(view.clone());
    }
    let kind = PanelKind::find_for_panel(panel)?;
    let view = PanelView::create(kind, store.clone(), cx);
    panels.borrow_mut().insert(panel.to_string(), view.clone());
    Some(view)
}

/// Week with Month tabbed behind it, Upcoming beside, Details under
/// Upcoming.
fn create_starting_layout() -> DockLayout {
    let group = |id: &str, panels: &[&str]| {
        DockNode::Group(DockGroup::new(
            id,
            panels.iter().map(|p| p.to_string()).collect(),
            None,
        ))
    };
    DockLayout::new(
        DockNode::Split(DockSplit::new(
            "root",
            SplitAxis::Horizontal,
            vec![
                group("main", &["week:1", "month:1"]),
                DockNode::Split(DockSplit::new(
                    "side",
                    SplitAxis::Vertical,
                    vec![
                        group("side-top", &["upcoming:1"]),
                        group("side-bottom", &["details"]),
                    ],
                    Some(vec![0.55, 0.45]),
                )),
            ],
            Some(vec![0.7, 0.3]),
        )),
        Vec::<String>::new(),
        Vec::new(),
    )
}

fn layout_path() -> Option<std::path::PathBuf> {
    Some(find_settings_folder()?.join("layout.json"))
}

fn load_layout() -> Option<DockLayout> {
    let text = std::fs::read_to_string(layout_path()?).ok()?;
    let layout: DockLayout = serde_json::from_str(&text).ok()?;
    // A layout with nothing in it (every panel closed) starts over.
    (!layout.panels().is_empty()).then_some(layout)
}

fn save_layout(layout: &DockLayout) {
    let Some(path) = layout_path() else { return };
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Ok(text) = serde_json::to_string(layout) {
        let _ = std::fs::write(path, text);
    }
}
