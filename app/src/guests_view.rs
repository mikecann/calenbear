//! The guest list in Details: a count of each answer, then one row a guest
//! with a mark for their answer. Hovering a guest shows their address and
//! clicking copies it.

use std::rc::Rc;

use calenbear_core::{count_guest_answers, format_guest_counts, name_guest, Guest, GuestAnswer};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{self, solid};
use crate::ui::TipText;

/// Guests shown before "Show all": a big meeting's list shouldn't push the
/// notes out of sight.
pub const FIRST_GUESTS: usize = 8;

const YES: u32 = 0x4CC38A;
const MAYBE: u32 = 0xE0A93B;
const NO: u32 = 0xE5675C;

/// `guests` already in order (core's `list_guests`). `on_copy` hears each
/// address a click copied; `on_show_all` is for the "Show all" row, there
/// when the list is cut.
pub fn render_guests(
    guests: &[Guest],
    show_all: bool,
    on_copy: Rc<dyn Fn(String, &mut Window, &mut App)>,
    on_show_all: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let shown = if show_all {
        guests.len()
    } else {
        FIRST_GUESTS.min(guests.len())
    };
    let hidden = guests.len() - shown;
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(4.))
                .text_xs()
                .text_color(solid(theme::MUTED))
                .child(format_guest_counts(count_guest_answers(guests))),
        )
        .children(
            guests[..shown]
                .iter()
                .enumerate()
                .map(|(index, guest)| render_guest(index, guest, on_copy.clone())),
        )
        .when(hidden > 0, |list| {
            list.child(
                div()
                    .id("all-guests")
                    .mt(px(2.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .text_xs()
                    .text_color(solid(theme::MUTED))
                    .cursor_pointer()
                    .hover(|row| row.bg(solid(theme::HOVER)).text_color(solid(theme::TEXT)))
                    .on_click(move |_, window, cx| on_show_all(window, cx))
                    .child(format!("Show all {} guests", guests.len())),
            )
        })
}

/// The guest's name, or for most calendars (Google's often send only the
/// address) the address with its domain faint, so the person stands out.
fn render_name(guest: &Guest) -> AnyElement {
    let name = name_guest(guest);
    match name.split_once('@').filter(|_| guest.name.is_none()) {
        Some((person, domain)) => div()
            .flex()
            .min_w_0()
            .child(div().flex_none().child(person.to_string()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(solid(theme::FAINT))
                    .child(format!("@{domain}")),
            )
            .into_any_element(),
        None => div().truncate().child(name).into_any_element(),
    }
}

fn render_guest(
    index: usize,
    guest: &Guest,
    on_copy: Rc<dyn Fn(String, &mut Window, &mut App)>,
) -> AnyElement {
    let (mark, color, said) = match guest.answer {
        GuestAnswer::Accepted => ("✓", YES, "Going"),
        GuestAnswer::Tentative => ("?", MAYBE, "Maybe"),
        GuestAnswer::Declined => ("✕", NO, "Not going"),
        GuestAnswer::Pending => ("", theme::FAINT, "Not answered yet"),
    };
    let tags: Vec<&str> = [
        (guest.is_me, "you"),
        (guest.organizer, "organizer"),
        (guest.optional, "optional"),
    ]
    .into_iter()
    .filter_map(|(on, tag)| on.then_some(tag))
    .collect();
    let tip = match &guest.email {
        Some(email) if guest.name.is_some() => format!("{email} · {said}"),
        _ => said.to_string(),
    };
    let email = guest.email.clone();
    div()
        .id(("guest", index))
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(6.))
        .py(px(3.))
        .mx(px(-6.))
        .rounded(px(5.))
        .when(email.is_some(), |row| {
            row.cursor_pointer()
                .hover(|row| row.bg(solid(theme::HOVER)))
        })
        .tooltip(move |_, cx| cx.new(|_| TipText(tip.clone())).into())
        .on_click(move |_, window, cx| {
            if let Some(email) = &email {
                cx.write_to_clipboard(ClipboardItem::new_string(email.clone()));
                on_copy(email.clone(), window, cx);
            }
        })
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .map(|badge| match guest.answer {
                    GuestAnswer::Pending => badge.border_1().border_color(solid(theme::FAINT)),
                    _ => badge.bg(theme::faded(color, 0x33)).text_color(solid(color)),
                })
                .child(mark),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(solid(match guest.answer {
                    GuestAnswer::Declined => theme::MUTED,
                    _ => theme::TEXT,
                }))
                .when(guest.answer == GuestAnswer::Declined, |name| {
                    name.line_through()
                })
                .child(render_name(guest)),
        )
        .when(!tags.is_empty(), |row| {
            row.child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(solid(theme::FAINT))
                    .child(tags.join(" · ")),
            )
        })
        .into_any_element()
}
