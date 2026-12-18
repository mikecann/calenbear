//! Draws parsed notes (core's `parse_notes`): paragraphs and nested bullets,
//! bold text, meeting IDs and passcodes in a fixed-width font, and links you
//! click in the text itself, with their full address in a tip.

use std::ops::Range;
use std::rc::Rc;

use calenbear_core::{NoteLine, NoteLineKind};
use gpui_kit::*;

use crate::theme::{self, solid};
use crate::ui::TipText;

pub const NOTES_TEXT: u32 = 0xC9CACF;
const NESTED_TEXT: u32 = 0xA9AAB0;
const LINK: u32 = 0x7FA7FF;
const CODE_FONT: &str = "Menlo";
/// Each nested list steps in by this much.
const INDENT: f32 = 16.;

/// The lines as elements, ids starting with `id`, stopping once about
/// `max_chars` of text is shown: a pasted document shouldn't stall a frame.
pub fn render_note_lines(
    id: &'static str,
    lines: &[NoteLine],
    max_chars: usize,
) -> Vec<AnyElement> {
    let mut shown_chars = 0;
    lines
        .iter()
        .take_while(|line| {
            let fits = shown_chars < max_chars;
            shown_chars += line.spans.iter().map(|s| s.text.len()).sum::<usize>();
            fits
        })
        .enumerate()
        .map(|(index, line)| render_line((id, index), line))
        .collect()
}

fn render_line(id: (&'static str, usize), line: &NoteLine) -> AnyElement {
    match line.kind {
        NoteLineKind::Gap => div().h(px(8.)).into_any_element(),
        NoteLineKind::Paragraph => div()
            .mt(px(2.))
            .text_color(solid(NOTES_TEXT))
            .child(render_text(id, line))
            .into_any_element(),
        NoteLineKind::Bullet { depth } => div()
            .mt(px(2.))
            .pl(px(INDENT * depth as f32))
            .flex()
            .text_color(solid(if depth == 0 { NOTES_TEXT } else { NESTED_TEXT }))
            .child(
                div()
                    .w(px(14.))
                    .flex_none()
                    .text_color(solid(theme::FAINT))
                    .child(if depth == 0 { "•" } else { "◦" }),
            )
            .child(div().flex_1().min_w_0().child(render_text(id, line)))
            .into_any_element(),
    }
}

fn render_text(id: (&'static str, usize), line: &NoteLine) -> impl IntoElement {
    let mut text = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut code_ranges: Vec<(Range<usize>, SharedString)> = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    for span in &line.spans {
        let range = text.len()..text.len() + span.text.len();
        text.push_str(&span.text);
        let style = HighlightStyle {
            color: if span.link.is_some() {
                Some(solid(LINK).into())
            } else if span.bold || span.code {
                Some(solid(theme::TEXT).into())
            } else {
                None
            },
            font_weight: span.bold.then_some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        if style != HighlightStyle::default() {
            highlights.push((range.clone(), style));
        }
        if span.code {
            code_ranges.push((range.clone(), CODE_FONT.into()));
        }
        if let Some(href) = &span.link {
            links.push((range, href.clone()));
        }
    }
    let styled = StyledText::new(text)
        .with_highlights(highlights)
        .with_font_family_overrides(code_ranges);
    let links = Rc::new(links);
    let open = links.clone();
    InteractiveText::new(id, styled)
        .on_click(
            links.iter().map(|(range, _)| range.clone()).collect(),
            move |index, _, cx| {
                if let Some((_, href)) = open.get(index) {
                    cx.open_url(href);
                }
            },
        )
        .tooltip(move |at, _, cx| {
            links
                .iter()
                .find(|(range, _)| range.contains(&at))
                .map(|(_, href)| cx.new(|_| TipText(href.clone())).into())
        })
}
