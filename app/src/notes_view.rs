//! Draws parsed notes (core's `parse_notes`) through the kit's text view, as
//! HTML (escaping it is simple, where Markdown reads dashes, `$$` and
//! indents as syntax), so they can be selected and copied (⌘C) like any
//! text: paragraphs and nested bullets, bold, meeting IDs and passcodes as
//! code with a ⧉ that copies them, and links that open in the browser.

use calenbear_core::{notes_to_html, read_copy_link, NoteLine, COPY_ICON};
use gpui_kit::base::{input::Copy, TextSelection, TextView, TextViewStyle};
use gpui_kit::*;

use crate::theme::{self, solid};

pub const NOTES_TEXT: u32 = 0xC9CACF;
const LINK: u32 = 0x7FA7FF;

/// The notes, ids from `id`, cut after about `max_chars` of text (a pasted
/// document shouldn't stall a frame). `on_copy` hears each value a ⧉ copied.
/// `on_hover` hears what the link under the pointer does ("Copy 869 0000
/// 0001", or its full address), and `None` when the pointer leaves it.
pub fn render_notes(
    id: impl Into<ElementId>,
    lines: &[NoteLine],
    max_chars: usize,
    on_copy: impl Fn(String, &mut Window, &mut App) + Send + Sync + 'static,
    on_hover: impl Fn(Option<String>, &mut Window, &mut App) + Send + Sync + 'static,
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
    TextView::html(id, notes_to_html(&shown))
        .selectable(true)
        .style(notes_style())
        .on_link_click(move |href, click, window, cx| {
            // Left clicks only: a right click shouldn't open or copy.
            if let ClickEvent::Mouse(click) = click {
                if click.up.button != MouseButton::Left {
                    return;
                }
            }
            match read_copy_link(href) {
                Some(value) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    on_copy(value, window, cx);
                }
                None => cx.open_url(href),
            }
        })
        .on_link_hover(move |href, window, cx| {
            on_hover(href.map(|href| describe_link(href)), window, cx)
        })
}

/// What clicking a link in the notes does, for showing while it's hovered.
pub fn describe_link(href: &str) -> String {
    match read_copy_link(href) {
        Some(value) => format!("Copy {value}"),
        None => href.to_string(),
    }
}

/// For the panel showing notes (it's what has the focus when ⌘C comes, so
/// it sees the copy before the window's root does): copies the selection
/// without the ⧉s, which are text in the view but not in the notes.
pub fn copy_without_icons(_: &Copy, window: &mut Window, cx: &mut App) {
    let selected = TextSelection::selected_text(window, cx);
    if selected.contains(COPY_ICON) {
        let cleaned = selected.replace(&format!(" {COPY_ICON}"), "");
        cx.write_to_clipboard(ClipboardItem::new_string(cleaned.trim().to_string()));
        cx.stop_propagation();
    }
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
