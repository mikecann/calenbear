//! Draws parsed notes (core's `parse_notes`) through the kit's Markdown text
//! view, so they can be selected and copied (⌘C) like any text: paragraphs
//! and nested bullets, bold, meeting IDs and passcodes as code with a ⧉
//! that copies them, and links that open in the browser.

use calenbear_core::{notes_to_markdown, read_copy_link, NoteLine};
use gpui_kit::base::{TextView, TextViewStyle};
use gpui_kit::*;

use crate::theme::{self, solid};

pub const NOTES_TEXT: u32 = 0xC9CACF;
const LINK: u32 = 0x7FA7FF;

/// The notes, ids from `id`, cut after about `max_chars` of text (a pasted
/// document shouldn't stall a frame). `on_copy` hears each value a ⧉ copied.
pub fn render_notes(
    id: impl Into<ElementId>,
    lines: &[NoteLine],
    max_chars: usize,
    on_copy: impl Fn(String, &mut Window, &mut App) + Send + Sync + 'static,
) -> impl IntoElement {
    let mut shown_chars = 0;
    let shown: Vec<NoteLine> = lines
        .iter()
        .take_while(|line| {
            let fits = shown_chars < max_chars;
            shown_chars += line.spans.iter().map(|s| s.text.len()).sum::<usize>();
            fits
        })
        .cloned()
        .collect();
    TextView::markdown(id, notes_to_markdown(&shown))
        .selectable(true)
        .style(notes_style())
        .on_link_click(move |href, _, window, cx| match read_copy_link(href) {
            Some(value) => {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                on_copy(value, window, cx);
            }
            None => cx.open_url(href),
        })
}

/// Calenbear's colours: the kit's own would make links its accent red.
fn notes_style() -> TextViewStyle {
    TextViewStyle::default()
        .with_dark(true)
        .with_foreground(solid(NOTES_TEXT).into())
        .with_muted_foreground(solid(theme::FAINT).into())
        .with_link(solid(LINK).into())
        .with_selection(theme::faded(LINK, 0x55).into())
        .with_code_background(solid(theme::HOVER).into())
        .with_border(solid(theme::LINE).into())
        .with_paragraph_gap(rems(0.6))
        .with_inline_code(HighlightStyle {
            color: Some(solid(theme::TEXT).into()),
            background_color: Some(solid(theme::HOVER).into()),
            ..HighlightStyle::default()
        })
}
