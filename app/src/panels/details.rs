//! The Details panel: the event last clicked in any panel.

use std::rc::Rc;
use std::time::{Duration, Instant};

use calenbear_core::{
    find_event_link, find_warmth, is_call_link, is_web_address, list_guests, list_note_links,
    parse_notes, MergedEvent, Participation,
};
use gpui_kit::component::input::InputEvent;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::edit_form::EditForm;
use crate::editing::Editing;
use crate::guests_view::render_guests;
use crate::motion::{ease_out, progress, Feel, FrameClock, Glide};
use crate::notes_view::{copy_without_icons, render_notes};
use crate::panels::upcoming::render_warmth;
use crate::panels::{panel_root, render_empty_state};
use crate::store::{AnswerChoice, AnswerState, Answering, CalendarStore};
use crate::theme::{self, faded, mixed, solid};
use crate::ui::{format_when, measure, name_link, TipText};

/// Notes longer than this are cut: a pasted document shouldn't stall a frame.
const MAX_NOTES_CHARS: usize = 4000;
/// How long "Copied" shows after a ⧉ is clicked.
const COPIED_FOR: Duration = Duration::from_millis(1600);
/// How long each part of an event takes to rise into place, and how long
/// after the one before it starts.
const RISES_FOR: Duration = Duration::from_millis(260);
const RISES_AFTER: Duration = Duration::from_millis(35);
/// The first waits for the event to have flown most of the way here.
const RISES_FROM: Duration = Duration::from_millis(130);
/// How many parts rise one after another; the rest come with the last.
const RISING_PARTS: u32 = 7;

/// An event coming up in Details: which, and since when.
struct Arrival {
    event_id: String,
    began: Instant,
}

impl Arrival {
    /// Whether it's all in place at `now`.
    fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.began)
            > RISES_FROM + RISES_AFTER * RISING_PARTS + RISES_FOR
    }

    /// How far part `nth` is into place at `now`, 0 to 1.
    fn find_risen(&self, nth: u32, now: Instant) -> f32 {
        let from = self.began + RISES_FROM + RISES_AFTER * nth.min(RISING_PARTS);
        ease_out(progress(from, RISES_FOR, now)) as f32
    }
}

/// The highlight behind your answer, gliding from one button to another.
struct AnswerGlow {
    event_id: String,
    left: Glide,
    width: Glide,
    /// 0 when none's lit.
    presence: Glide,
    /// From one answer's colour to the next.
    from: Rgba,
    to: Rgba,
    through: Glide,
}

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
    arrival: Option<Arrival>,
    glow: Option<AnswerGlow>,
    clock: FrameClock,
    scroll: ScrollHandle,
    /// Where the panel is in the window, for events to fly to.
    bounds: Bounds<Pixels>,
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
            arrival: None,
            glow: None,
            clock: FrameClock::default(),
            scroll: ScrollHandle::new(),
            bounds: Bounds::default(),
            _store_changed: store_changed,
        }
    }

    /// Where an event picked elsewhere flies to: its title here.
    pub fn find_title_bounds(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds;
        (bounds.size.width > px(40.)).then(|| {
            Bounds::new(
                bounds.origin + point(px(PADDING), px(PADDING)),
                size(bounds.size.width - px(2. * PADDING), px(26.)),
            )
        })
    }

    /// Notices another event being shown: it comes up from the top.
    fn note_arrival(&mut self, cx: &App) {
        let picked = self.store.read(cx).picked().map(|e| &e.shown.id);
        match (picked, &self.arrival) {
            (Some(id), Some(arrival)) if arrival.event_id == *id => {}
            (Some(id), _) => {
                self.arrival = Some(Arrival {
                    event_id: id.clone(),
                    began: Instant::now(),
                });
                self.scroll.set_offset(point(px(0.), px(0.)));
            }
            (None, _) => self.arrival = None,
        }
    }

    /// Sends the highlight to the answer that's lit (its place in
    /// `ANSWERS`): there at once for another event, gliding for the same.
    fn aim_glow(&mut self, event_id: &str, lit: Option<usize>) {
        let is_same = self.glow.as_ref().is_some_and(|g| g.event_id == event_id);
        let Some(lit) = lit else {
            if let Some(glow) = self.glow.as_mut().filter(|_| is_same) {
                glow.presence.aim(0.);
            } else {
                self.glow = None;
            }
            return;
        };
        let (left, width) = find_answer_place(lit);
        let to = solid(ANSWERS[lit].2);
        match &mut self.glow {
            Some(glow) if is_same => {
                if glow.left.target() != left {
                    glow.from = glow.find_color();
                    glow.to = to;
                    glow.through.put(0.);
                    glow.through.aim(1.);
                    // Coming on: it lights where it is.
                    if glow.presence.at() < 0.05 {
                        glow.left.put(left);
                        glow.width.put(width);
                    }
                }
                glow.left.aim(left);
                glow.width.aim(width);
                glow.presence.aim(1.);
            }
            _ => {
                self.glow = Some(AnswerGlow {
                    event_id: event_id.to_string(),
                    left: Glide::at_rest(left),
                    width: Glide::at_rest(width),
                    presence: Glide::at_rest(1.),
                    from: to,
                    to,
                    through: Glide::at_rest(1.),
                });
            }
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

    /// The picked event, and which of `ANSWERS` it's lit at: none, or not
    /// one alone, when it isn't an invite or its copies disagree.
    fn find_lit_answer(&self, cx: &App) -> Option<(String, Option<usize>)> {
        let store = self.store.read(cx);
        let event = store.picked()?;
        let mut lit = (0..ANSWERS.len())
            .filter(|index| store.get_answer_state(event, ANSWERS[*index].0).is_given);
        let first = lit.next();
        let is_alone = lit.next().is_none();
        Some((event.shown.id.clone(), first.filter(|_| is_alone)))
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

impl AnswerGlow {
    fn find_color(&self) -> Rgba {
        mixed(self.from, self.to, self.through.at() as f32)
    }

    fn step(&mut self, seconds: f64) -> bool {
        let mut moving = self.left.step(Feel::SMOOTH, seconds, 0.3);
        moving |= self.width.step(Feel::SMOOTH, seconds, 0.3);
        moving |= self.presence.step(Feel::QUICK, seconds, 0.01);
        moving |= self.through.step(Feel::QUICK, seconds, 0.01);
        moving
    }

    fn render(&self) -> impl IntoElement {
        let color = self.find_color();
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(self.left.at() as f32))
            .w(px(self.width.at() as f32))
            .rounded(px(6.))
            .border_1()
            .border_color(color)
            .bg(Rgba { a: 0.17, ..color })
            .opacity(self.presence.at().clamp(0., 1.) as f32)
    }
}

/// The answers, in the order their buttons go: what each says, and its
/// colour. Fixed widths, so the highlight knows where to go.
const ANSWERS: [(AnswerChoice, &str, u32, f64); 3] = [
    (AnswerChoice::Yes, "Going", theme::YES, 62.),
    (AnswerChoice::Maybe, "Maybe", 0xE0A93B, 64.),
    (AnswerChoice::No, "Not going", theme::PROBLEM, 84.),
];
const ANSWER_GAP: f64 = 6.;

/// An answer's button's left edge and width.
fn find_answer_place(index: usize) -> (f64, f64) {
    let left = ANSWERS[..index].iter().map(|a| a.3 + ANSWER_GAP).sum();
    (left, ANSWERS[index].3)
}

/// The space around what Details shows.
const PADDING: f32 = 16.;

impl Focusable for DetailsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DetailsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_form(window, cx);
        self.note_arrival(cx);
        let now = Instant::now();
        let is_still = cx.reduce_motion();
        let this = cx.entity().downgrade();
        let root = panel_root(&self.focus, "details-panel")
            .capture_action(copy_without_icons)
            .child(measure(move |bounds, cx| {
                let _ = this.update(cx, |panel, _| panel.bounds = bounds);
            }));
        let lit = self.find_lit_answer(cx);
        if let Some((event_id, lit)) = lit {
            self.aim_glow(&event_id, lit);
        }
        let seconds = if is_still { 60. } else { self.clock.tick(now) };
        let is_arriving = !is_still && self.arrival.as_ref().is_some_and(|a| !a.is_over(now));
        if self.glow.as_mut().is_some_and(|glow| glow.step(seconds)) || is_arriving {
            window.request_animation_frame();
        }
        // Each part of the event rises into place after the one above.
        let mut part = 0;
        let arrival = self.arrival.as_ref().filter(|_| is_arriving);
        let mut rise = |content: AnyElement| {
            let risen = arrival.map_or(1., |arrival| arrival.find_risen(part, now));
            part += 1;
            div()
                .relative()
                .top(px((1. - risen) * 10.))
                .opacity(risen)
                .child(content)
        };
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
        let answer_states = ANSWERS.map(|answer| store.get_answer_state(event, answer.0));
        let color = store.find_color(&shown.calendar_id);
        let warmth = if shown.all_day {
            0.
        } else {
            find_warmth(
                shown.starts_at,
                shown.ends_at,
                chrono::Local::now().timestamp(),
            )
        };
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
        let mut parts: Vec<AnyElement> = Vec::new();
        parts.extend(form);
        if !editing_this {
            let title = div()
                .min_w_0()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(shown.title.clone());
            parts.push(title.into_any_element());
            let when = div()
                .mt(px(6.))
                .text_color(solid(theme::MUTED))
                .child(format_when(shown));
            parts.push(when.into_any_element());
            if can_edit {
                let edit = render_edit_button(event, &editing, self.store.clone());
                parts.push(edit.into_any_element());
            }
            if can_answer {
                let glow = self.glow.as_ref().filter(|glow| glow.event_id == shown.id);
                let buttons = render_answer_buttons(
                    event,
                    answer_states,
                    glow,
                    answering,
                    self.store.clone(),
                );
                parts.push(buttons.into_any_element());
            } else if let Some(answer) = answer {
                let answer = div()
                    .mt(px(2.))
                    .text_color(solid(theme::MUTED))
                    .child(answer);
                parts.push(answer.into_any_element());
            }
            parts.extend(place.map(|place| {
                div()
                    .mt(px(10.))
                    .child(render_notes(
                        "place",
                        &place,
                        MAX_NOTES_CHARS,
                        on_copy_in_place,
                        on_hover_in_place,
                    ))
                    .into_any_element()
            }));
            parts.extend(link.map(|url| {
                let open = url.clone();
                let label = name_link(&url);
                let warmth = if is_call_link(&url) { warmth } else { 0. };
                div()
                    .id("open-link")
                    .relative()
                    .overflow_hidden()
                    .mt(px(14.))
                    .px(px(12.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(solid(theme::JOIN))
                    .text_color(solid(0xFFFFFF))
                    .cursor_pointer()
                    .hover(|b| b.bg(solid(theme::JOIN_HOVER)))
                    .tooltip(move |_, cx| cx.new(|_| TipText(url.clone())).into())
                    .on_click(move |_, _, cx| cx.open_url(&open))
                    .child(render_warmth(warmth))
                    .child(div().relative().child(label))
                    .into_any_element()
            }));
        }
        let listed = div()
            .child(section("Calendars"))
            .child(div().flex().flex_col().gap(px(6.)).children(calendars));
        parts.push(listed.into_any_element());
        if guests.iter().any(|guest| !guest.is_me) {
            let event_id = shown.id.clone();
            let show_all = self.all_guests_for.as_ref() == Some(&shown.id);
            let guests = div().child(section("Guests")).child(render_guests(
                &guests,
                show_all,
                on_copy_guest,
                move |_, cx| {
                    let _ = this.update(cx, |panel, cx| {
                        panel.all_guests_for = Some(event_id.clone());
                        cx.notify();
                    });
                },
            ));
            parts.push(guests.into_any_element());
        }
        if !notes.is_empty() && !editing_this {
            let notes = div().child(section("Notes")).child(render_notes(
                "notes",
                &notes,
                MAX_NOTES_CHARS,
                on_copy_in_notes,
                on_hover_in_notes,
            ));
            parts.push(notes.into_any_element());
        }
        // A stripe of the calendar's colour runs down beside the title.
        let striped = arrival.map_or(1., |arrival| arrival.find_risen(1, now));
        let stripe = div()
            .absolute()
            .left(px(-PADDING))
            .top(px(1.))
            .w(px(3.))
            .h(px(46. * striped))
            .rounded_r(px(3.))
            .bg(faded(color, 0xFF));
        let parts: Vec<Div> = parts.into_iter().map(&mut rise).collect();
        let body = div()
            .id("details-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(PADDING))
            .child(
                div()
                    .relative()
                    .when(!editing_this, |body| body.child(stripe))
                    .children(parts),
            );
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
                        .bg(solid(theme::RAISED))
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
        .children(failure.map(|reason| {
            div()
                .text_xs()
                .text_color(solid(theme::PROBLEM))
                .child(reason)
        }))
}

/// Going, Maybe and Not going (`states`, in that order), with your answer
/// lit by `glow`, for an invite you can answer from here. A click answers
/// straight away, on every copy that doesn't have that answer yet, and tells
/// the organizer; one already given on every copy can't be clicked.
fn render_answer_buttons(
    event: &MergedEvent,
    states: [AnswerState; 3],
    glow: Option<&AnswerGlow>,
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
    // Two copies answered differently light two buttons: no one highlight.
    let is_split = states.iter().filter(|state| state.is_given).count() > 1;
    let buttons = ANSWERS
        .into_iter()
        .zip(states)
        .map(|((choice, label, color, width), state)| {
            let lit = state.is_given;
            let can_click = state.is_needed && !sending;
            let store = store.clone();
            let event = event.clone();
            div()
                .id(SharedString::from(format!("answer-{label}")))
                .relative()
                .w(px(width as f32))
                .py(px(4.))
                .flex()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .text_sm()
                .map(|button| match (lit, is_split) {
                    (true, true) => button
                        .border_color(solid(color))
                        .bg(faded(color, 0x2A))
                        .text_color(solid(color)),
                    (true, false) => button.border_color(faded(0, 0)).text_color(solid(color)),
                    (false, _) => button
                        .border_color(solid(theme::LINE))
                        .text_color(solid(theme::MUTED)),
                })
                // Always there, or one that goes while it's hovered comes
                // back still lit.
                .hover(move |b| {
                    if can_click {
                        b.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT))
                    } else {
                        b
                    }
                })
                .when(can_click, |button| {
                    button.cursor_pointer().on_click(move |_, _, cx| {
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
        .child(
            div()
                .relative()
                .flex()
                .gap(px(ANSWER_GAP as f32))
                .children(glow.filter(|_| !is_split).map(AnswerGlow::render))
                .children(buttons),
        )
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
                .text_color(solid(theme::PROBLEM))
                .child(format!("Couldn't answer: {reason}"))
        }))
}
