//! The panels the dock arranges: Week, Month, Upcoming and Details. There
//! can be more than one of the first three ("week:1", "week:2"...); each
//! keeps its own dates.

pub mod details;
pub mod month;
mod sky;
pub mod upcoming;
pub mod week;
mod week_draw;
mod week_view;

use gpui_kit::assets::IconName;
use gpui_kit::*;

use crate::store::CalendarStore;
use crate::theme::{self, solid};
use details::DetailsPanel;
use month::MonthPanel;
use upcoming::UpcomingPanel;
use week::WeekPanel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKind {
    Week,
    Month,
    Upcoming,
    Details,
}

impl PanelKind {
    pub const ADDABLE: [PanelKind; 3] = [PanelKind::Week, PanelKind::Month, PanelKind::Upcoming];

    /// A panel id's kind: "week:2" is a Week.
    pub fn find_for_panel(panel: &str) -> Option<Self> {
        match panel.split(':').next()? {
            "week" => Some(PanelKind::Week),
            "month" => Some(PanelKind::Month),
            "upcoming" => Some(PanelKind::Upcoming),
            "details" => Some(PanelKind::Details),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PanelKind::Week => "Week",
            PanelKind::Month => "Month",
            PanelKind::Upcoming => "Upcoming",
            PanelKind::Details => "Details",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            PanelKind::Week => IconName::Calendar,
            PanelKind::Month => IconName::LayoutDashboard,
            PanelKind::Upcoming => IconName::Inbox,
            PanelKind::Details => IconName::Info,
        }
    }

    /// The id for another panel of this kind, given the ones open.
    pub fn create_panel_id(self, open: &[String]) -> String {
        if self == PanelKind::Details {
            return "details".into();
        }
        let prefix = self.name().to_lowercase();
        (1..)
            .map(|n| format!("{prefix}:{n}"))
            .find(|id| !open.contains(id))
            .unwrap_or_else(|| format!("{prefix}:1"))
    }
}

/// One panel's view.
#[derive(Clone)]
pub enum PanelView {
    Week(Entity<WeekPanel>),
    Month(Entity<MonthPanel>),
    Upcoming(Entity<UpcomingPanel>),
    Details(Entity<DetailsPanel>),
}

impl PanelView {
    pub fn create(kind: PanelKind, store: Entity<CalendarStore>, cx: &mut App) -> Self {
        match kind {
            PanelKind::Week => PanelView::Week(cx.new(|cx| WeekPanel::new(store, cx))),
            PanelKind::Month => PanelView::Month(cx.new(|cx| MonthPanel::new(store, cx))),
            PanelKind::Upcoming => PanelView::Upcoming(cx.new(|cx| UpcomingPanel::new(store, cx))),
            PanelKind::Details => PanelView::Details(cx.new(|cx| DetailsPanel::new(store, cx))),
        }
    }

    pub fn to_any_element(&self) -> AnyElement {
        match self {
            PanelView::Week(view) => view.clone().into_any_element(),
            PanelView::Month(view) => view.clone().into_any_element(),
            PanelView::Upcoming(view) => view.clone().into_any_element(),
            PanelView::Details(view) => view.clone().into_any_element(),
        }
    }

    /// The panel's entity, as the store knows it by (`want_dates`).
    pub fn entity_id(&self) -> EntityId {
        match self {
            PanelView::Week(view) => view.entity_id(),
            PanelView::Month(view) => view.entity_id(),
            PanelView::Upcoming(view) => view.entity_id(),
            PanelView::Details(view) => view.entity_id(),
        }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            PanelView::Week(view) => view.read(cx).focus_handle(cx),
            PanelView::Month(view) => view.read(cx).focus_handle(cx),
            PanelView::Upcoming(view) => view.read(cx).focus_handle(cx),
            PanelView::Details(view) => view.read(cx).focus_handle(cx),
        }
    }

    /// ‹, Today or › for the panel: -1, 0 or 1.
    pub fn step(&self, step: i32, cx: &mut App) {
        match self {
            PanelView::Week(view) => view.update(cx, |panel, cx| panel.step(step, cx)),
            PanelView::Month(view) => view.update(cx, |panel, cx| panel.step(step, cx)),
            PanelView::Upcoming(view) => view.update(cx, |panel, cx| panel.step(step, cx)),
            PanelView::Details(_) => {}
        }
    }
}

/// What ‹, Today and › do in a dated panel.
pub trait PanelActions {
    /// -1, 0 (today) or 1.
    fn step(&mut self, step: i32, cx: &mut Context<Self>)
    where
        Self: Sized;
}

/// The outside of every panel: takes the keyboard focus when clicked, so
/// the arrow keys move the panel last used.
pub fn panel_root(focus: &FocusHandle, id: &'static str) -> Stateful<Div> {
    let focus_on_press = focus.clone();
    div()
        .id(id)
        .track_focus(focus)
        // A field inside (the edit form's) takes focus on the same press,
        // before this runs: leave it there.
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !focus_on_press.contains_focused(window, cx) {
                focus_on_press.focus(window, cx);
            }
        })
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(solid(theme::WINDOW))
        .text_color(solid(theme::TEXT))
        .text_sm()
}

/// A panel's quiet message where its content would be.
pub fn render_empty_state(message: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p(px(20.))
        .text_center()
        .text_color(solid(theme::FAINT))
        .child(message.into())
}
