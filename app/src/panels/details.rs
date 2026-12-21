//! The Details panel: the event last clicked in any panel.

use std::rc::Rc;

use calenbear_core::{
    find_event_link, is_web_address, list_guests, list_note_links, parse_notes, MergedEvent,
    Participation,
};
use gpui_kit::component::input::InputEvent;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::edit_form::EditForm;
use crate::editing::Editing;
use crate::guests_view::render_guests;
use crate::notes_view::{copy_without_icons, render_notes};
use crate::panels::{panel_root, render_empty_state};
use crate::store::{AnswerChoice, AnswerState, Answering, CalendarStore};
use crate::theme::{self, solid};
use crate::ui::{format_when, name_link, TipText};

/// Notes longer than this are cut: a pasted document shouldn't stall a frame.
const MAX_NOTES_CHARS: usize = 4000;
/// How long "Copied" shows after a ⧉ is clicked.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1600);

struct Hovered {
    event_id: String,
    source: &'static str,
    tip: String,
}

pub struct DetailsPanel {
    store: Entity<CalendarStore>,
    focus: FocusHandle,
    /// The event and value a ⧉ just copied, shown until `_clear_copied`
    /// fires, and only while that event is still the one shown.
    copied: Option<(String, String)>,
    _clear_copied: Option<Task<()>>,
    /// The event, the notes (place or notes) and what the link under the
    /// pointer does, as a browser shows where a link goes.
    hovered: Option<Hovered>,
    /// The event whose whole guest list is open ("Show all").
    all_guests_for: Option<String>,
    /// The edit form, while the store says one of your events is being
    /// edited, and the Return-saves listeners on its fields.
    form: Option<EditForm>,
    _form_listeners: Vec<Subscription>,
    _store_changed: Subscription,
}

impl DetailsPanel {
    pub fn new(store: Entity<CalendarStore>, cx: &mut Context<Self>) -> Self {
        let store_changed = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            focus: cx.focus_handle(),
            copied: None,
            _clear_copied: None,
            hovered: None,
            all_guests_for: None,
            form: None,
            _form_listeners: Vec::new(),
            _store_changed: store_changed,
        }
    }

    /// Opens the form when the store has read an event to edit, and drops
    /// it when editing ends.
    fn sync_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.store.read(cx).editing().session().cloned();
        let Some(session) = session else {
            self.form = None;
            self._form_listeners.clear();
            return;
        };
        if self
            .form
            .as_ref()
            .is_some_and(|f| f.copy_id == session.copy_id)
        {
            return;
        }
        let form = EditForm::new(&session, window, cx);
        self._form_listeners = form
            .list_lines()
            .into_iter()
            .map(|line| {
                cx.subscribe_in(line, window, |panel, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        panel.save(window, cx);
                    }
                })
            })
            .collect();
        self.form = Some(form);
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        match form.read(cx) {
            Ok(draft) => {
                form.problem = None;
                self.store
                    .update(cx, |store, cx| store.save_edit(draft, cx));
            }
            Err(problem) => form.problem = Some(problem),
        }
        cx.notify();
    }

    fn show_copied(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(event_id) = self.store.read(cx).picked().map(|e| e.shown.id.clone()) else {
            return;
        };
        self.copied = Some((event_id, value));
        self._clear_copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |panel, cx| {
                panel.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// What `render_notes` calls when the pointer goes onto a link in
    /// `source`, or off it: a text view only reports leaving its own link,
    /// so another's is left alone.
    fn listen_for_hovers(
        &self,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> impl Fn(Option<String>, &mut Window, &mut App) + Send + Sync + 'static {
        let this = cx.entity().downgrade();
        move |tip, _, cx| {
            let _ = this.update(cx, |panel, cx| {
                match tip {
                    Some(tip) => {
                        let Some(event_id) =
                            panel.store.read(cx).picked().map(|e| e.shown.id.clone())
                        else {
                            return;
                        };
                        panel.hovered = Some(Hovered {
                            event_id,
                            source,
                            tip,
                        });
                    }
                    None if panel.hovered.as_ref().is_some_and(|h| h.source == source) => {
                        panel.hovered = None;
                    }
                    None => return,
                }
                cx.notify();
            });
        }
    }

    /// What `render_notes` calls when a ⧉ copies something.
    fn listen_for_copies(
        &self,
        cx: &mut Context<Self>,
    ) -> impl Fn(String, &mut Window, &mut App) + Send + Sync + 'static {
        let this = cx.entity().downgrade();
        move |value, _, cx| {
            let _ = this.update(cx, |panel, cx| panel.show_copied(value, cx));
        }
    }
}

impl Focusable for DetailsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DetailsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_form(window, cx);
        let root = panel_root(&self.focus, "details-panel").capture_action(copy_without_icons);
        let on_copy_in_place = self.listen_for_copies(cx);
        let on_copy_in_notes = self.listen_for_copies(cx);
        let on_hover_in_place = self.listen_for_hovers("place", cx);
        let on_hover_in_notes = self.listen_for_hovers("notes", cx);
        let on_copy_guest: Rc<dyn Fn(String, &mut Window, &mut App)> =
            Rc::new(self.listen_for_copies(cx));
        let this = cx.entity().downgrade();
        let store = self.store.read(cx);
        let Some(event) = store.picked() else {
            return root.child(render_empty_state("Click an event to see it here."));
        };
        let shown = &event.shown;
        let notes = shown.notes.as_deref().map(parse_notes).unwrap_or_default();
        let guests = list_guests(&shown.guests);
        let link = find_event_link(shown, list_note_links(&notes));
        let place = shown
            .location
            .as_deref()
            .filter(|l| !l.trim().is_empty() && !is_web_address(l))
            .map(parse_notes);
        let can_answer = store.can_answer(event);
        let answer_states = [AnswerChoice::Yes, AnswerChoice::Maybe, AnswerChoice::No]
            .map(|choice| store.get_answer_state(event, choice));
        let answering = store.answering().clone();
        let can_edit = store.can_edit(event);
        let editing = store.editing().clone();
        let form = self
            .form
            .as_ref()
            .filter(|form| event.copy_ids.contains(&form.copy_id))
            .map(|form| {
                let save = cx.entity().downgrade();
                let store = self.store.clone();
                form.render(
                    &editing,
                    move |window, cx| {
                        let _ = save.update(cx, |panel, cx| panel.save(window, cx));
                    },
                    move |_, cx| store.update(cx, |store, cx| store.close_editing(cx)),
                )
                .into_any_element()
            });
        let editing_this = form.is_some();
        let answer = match event.participation {
            Participation::Accepted => Some("Going"),
            Participation::Tentative => Some("Maybe"),
            Participation::Pending => Some("Not answered yet"),
            Participation::Declined => Some("Declined"),
            Participation::NotInvited => None,
        };
        let calendars: Vec<AnyElement> = event
            .calendar_ids
            .iter()
            .filter_map(|id| store.find_calendar(id))
            .map(|calendar| {
                let account =
                    (calendar.account != calendar.title).then(|| calendar.account.clone());
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .mt(px(6.))
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(solid(calendar.color)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().child(calendar.title.clone()))
                            .children(account.map(|account| {
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(solid(theme::FAINT))
                                    .child(account)
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let section = |label: &'static str| {
            div()
                .mt(px(16.))
                .mb(px(4.))
                .text_xs()
                .text_color(solid(theme::FAINT))
                .child(label)
        };
        let body = div()
            .id("details-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .children(form)
            .when(!editing_this, |body| {
                body.child(
                    div()
                        .min_w_0()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(shown.title.clone()),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .text_color(solid(theme::MUTED))
                        .child(format_when(shown)),
                )
            })
            .when(can_edit && !editing_this, |body| {
                body.child(render_edit_button(event, &editing, self.store.clone()))
            })
            .when(!editing_this, |body| {
                body.map(|body| {
                    if can_answer {
                        body.child(render_answer_buttons(
                            event,
                            answer_states,
                            answering,
                            self.store.clone(),
                        ))
                    } else {
                        body.children(
                            answer
                                .map(|a| div().mt(px(2.)).text_color(solid(theme::MUTED)).child(a)),
                        )
                    }
                })
            })
            .children(place.filter(|_| !editing_this).map(|place| {
                div().mt(px(10.)).child(render_notes(
                    "place",
                    &place,
                    MAX_NOTES_CHARS,
                    on_copy_in_place,
                    on_hover_in_place,
                ))
            }))
            .children(link.filter(|_| !editing_this).map(|url| {
                let open = url.clone();
                let label = name_link(&url);
                div()
                    .id("open-link")
                    .mt(px(14.))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(solid(0x2B4FA8))
                    .text_color(solid(0xFFFFFF))
                    .cursor_pointer()
                    .hover(|b| b.bg(solid(0x3460C4)))
                    .tooltip(move |_, cx| cx.new(|_| TipText(url.clone())).into())
                    .on_click(move |_, _, cx| cx.open_url(&open))
                    .child(label)
            }))
            .child(section("Calendars"))
            .child(div().flex().flex_col().gap(px(6.)).children(calendars))
            .when(guests.iter().any(|guest| !guest.is_me), |body| {
                let event_id = shown.id.clone();
                let show_all = self.all_guests_for.as_ref() == Some(&shown.id);
                body.child(section("Guests")).child(render_guests(
                    &guests,
                    show_all,
                    on_copy_guest,
                    move |_, cx| {
                        let _ = this.update(cx, |panel, cx| {
                            panel.all_guests_for = Some(event_id.clone());
                            cx.notify();
                        });
                    },
                ))
            })
            .when(!notes.is_empty() && !editing_this, |body| {
                body.child(section("Notes")).child(render_notes(
                    "notes",
                    &notes,
                    MAX_NOTES_CHARS,
                    on_copy_in_notes,
                    on_hover_in_notes,
                ))
            });
        // "Copied" first, then where the hovered link goes, at the bottom
        // left as a browser shows it. Only for the event they came from.
        let copied = self
            .copied
            .as_ref()
            .filter(|(event_id, _)| *event_id == shown.id)
            .map(|(_, value)| format!("Copied {value}"));
        let hovered = self
            .hovered
            .as_ref()
            .filter(|hovered| hovered.event_id == shown.id)
            .map(|hovered| hovered.tip.clone());
        root.child(body).children(copied.or(hovered).map(|note| {
            // A row the panel's width, so a long address is cut, not spilled.
            div()
                .absolute()
                .bottom(px(12.))
                .left(px(16.))
                .right(px(16.))
                .flex()
                .child(
                    div()
                        .min_w_0()
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(solid(0x2E3036))
                        .border_1()
                        .border_color(solid(theme::LINE))
                        .text_xs()
                        .truncate()
                        .child(note),
                )
        }))
    }
}

/// "Edit" for one of your own events, or where opening it is up to.
fn render_edit_button(
    event: &MergedEvent,
    editing: &Editing,
    store: Entity<CalendarStore>,
) -> impl IntoElement {
    let this_one = editing
        .copy_id()
        .is_some_and(|id| event.copy_ids.iter().any(|c| c == id));
    let opening = this_one && matches!(editing, Editing::Opening { .. });
    let failure = match editing {
        Editing::OpenFailed { reason, .. } if this_one => {
            Some(format!("Couldn't open it: {reason}"))
        }
        _ => None,
    };
    let event = event.clone();
    div()
        .mt(px(8.))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(4.))
        .child(
            div()
                .id("edit-event")
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(solid(theme::LINE))
                .text_sm()
                .text_color(solid(theme::MUTED))
                .when(!opening, |button| {
                    button
                        .cursor_pointer()
                        .hover(|b| b.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT)))
                        .on_click(move |_, _, cx| {
                            store.update(cx, |store, cx| store.start_editing(&event, cx));
                        })
                })
                .child(if opening { "Opening…" } else { "Edit" }),
        )
        .children(failure.map(|reason| div().text_xs().text_color(solid(0xE5675C)).child(reason)))
}

/// Going, Maybe and Not going (`states`, in that order), with your answer
/// lit, for an invite you can answer from here. A click answers straight
/// away, on every copy that doesn't have that answer yet, and tells the
/// organizer; one already given on every copy can't be clicked.
fn render_answer_buttons(
    event: &MergedEvent,
    states: [AnswerState; 3],
    answering: Answering,
    store: Entity<CalendarStore>,
) -> impl IntoElement {
    let sending = match &answering {
        Answering::Sending { event_id, .. } => event.copy_ids.contains(event_id),
        _ => false,
    };
    let failure = match &answering {
        Answering::Failed { event_id, reason } if event.copy_ids.contains(event_id) => {
            Some(reason.clone())
        }
        _ => None,
    };
    let buttons = [
        (AnswerChoice::Yes, "Going", 0x4CC38A, states[0]),
        (AnswerChoice::Maybe, "Maybe", 0xE0A93B, states[1]),
        (AnswerChoice::No, "Not going", 0xE5675C, states[2]),
    ]
    .map(|(choice, label, color, state)| {
        let lit = state.is_given;
        let store = store.clone();
        let event = event.clone();
        div()
            .id(SharedString::from(format!("answer-{label}")))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .text_sm()
            .map(|button| {
                if lit {
                    button
                        .border_color(solid(color))
                        .bg(theme::faded(color, 0x2A))
                        .text_color(solid(color))
                } else {
                    button
                        .border_color(solid(theme::LINE))
                        .text_color(solid(theme::MUTED))
                }
            })
            .when(state.is_needed && !sending, |button| {
                button
                    .cursor_pointer()
                    .hover(|b| b.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT)))
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| store.answer(&event, choice, cx));
                    })
            })
            .child(label)
    });
    div()
        .mt(px(8.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().flex().gap(px(6.)).children(buttons))
        .when(sending, |row| {
            row.child(
                div()
                    .text_xs()
                    .text_color(solid(theme::FAINT))
                    .child("Telling the organizer…"),
            )
        })
        .children(failure.map(|reason| {
            div()
                .text_xs()
                .text_color(solid(0xE5675C))
                .child(format!("Couldn't answer: {reason}"))
        }))
}
