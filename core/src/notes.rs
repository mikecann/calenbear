//! An event's notes, ready to draw. Google Calendar keeps descriptions as
//! HTML (`<br />`, `<p>`, `<a href>`, `&amp;`), and Zoom and Ashby invites
//! fill them with it; other notes are plain text, sometimes with a little
//! Markdown. Both become lines of paragraphs and bullets, with bold text,
//! links, and code-like values (meeting IDs, passcodes) marked, and long bare
//! addresses shortened to what a person reads.

/// What a line of notes is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLineKind {
    Paragraph,
    /// A list item, `depth` lists in (0 for a top-level bullet).
    Bullet {
        depth: usize,
    },
    /// A blank line between paragraphs. Never first, last or doubled.
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteLine {
    pub kind: NoteLineKind,
    pub spans: Vec<NoteSpan>,
}

/// A run of a line's text in one style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteSpan {
    pub text: String,
    pub bold: bool,
    /// A value to read or type exactly: a meeting ID, passcode or PIN.
    pub code: bool,
    /// Where clicking the text goes.
    pub link: Option<String>,
}

impl NoteLine {
    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

pub fn parse_notes(raw: &str) -> Vec<NoteLine> {
    let mut lines = if looks_like_html(raw) {
        parse_html(raw)
    } else {
        parse_plain(raw)
    };
    for line in &mut lines {
        mark_codes(line);
    }
    lines
}

/// Where a copy control's link points: clicking it copies `value` rather
/// than opening anything.
pub const COPY_SCHEME: &str = "calenbear-copy:";

/// The notes as Markdown, for a text view that draws, selects and copies
/// it. Text is escaped so nothing in it reads as Markdown by accident, and
/// each meeting ID or passcode is followed by a ⧉ that copies it.
pub fn notes_to_markdown(lines: &[NoteLine]) -> String {
    let mut out = String::new();
    let mut last_kind: Option<NoteLineKind> = None;
    for line in lines {
        let is_bullet = matches!(line.kind, NoteLineKind::Bullet { .. });
        match (last_kind, line.kind) {
            (_, NoteLineKind::Gap) => {}
            (None, _) => {}
            (Some(NoteLineKind::Gap), _) => out.push_str("\n\n"),
            // Into or out of a list takes a blank line, or the paragraph
            // runs on into the list item.
            (Some(NoteLineKind::Bullet { .. }), _) if !is_bullet => out.push_str("\n\n"),
            (Some(NoteLineKind::Paragraph), _) if is_bullet => out.push_str("\n\n"),
            (Some(NoteLineKind::Paragraph), _) => out.push_str("  \n"),
            (Some(_), _) => out.push('\n'),
        }
        match line.kind {
            NoteLineKind::Gap => {}
            NoteLineKind::Bullet { depth } => {
                out.push_str(&"  ".repeat(depth));
                out.push_str("- ");
                push_spans_as_markdown(&mut out, &line.spans);
            }
            NoteLineKind::Paragraph => {
                let start = out.len();
                push_spans_as_markdown(&mut out, &line.spans);
                escape_line_start(&mut out, start);
            }
        }
        if line.kind != NoteLineKind::Gap || last_kind.is_some() {
            last_kind = Some(line.kind);
        }
    }
    out
}

/// The value a copy control's link carries, or `None` for a real link.
pub fn read_copy_link(href: &str) -> Option<String> {
    let encoded = href.strip_prefix(COPY_SCHEME)?;
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| encoded.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

fn make_copy_link(value: &str) -> String {
    let mut href = String::from(COPY_SCHEME);
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() {
            href.push(byte as char);
        } else {
            href.push_str(&format!("%{byte:02X}"));
        }
    }
    href
}

fn push_spans_as_markdown(out: &mut String, spans: &[NoteSpan]) {
    for span in spans {
        // Markdown's markers can't hug spaces, so they go inside them.
        let text = span.text.as_str();
        let lead = &text[..text.len() - text.trim_start().len()];
        let trail = &text[text.trim_end().len()..];
        let inner = text.trim();
        out.push_str(lead);
        if inner.is_empty() {
            continue;
        }
        let mut shown = if span.code {
            format_code(inner)
        } else {
            escape_markdown(inner)
        };
        if span.bold {
            shown = format!("**{shown}**");
        }
        match (&span.link, span.code) {
            (Some(href), _) => out.push_str(&format!("[{shown}](<{}>)", escape_href(href))),
            (None, true) => out.push_str(&format!("{shown} [⧉](<{}>)", make_copy_link(inner))),
            (None, false) => out.push_str(&shown),
        }
        out.push_str(trail);
    }
}

fn format_code(text: &str) -> String {
    let fence = if text.contains('`') { "``" } else { "`" };
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '~' | '|' | '&' | '!'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A paragraph starting `- `, `+ ` or `1. ` would be a list.
fn escape_line_start(out: &mut String, start: usize) {
    let line = &out[start..];
    if line.starts_with("- ") || line.starts_with("+ ") {
        out.insert(start, '\\');
        return;
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && matches!(line[digits..].chars().next(), Some('.' | ')')) {
        out.insert(start + digits, '\\');
    }
}

fn escape_href(href: &str) -> String {
    href.replace('<', "%3C")
        .replace('>', "%3E")
        .replace(' ', "%20")
}

/// Every link in the notes, in reading order.
pub fn list_note_links(lines: &[NoteLine]) -> impl Iterator<Item = &str> {
    lines
        .iter()
        .flat_map(|line| &line.spans)
        .filter_map(|span| span.link.as_deref())
}

/// An address as a person reads it: no scheme, `www.`, query or fragment,
/// and cut after its first folder when it's long.
pub fn shorten_link(href: &str) -> String {
    const MAX_CHARS: usize = 40;
    let rest = ["https://", "http://", "mailto:"]
        .iter()
        .find_map(|scheme| href.strip_prefix(scheme))
        .unwrap_or(href);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.trim_end_matches('/').trim_start_matches("www.");
    if rest.chars().count() <= MAX_CHARS {
        return rest.to_string();
    }
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or(rest);
    match parts.next() {
        Some(folder) if host.len() + folder.len() < MAX_CHARS => format!("{host}/{folder}/…"),
        _ => format!("{host}/…"),
    }
}

/// What went wrong drawing some notes, as counts only: the check that runs
/// on real calendars (`CALENBEAR_NOTES_CHECK`) reports these, so nobody
/// has to see the notes to know they read right.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoteProblems {
    pub links: usize,
    /// Web addresses shown as plain text instead of a link.
    pub unlinked_addresses: usize,
    /// HTML tags (`<br>`, `</p>`) shown as text.
    pub leftover_tags: usize,
    /// Entities (`&amp;`, `&nbsp;`) shown undecoded.
    pub leftover_entities: usize,
}

pub fn find_note_problems(lines: &[NoteLine]) -> NoteProblems {
    let mut problems = NoteProblems::default();
    for span in lines.iter().flat_map(|line| &line.spans) {
        if span.link.is_some() {
            problems.links += 1;
            continue;
        }
        let text = span.text.as_str();
        problems.unlinked_addresses +=
            text.matches("http://").count() + text.matches("https://").count();
        problems.leftover_tags += text
            .match_indices('<')
            .filter(|(at, _)| {
                let after = &text[at + 1..];
                after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/')
                    && after.contains('>')
            })
            .count();
        problems.leftover_entities += ["&amp;", "&nbsp;", "&lt;", "&gt;", "&quot;", "&#"]
            .iter()
            .map(|entity| text.matches(entity).count())
            .sum::<usize>();
    }
    problems
}

fn looks_like_html(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    [
        "<br", "<p>", "<p ", "</p>", "<a ", "</a>", "<div", "<li>", "<ul>", "<b>", "<strong>",
        "<span", "&amp;", "&nbsp;",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

/// Collects spans into lines, keeping the line rules in one place: blank
/// and rule-only lines go, gaps never double up, and a line's ends are
/// trimmed.
struct LineBuilder {
    lines: Vec<NoteLine>,
    kind: NoteLineKind,
    spans: Vec<NoteSpan>,
}

impl LineBuilder {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            kind: NoteLineKind::Paragraph,
            spans: Vec::new(),
        }
    }

    fn has_text(&self) -> bool {
        self.spans.iter().any(|span| !span.text.trim().is_empty())
    }

    /// Ends the line being built, if it has any text. An empty one keeps
    /// its kind, so a paragraph inside a list item stays on its bullet.
    fn break_line(&mut self) {
        if !self.has_text() {
            self.spans.clear();
            return;
        }
        let mut spans = std::mem::take(&mut self.spans);
        if let Some(last) = spans.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        spans.retain(|span| !span.text.is_empty());
        let line = NoteLine {
            kind: self.kind,
            spans,
        };
        self.kind = NoteLineKind::Paragraph;
        if !is_rule(&line.text()) {
            self.lines.push(line);
        }
    }

    fn start_line(&mut self, kind: NoteLineKind) {
        self.break_line();
        self.kind = kind;
    }

    fn gap(&mut self) {
        self.break_line();
        if self
            .lines
            .last()
            .is_some_and(|line| line.kind != NoteLineKind::Gap)
        {
            self.lines.push(NoteLine {
                kind: NoteLineKind::Gap,
                spans: Vec::new(),
            });
        }
    }

    fn push(&mut self, text: &str, bold: bool, link: Option<&str>) {
        let text = if self.has_text() {
            text
        } else {
            text.trim_start()
        };
        if text.is_empty() {
            return;
        }
        if let Some(last) = self
            .spans
            .last_mut()
            .filter(|last| last.bold == bold && !last.code && last.link.as_deref() == link)
        {
            last.text.push_str(text);
            return;
        }
        self.spans.push(NoteSpan {
            text: text.to_string(),
            bold,
            code: false,
            link: link.map(str::to_string),
        });
    }

    /// `text` with any bare web addresses in it made into links.
    fn push_with_links(&mut self, text: &str, bold: bool) {
        let mut rest = text;
        while let Some(start) = find_address_start(rest) {
            self.push(&rest[..start], bold, None);
            let after = &rest[start..];
            let end = find_address_end(after);
            let href = &after[..end];
            self.push(&shorten_link(href), bold, Some(href));
            rest = &after[end..];
        }
        self.push(rest, bold, None);
    }

    fn finish(mut self) -> Vec<NoteLine> {
        self.break_line();
        while self
            .lines
            .last()
            .is_some_and(|line| line.kind == NoteLineKind::Gap)
        {
            self.lines.pop();
        }
        self.lines
    }
}

/// Google Meet's `-::~:~::~` rules and the like.
fn is_rule(text: &str) -> bool {
    let text = text.trim();
    text.len() >= 4
        && text
            .chars()
            .all(|c| matches!(c, '-' | ':' | '~' | '_' | '=' | '*'))
}

fn find_address_start(text: &str) -> Option<usize> {
    ["https://", "http://"]
        .iter()
        .filter_map(|scheme| text.find(scheme))
        .min()
}

/// Where an address starting `text` ends: at a space or quote, without the
/// full stop or comma after it, or a bracket closing around it.
fn find_address_end(text: &str) -> usize {
    let mut end = text
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        .unwrap_or(text.len());
    loop {
        let address = &text[..end];
        let trailing = address.chars().last();
        let closes_outer_bracket =
            trailing == Some(')') && address.matches(')').count() > address.matches('(').count();
        let is_punctuation = matches!(
            trailing,
            Some('.' | ',' | ';' | ':' | '!' | '?' | '\'' | ']')
        );
        if !(closes_outer_bracket || is_punctuation) {
            return end;
        }
        end -= 1;
    }
}

fn parse_html(raw: &str) -> Vec<NoteLine> {
    let mut out = LineBuilder::new();
    let mut list_depth = 0usize;
    let mut bold_depth = 0usize;
    // The open link's address, and the line and span its text starts at, to
    // show the address shortened when that text is the address itself.
    let mut open_link: Option<(String, usize, usize)> = None;
    // Inside `<style>` or `<script>`, whose text is never shown.
    let mut hidden_until: Option<&str> = None;
    let mut rest = raw;
    loop {
        let start = rest.find('<').unwrap_or(rest.len());
        if hidden_until.is_none() {
            push_html_text(&mut out, &rest[..start], bold_depth > 0, open_link.as_ref());
        }
        if start == rest.len() {
            break;
        }
        let Some(end) = rest[start..].find('>') else {
            if hidden_until.is_none() {
                push_html_text(&mut out, &rest[start..], bold_depth > 0, open_link.as_ref());
            }
            break;
        };
        let tag = &rest[start + 1..start + end];
        rest = &rest[start + end + 1..];
        let name = tag_name(tag);
        let closes = tag.starts_with('/');
        if let Some(hidden) = hidden_until {
            if closes && name == hidden {
                hidden_until = None;
            }
            continue;
        }
        match name.as_str() {
            "style" | "script" | "head" | "title" if !closes => {
                hidden_until = Some(match name.as_str() {
                    "style" => "style",
                    "script" => "script",
                    "head" => "head",
                    _ => "title",
                });
            }
            "br" if out.has_text() => out.break_line(),
            "br" => out.gap(),
            // An empty paragraph is a blank line, as Ashby uses them.
            "p" if closes && !out.has_text() => out.gap(),
            "p" | "div" | "tr" | "table" => out.break_line(),
            "ul" | "ol" if !closes => {
                out.break_line();
                list_depth += 1;
            }
            "ul" | "ol" => {
                out.break_line();
                list_depth = list_depth.saturating_sub(1);
            }
            "li" if !closes => out.start_line(NoteLineKind::Bullet {
                depth: list_depth.saturating_sub(1),
            }),
            "li" => out.break_line(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                out.break_line();
                bold_depth = if closes {
                    bold_depth.saturating_sub(1)
                } else {
                    bold_depth + 1
                };
            }
            "b" | "strong" if !closes => bold_depth += 1,
            "b" | "strong" => bold_depth = bold_depth.saturating_sub(1),
            "a" if !closes => {
                open_link = find_href(tag)
                    .map(|href| decode_entities(&href))
                    .filter(|href| is_followable(href))
                    .map(|href| (href, out.lines.len(), out.spans.len()));
            }
            "a" => {
                if let Some((href, line, span)) = open_link.take() {
                    close_link(&mut out, &href, line, span, bold_depth > 0);
                }
            }
            _ => {}
        }
    }
    out.finish()
}

/// Text between tags: entities decoded, runs of spaces made one, line
/// breaks kept (some notes mix HTML with plain lines), and bare addresses
/// linked when it isn't inside a link already.
fn push_html_text(
    out: &mut LineBuilder,
    raw: &str,
    bold: bool,
    open_link: Option<&(String, usize, usize)>,
) {
    let text = decode_entities(raw);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.break_line();
        }
        let line = collapse_spaces(line);
        match open_link {
            Some((href, ..)) => out.push(&line, bold, Some(href)),
            None => out.push_with_links(&line, bold),
        }
    }
}

/// When a link's text is its address (or it has none), shows the address
/// shortened instead.
fn close_link(out: &mut LineBuilder, href: &str, line: usize, span: usize, bold: bool) {
    let still_on_its_line = out.lines.len() == line && span <= out.spans.len();
    if !still_on_its_line {
        return;
    }
    let text: String = out.spans[span..].iter().map(|s| s.text.as_str()).collect();
    let text = text.trim();
    let says_address = text.is_empty()
        || text.starts_with("http")
        || (text.contains('.') && !text.contains(' ') && href.contains(text));
    if says_address {
        out.spans.truncate(span);
        out.push(&shorten_link(href), bold, Some(href));
    }
}

fn is_followable(href: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| href.starts_with(scheme))
}

fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut was_space = false;
    for c in text.chars() {
        let is_space = c.is_whitespace();
        if !(is_space && was_space) {
            out.push(if is_space { ' ' } else { c });
        }
        was_space = is_space;
    }
    out
}

/// "p" for `<p class="x">`, `</p>` and `<p/>`.
fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('/')
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn find_href(tag: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find("href=")? + "href=".len();
    let value = &tag[at..];
    let quote = value.chars().next()?;
    if quote == '"' || quote == '\'' {
        let inner = &value[1..];
        inner.find(quote).map(|end| inner[..end].to_string())
    } else {
        Some(value.split_whitespace().next()?.to_string())
    }
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let decoded = after.find(';').filter(|semi| *semi <= 10).and_then(|semi| {
            let entity = &after[1..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            ch.map(|ch| (ch, semi))
        });
        match decoded {
            Some((ch, semi)) => {
                out.push(ch);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Plain notes, line by line, with the Markdown people type into them:
/// `- ` bullets (indented for depth), `# ` headings, `**bold**` and
/// `[text](address)`.
fn parse_plain(raw: &str) -> Vec<NoteLine> {
    let mut out = LineBuilder::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            out.gap();
            continue;
        }
        let indent: usize = line
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let text = line.trim();
        let bullet = ["- ", "* ", "+ ", "• ", "· "]
            .iter()
            .find_map(|marker| text.strip_prefix(marker));
        let heading = text
            .trim_start_matches('#')
            .strip_prefix(' ')
            .filter(|_| text.starts_with('#'));
        match (bullet, heading) {
            (Some(item), _) => {
                out.start_line(NoteLineKind::Bullet { depth: indent / 2 });
                push_markdown(&mut out, item, false);
            }
            (None, Some(heading)) => {
                out.start_line(NoteLineKind::Paragraph);
                push_markdown(&mut out, heading, true);
            }
            (None, None) => {
                out.start_line(NoteLineKind::Paragraph);
                push_markdown(&mut out, text, false);
            }
        }
        out.break_line();
    }
    out.finish()
}

fn push_markdown(out: &mut LineBuilder, text: &str, bold: bool) {
    let mut is_bold = bold;
    let mut rest = text;
    loop {
        let next = [rest.find("**"), find_markdown_link(rest).map(|link| link.0)]
            .into_iter()
            .flatten()
            .min();
        let Some(at) = next else {
            out.push_with_links(rest, is_bold);
            return;
        };
        out.push_with_links(&rest[..at], is_bold);
        let after = &rest[at..];
        if let Some(stripped) = after.strip_prefix("**") {
            // Only a pair of ** makes bold; a lone one is just text.
            if is_bold != bold || stripped.contains("**") {
                is_bold = !is_bold;
            } else {
                out.push("**", is_bold, None);
            }
            rest = stripped;
        } else if let Some((_, label, href, end)) = find_markdown_link(after) {
            out.push(label, is_bold, Some(href));
            rest = &after[end..];
        } else {
            out.push_with_links(after, is_bold);
            return;
        }
    }
}

/// The first `[label](address)` in `text`: where it starts, its label, its
/// address and where it ends.
fn find_markdown_link(text: &str) -> Option<(usize, &str, &str, usize)> {
    let mut from = 0;
    while let Some(open) = text[from..].find('[').map(|i| i + from) {
        let found = text[open..].find("](").and_then(|mid| {
            let label = &text[open + 1..open + mid];
            let href_start = open + mid + 2;
            let close = text[href_start..].find(')')? + href_start;
            let href = &text[href_start..close];
            (is_followable(href) && !label.contains('[') && !label.is_empty()).then_some((
                open,
                label,
                href,
                close + 1,
            ))
        });
        if found.is_some() {
            return found;
        }
        from = open + 1;
    }
    None
}

/// Marks the values after "Meeting ID:", "Passcode:", "PIN:" and the like,
/// when they're short enough to be a value and not a sentence.
fn mark_codes(line: &mut NoteLine) {
    const LABELS: [&str; 6] = [
        "meeting id:",
        "webinar id:",
        "passcode:",
        "password:",
        "access code:",
        "pin:",
    ];
    let text = line.text();
    let lower = text.to_ascii_lowercase();
    let mut codes = Vec::new();
    for label in LABELS {
        let mut from = 0;
        while let Some(at) = lower[from..].find(label).map(|i| i + from) {
            from = at + label.len();
            let starts_word = lower[..at]
                .chars()
                .last()
                .is_none_or(|c| !c.is_alphanumeric());
            if !starts_word {
                continue;
            }
            let value_start = from + (text[from..].len() - text[from..].trim_start().len());
            let value_end = text[value_start..]
                .find(['(', '|', ',', ';', '\n'])
                .map_or(text.len(), |i| i + value_start);
            let value = text[value_start..value_end].trim_end();
            let is_value = !value.is_empty()
                && value.chars().count() <= 24
                && value.split_whitespace().count() <= 4;
            if is_value {
                codes.push(value_start..value_start + value.len());
            }
        }
    }
    if codes.is_empty() {
        return;
    }
    let mut spans = Vec::new();
    let mut offset = 0;
    for span in line.spans.drain(..) {
        let span_end = offset + span.text.len();
        let mut cuts: Vec<usize> = codes
            .iter()
            .flat_map(|code| [code.start, code.end])
            .filter(|cut| *cut > offset && *cut < span_end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        let mut piece_start = offset;
        for piece_end in cuts.into_iter().chain([span_end]) {
            let in_code = codes
                .iter()
                .any(|code| code.start <= piece_start && piece_end <= code.end);
            spans.push(NoteSpan {
                text: span.text[piece_start - offset..piece_end - offset].to_string(),
                code: span.code || (in_code && span.link.is_none()),
                ..span.clone()
            });
            piece_start = piece_end;
        }
        offset = span_end;
    }
    line.spans = spans;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> NoteSpan {
        NoteSpan {
            text: text.into(),
            ..NoteSpan::default()
        }
    }

    fn bold(text: &str) -> NoteSpan {
        NoteSpan {
            bold: true,
            ..plain(text)
        }
    }

    fn code(text: &str) -> NoteSpan {
        NoteSpan {
            code: true,
            ..plain(text)
        }
    }

    fn link(text: &str, href: &str) -> NoteSpan {
        NoteSpan {
            link: Some(href.into()),
            ..plain(text)
        }
    }

    fn paragraph(spans: Vec<NoteSpan>) -> NoteLine {
        NoteLine {
            kind: NoteLineKind::Paragraph,
            spans,
        }
    }

    fn bullet(depth: usize, spans: Vec<NoteSpan>) -> NoteLine {
        NoteLine {
            kind: NoteLineKind::Bullet { depth },
            spans,
        }
    }

    fn gap() -> NoteLine {
        NoteLine {
            kind: NoteLineKind::Gap,
            spans: Vec::new(),
        }
    }

    #[test]
    fn plain_notes_keep_their_lines() {
        assert_eq!(
            parse_notes("  Bring the cake\n\n\n\nand candles  "),
            vec![
                paragraph(vec![plain("Bring the cake")]),
                gap(),
                paragraph(vec![plain("and candles")]),
            ]
        );
    }

    #[test]
    fn a_zoom_invite_has_a_short_link_and_marked_codes() {
        let raw = "This is a Zoom meeting. Click this link to join: <a href=\"https://zoom.example/j/1?pwd=a&amp;b\">https://zoom.example/j/1?pwd=a&amp;b</a><br />Meeting ID: 869 0000 0001<br />Passcode: x&amp;y (desktop) | 555 (dial-in)<br /><br />After";
        assert_eq!(
            parse_notes(raw),
            vec![
                paragraph(vec![
                    plain("This is a Zoom meeting. Click this link to join: "),
                    link("zoom.example/j/1", "https://zoom.example/j/1?pwd=a&b"),
                ]),
                paragraph(vec![plain("Meeting ID: "), code("869 0000 0001")]),
                paragraph(vec![
                    plain("Passcode: "),
                    code("x&y"),
                    plain(" (desktop) | 555 (dial-in)"),
                ]),
                gap(),
                paragraph(vec![plain("After")]),
            ]
        );
    }

    #[test]
    fn a_named_link_keeps_its_name() {
        let raw = "<p><strong>Candidate:</strong> <span>Sam</span> (<a href=\"https://linkedin.example/in/sam\" target=\"_blank\">LinkedIn</a>)</p>";
        assert_eq!(
            parse_notes(raw),
            vec![paragraph(vec![
                bold("Candidate:"),
                plain(" Sam ("),
                link("LinkedIn", "https://linkedin.example/in/sam"),
                plain(")"),
            ])]
        );
    }

    #[test]
    fn nested_lists_keep_their_depth() {
        let raw = "<p></p><p><strong>Agenda:</strong></p><ul><li><p>1:00 PM - Coding</p><ul><li><p>Alex (<a href=\"https://l.example/alex\">LinkedIn</a>)</p></li></ul></li><li><p>2:00 PM - Lunch</p></li></ul>";
        assert_eq!(
            parse_notes(raw),
            vec![
                paragraph(vec![bold("Agenda:")]),
                bullet(0, vec![plain("1:00 PM - Coding")]),
                bullet(
                    1,
                    vec![
                        plain("Alex ("),
                        link("LinkedIn", "https://l.example/alex"),
                        plain(")"),
                    ]
                ),
                bullet(0, vec![plain("2:00 PM - Lunch")]),
            ]
        );
    }

    #[test]
    fn google_meet_rules_go_and_bare_addresses_link() {
        let raw = "Join&nbsp;with Google Meet: https://meet.example/abc.<br><br>-::~:~::~:~:~:~::~:~::-<br>Don&#39;t edit";
        assert_eq!(
            parse_notes(raw),
            vec![
                paragraph(vec![
                    plain("Join with Google Meet: "),
                    link("meet.example/abc", "https://meet.example/abc"),
                    plain("."),
                ]),
                gap(),
                paragraph(vec![plain("Don't edit")]),
            ]
        );
    }

    #[test]
    fn markdown_reads_as_markdown() {
        let raw = "# Plan\n- see **the doc** [here](https://docs.example/a)\n  - and (https://x.example/b)\nA lone ** stays";
        assert_eq!(
            parse_notes(raw),
            vec![
                paragraph(vec![bold("Plan")]),
                bullet(
                    0,
                    vec![
                        plain("see "),
                        bold("the doc"),
                        plain(" "),
                        link("here", "https://docs.example/a"),
                    ]
                ),
                bullet(
                    1,
                    vec![
                        plain("and ("),
                        link("x.example/b", "https://x.example/b"),
                        plain(")"),
                    ]
                ),
                paragraph(vec![plain("A lone ** stays")]),
            ]
        );
    }

    #[test]
    fn styles_and_unsafe_links_are_dropped() {
        let raw = "<style>p{color:red}</style><p>Hi <a href=\"javascript:alert(1)\">there</a></p>";
        assert_eq!(parse_notes(raw), vec![paragraph(vec![plain("Hi there")])]);
    }

    #[test]
    fn problems_are_counted_not_shown() {
        let fine = parse_notes("<p>See https://a.example/x &amp; <b>b</b></p>");
        assert_eq!(
            find_note_problems(&fine),
            NoteProblems {
                links: 1,
                ..NoteProblems::default()
            }
        );
        let broken = vec![paragraph(vec![plain("go to https://a.example <br> &amp;")])];
        assert_eq!(
            find_note_problems(&broken),
            NoteProblems {
                links: 0,
                unlinked_addresses: 1,
                leftover_tags: 1,
                leftover_entities: 1,
            }
        );
    }

    #[test]
    fn notes_become_safe_markdown() {
        let lines = parse_notes(
            "<p><strong>Agenda:</strong> 1 * 2</p><ul><li>Sam (<a href=\"https://l.example/s\">LinkedIn</a>)<ul><li>[x]</li></ul></li></ul><p>Meeting ID: 86 9</p><p>Passcode: a&amp;b</p><br><p>- not a list</p>",
        );
        assert_eq!(
            notes_to_markdown(&lines),
            "**Agenda:** 1 \\* 2\n\n- Sam ([LinkedIn](<https://l.example/s>))\n  - \\[x\\]\n\nMeeting ID: `86 9` [⧉](<calenbear-copy:86%209>)  \nPasscode: `a&b` [⧉](<calenbear-copy:a%26b>)\n\n\\- not a list"
        );
        assert_eq!(
            read_copy_link("calenbear-copy:a%26b").as_deref(),
            Some("a&b")
        );
        assert_eq!(read_copy_link("https://x.example"), None);
    }

    #[test]
    fn a_stray_angle_bracket_survives() {
        assert_eq!(
            parse_notes("a < b and c > d"),
            vec![paragraph(vec![plain("a < b and c > d")])]
        );
    }

    #[test]
    fn a_long_sentence_after_a_label_is_not_a_code() {
        let line = &parse_notes("Password: ask Sam for it on the day before the meeting")[0];
        assert!(line.spans.iter().all(|span| !span.code));
    }

    #[test]
    fn long_addresses_are_cut_after_their_first_folder() {
        assert_eq!(
            shorten_link("https://hiring.example/interview-briefings/88cb7ac2-6aca-4720-8c14"),
            "hiring.example/interview-briefings/…"
        );
        assert_eq!(
            shorten_link("https://www.example.com/a/?x=1"),
            "example.com/a"
        );
    }
}
