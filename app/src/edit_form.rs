//! The edit form in Details: title, when, place and notes of one of your own
//! events, as text fields. Where the edit is up to (opening, saving, failed)
//! is the store's `Editing`; this holds what's being typed.

use calenbear_core::{read_when, when_to_text, EventDraft, WhenText};
use chrono::Local;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::editing::{EditSession, Editing};
use crate::theme::{self, solid};

pub struct EditForm {
    pub copy_id: String,
    title: Entity<InputState>,
    place: Entity<InputState>,
    start_date: Entity<InputState>,
    start_time: Entity<InputState>,
    end_date: Entity<InputState>,
    end_time: Entity<InputState>,
    notes: Entity<TextareaState>,
    was: EventDraft,
    was_when: WhenText,
    /// What's wrong with what's typed ("Start \"soon\" isn't a time").
    pub problem: Option<String>,
}

impl EditForm {
    pub fn new(session: &EditSession, window: &mut Window, cx: &mut App) -> Self {
        let was = session.was.clone();
        let was_when = when_to_text(&was, &Local);
        let mut field = |text: &str, placeholder: &'static str| {
            let text = text.to_string();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            })
        };
        let title = field(&was.title, "Title");
        let place = field(&was.place, "Place");
        let start_date = field(&was_when.start_date, "Date");
        let start_time = field(&was_when.start_time, "Time");
        let end_date = field(&was_when.end_date, "Date");
        let end_time = field(&was_when.end_time, "Time");
        let notes_text = was.notes.clone();
        let notes = cx.new(|cx| {
            let mut notes = TextareaState::new(window, cx)
                .placeholder("Notes")
                .default_value(notes_text);
            notes.set_auto_grow(4, 16, cx);
            notes
        });
        title.update(cx, |title, cx| title.focus(window, cx));
        Self {
            copy_id: session.copy_id.clone(),
            title,
            place,
            start_date,
            start_time,
            end_date,
            end_time,
            notes,
            was,
            was_when,
            problem: None,
        }
    }

    /// The single-line fields, where Return saves.
    pub fn list_lines(&self) -> [&Entity<InputState>; 6] {
        [
            &self.title,
            &self.place,
            &self.start_date,
            &self.start_time,
            &self.end_date,
            &self.end_time,
        ]
    }

    /// What's typed, as an event, or what's wrong with it.
    pub fn read(&self, cx: &App) -> Result<EventDraft, String> {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let now_when = WhenText {
            start_date: text(&self.start_date),
            start_time: text(&self.start_time),
            end_date: text(&self.end_date),
            end_time: text(&self.end_time),
        };
        let (starts_at, ends_at) = read_when(
            self.was.all_day,
            &self.was_when,
            &now_when,
            (self.was.starts_at, self.was.ends_at),
            &Local,
        )?;
        Ok(EventDraft {
            title: text(&self.title),
            place: text(&self.place),
            notes: self.notes.read(cx).value().to_string(),
            starts_at,
            ends_at,
            all_day: self.was.all_day,
        })
    }

    pub fn render(
        &self,
        editing: &Editing,
        on_save: impl Fn(&mut Window, &mut App) + 'static,
        on_cancel: impl Fn(&mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let saving = matches!(editing, Editing::Saving(_));
        let failure = match editing {
            Editing::SaveFailed { reason, .. } => Some(format!("Couldn't save: {reason}")),
            _ => None,
        };
        let has_guests = editing.session().is_some_and(|s| s.has_guests);
        let all_day = self.was.all_day;
        let label = |text: &'static str| {
            div()
                .w(px(44.))
                .flex_none()
                .text_xs()
                .text_color(solid(theme::FAINT))
                .child(text)
        };
        let when_row =
            |name: &'static str, date: &Entity<InputState>, time: &Entity<InputState>| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(label(name))
                    .child(div().flex_1().min_w_0().child(Input::new(date).small()))
                    .when(!all_day, |row| {
                        row.child(div().w(px(84.)).flex_none().child(Input::new(time).small()))
                    })
            };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Input::new(&self.title))
            .child(when_row(
                if all_day { "From" } else { "Starts" },
                &self.start_date,
                &self.start_time,
            ))
            .child(when_row(
                if all_day { "To" } else { "Ends" },
                &self.end_date,
                &self.end_time,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(label("Place"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.place).small()),
                    ),
            )
            .child(Textarea::new(&self.notes))
            .when(has_guests, |form| {
                form.child(
                    div()
                        .text_xs()
                        .text_color(solid(theme::FAINT))
                        .child("Saving emails the guests the change."),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("save-edit")
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .bg(solid(0x2B4FA8))
                            .text_color(solid(0xFFFFFF))
                            .text_sm()
                            .when(!saving, |b| {
                                b.cursor_pointer()
                                    .hover(|b| b.bg(solid(0x3460C4)))
                                    .on_click(move |_, window, cx| on_save(window, cx))
                            })
                            .child(if saving { "Saving…" } else { "Save" }),
                    )
                    .when(!saving, |row| {
                        row.child(
                            div()
                                .id("cancel-edit")
                                .px(px(12.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(solid(theme::LINE))
                                .text_sm()
                                .text_color(solid(theme::MUTED))
                                .cursor_pointer()
                                .hover(|b| b.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT)))
                                .on_click(move |_, window, cx| on_cancel(window, cx))
                                .child("Cancel"),
                        )
                    }),
            )
            .children(
                self.problem
                    .clone()
                    .or(failure)
                    .map(|problem| div().text_xs().text_color(solid(0xE5675C)).child(problem)),
            )
    }
}
