/// An event's notes as plain text. Google Calendar keeps descriptions as
/// HTML (`<br />`, `<p>`, `<a href>`, `&amp;`), and Zoom and Ashby invites
/// fill them with it, so tags become line breaks and bullets, a link keeps
/// its address, and entities are decoded. Plain notes pass through, tidied.
pub fn notes_to_plain_text(raw: &str) -> String {
    let text = if looks_like_html(raw) {
        strip_html(raw)
    } else {
        raw.to_string()
    };
    tidy_lines(&text)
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

fn strip_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    // The open link's address and where its text starts in `out`, to say the
    // address after the text when the text isn't the address already.
    let mut open_link: Option<(String, usize)> = None;
    let mut rest = raw;
    while let Some(start) = rest.find('<') {
        out.push_str(&decode_entities(&rest[..start]));
        let Some(end) = rest[start..].find('>') else {
            out.push_str(&decode_entities(&rest[start..]));
            rest = "";
            break;
        };
        let tag = &rest[start + 1..start + end];
        rest = &rest[start + end + 1..];
        let name = tag_name(tag);
        match name.as_str() {
            "br" => out.push('\n'),
            // A block starts on a line of its own, but doesn't make a blank
            // one, and a paragraph inside a list item stays on its bullet.
            "p" | "div" | "ul" | "ol" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if !out.ends_with('\n') && !out.ends_with("• ") {
                    out.push('\n');
                }
            }
            "li" if !tag.starts_with('/') => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("• ");
            }
            "a" if !tag.starts_with('/') => {
                open_link = find_href(tag).map(|href| (decode_entities(&href), out.len()));
            }
            "a" => {
                if let Some((href, text_start)) = open_link.take() {
                    let text = out[text_start..].trim().to_string();
                    let says_address = text.is_empty()
                        || text == href
                        || href.ends_with(&text)
                        || text.starts_with("http");
                    if text.is_empty() {
                        out.push_str(&href);
                    } else if !says_address && href.starts_with("http") {
                        out.push_str(&format!(" ({href})"));
                    }
                }
            }
            _ => {}
        }
    }
    out.push_str(&decode_entities(rest));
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

/// Trims each line, drops Google Meet's `-::~:~::~` rules, and keeps at
/// most one blank line in a row.
fn tidy_lines(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        let is_rule = line.len() >= 4
            && line
                .chars()
                .all(|c| matches!(c, '-' | ':' | '~' | '_' | '='));
        if is_rule {
            continue;
        }
        if line.is_empty() && lines.last().is_none_or(|last| last.is_empty()) {
            continue;
        }
        lines.push(line);
    }
    while lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_notes_pass_through() {
        assert_eq!(
            notes_to_plain_text("  Bring the cake\n\n\n\nand candles  "),
            "Bring the cake\n\nand candles"
        );
    }

    #[test]
    fn a_zoom_invite_reads_as_lines() {
        let raw = "This is a Zoom meeting. Click this link to join: <a href=\"https://zoom.example/j/1?pwd=a&amp;b\">https://zoom.example/j/1?pwd=a&amp;b</a><br />Meeting ID: 1<br />Passcode: x &amp; y";
        assert_eq!(
            notes_to_plain_text(raw),
            "This is a Zoom meeting. Click this link to join: https://zoom.example/j/1?pwd=a&b\nMeeting ID: 1\nPasscode: x & y"
        );
    }

    #[test]
    fn a_named_link_keeps_its_address() {
        let raw = "<p><strong>Candidate:</strong> <span>Sam</span> (<a href=\"https://linkedin.example/in/sam\" target=\"_blank\">LinkedIn</a>)</p>";
        assert_eq!(
            notes_to_plain_text(raw),
            "Candidate: Sam (LinkedIn (https://linkedin.example/in/sam))"
        );
    }

    #[test]
    fn lists_become_bullets() {
        let raw = "<p>Agenda:</p><ul><li><p>12:15 PM - Lunch</p></li><li><p>1:00 PM - Coding</p></li></ul>";
        assert_eq!(
            notes_to_plain_text(raw),
            "Agenda:\n• 12:15 PM - Lunch\n• 1:00 PM - Coding"
        );
    }

    #[test]
    fn google_meet_rules_and_entities_go() {
        let raw = "Join&nbsp;with Google Meet: https://meet.example/abc<br><br>-::~:~::~:~:~:~::~:~::-<br>Don&#39;t edit";
        assert_eq!(
            notes_to_plain_text(raw),
            "Join with Google Meet: https://meet.example/abc\n\nDon't edit"
        );
    }

    #[test]
    fn a_stray_angle_bracket_survives() {
        assert_eq!(notes_to_plain_text("a < b and c > d"), "a < b and c > d");
    }
}
