//! Markdown to HTML, for the prose in a rendered notebook.
//!
//! The subset a notebook's prose uses: headings, paragraphs, bulleted and
//! numbered lists, block quotes, fenced code, horizontal rules, and inline
//! code, bold, italics, and links. Everything is escaped, so a cell's prose
//! can never inject markup into the page, and a link must be `http`, `https`,
//! a fragment, or a relative path — never `javascript:`.

/// Render markdown as HTML.
pub fn to_html(source: &str) -> String {
    let lines = source.replace("\r\n", "\n");
    let lines = lines.lines().collect::<Vec<_>>();
    let mut out = String::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        if let Some(fence) = trimmed.strip_prefix("```") {
            let language = fence.trim();
            let mut code = Vec::new();
            index += 1;
            while index < lines.len() && !lines[index].trim_start().starts_with("```") {
                code.push(lines[index]);
                index += 1;
            }
            index += 1;
            let class = if language.is_empty() {
                String::new()
            } else {
                format!(" class=\"language-{}\"", escape(language))
            };
            out.push_str(&format!(
                "<pre><code{class}>{}</code></pre>\n",
                escape(&code.join("\n"))
            ));
            continue;
        }
        if let Some(level) = heading_level(trimmed) {
            let text = trimmed[level..].trim();
            out.push_str(&format!("<h{level}>{}</h{level}>\n", inline(text)));
            index += 1;
            continue;
        }
        if matches!(trimmed, "---" | "***" | "___") {
            out.push_str("<hr>\n");
            index += 1;
            continue;
        }
        if trimmed.starts_with('>') {
            let mut quoted = Vec::new();
            while index < lines.len() && lines[index].trim_start().starts_with('>') {
                let inner = lines[index].trim_start()[1..]
                    .strip_prefix(' ')
                    .unwrap_or(&lines[index].trim_start()[1..]);
                quoted.push(inner.to_string());
                index += 1;
            }
            out.push_str(&format!(
                "<blockquote>\n{}</blockquote>\n",
                to_html(&quoted.join("\n"))
            ));
            continue;
        }
        if bullet(trimmed).is_some() || numbered(trimmed).is_some() {
            let ordered = numbered(trimmed).is_some();
            let tag = if ordered { "ol" } else { "ul" };
            out.push_str(&format!("<{tag}>\n"));
            while index < lines.len() {
                let item = lines[index].trim();
                let text = if ordered {
                    numbered(item)
                } else {
                    bullet(item)
                };
                let Some(text) = text else {
                    break;
                };
                // A following indented line continues the item.
                let mut text = text.to_string();
                index += 1;
                while index < lines.len()
                    && lines[index].starts_with("  ")
                    && !lines[index].trim().is_empty()
                    && bullet(lines[index].trim()).is_none()
                    && numbered(lines[index].trim()).is_none()
                {
                    text.push(' ');
                    text.push_str(lines[index].trim());
                    index += 1;
                }
                out.push_str(&format!("<li>{}</li>\n", inline(&text)));
            }
            out.push_str(&format!("</{tag}>\n"));
            continue;
        }
        // A paragraph runs until a blank line or another kind of block.
        let mut paragraph = vec![trimmed];
        index += 1;
        while index < lines.len() {
            let next = lines[index].trim();
            if next.is_empty()
                || next.starts_with("```")
                || next.starts_with('>')
                || heading_level(next).is_some()
                || bullet(next).is_some()
                || numbered(next).is_some()
            {
                break;
            }
            paragraph.push(next);
            index += 1;
        }
        out.push_str(&format!("<p>{}</p>\n", inline(&paragraph.join(" "))));
    }
    out
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.chars().take_while(|ch| *ch == '#').count();
    ((1..=6).contains(&level) && line[level..].starts_with(' ')).then_some(level)
}

fn bullet(line: &str) -> Option<&str> {
    line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
}

fn numbered(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    line[digits..].strip_prefix(". ")
}

/// Inline markup: code spans first, so nothing inside one is interpreted;
/// then links, bold, and italics. The text between is escaped.
fn inline(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '`' {
            if let Some(end) = find(&chars, index + 1, &['`']) {
                let code = chars[index + 1..end].iter().collect::<String>();
                out.push_str(&format!("<code>{}</code>", escape(&code)));
                index = end + 1;
                continue;
            }
        }
        if ch == '[' {
            if let Some(close) = find(&chars, index + 1, &[']']) {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(end) = closing_paren(&chars, close + 2) {
                        let label = chars[index + 1..close].iter().collect::<String>();
                        let href = chars[close + 2..end].iter().collect::<String>();
                        if safe_href(&href) {
                            out.push_str(&format!(
                                "<a href=\"{}\">{}</a>",
                                escape(&href),
                                inline(&label)
                            ));
                        } else {
                            out.push_str(&inline(&label));
                        }
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        if (ch == '*' || ch == '_') && chars.get(index + 1) == Some(&ch) {
            if let Some(end) = find(&chars, index + 2, &[ch, ch]) {
                let inner = chars[index + 2..end].iter().collect::<String>();
                if hugs(&inner) {
                    out.push_str(&format!("<strong>{}</strong>", inline(&inner)));
                    index = end + 2;
                    continue;
                }
            }
        }
        if ch == '*' || (ch == '_' && (index == 0 || !chars[index - 1].is_alphanumeric())) {
            if let Some(end) = find(&chars, index + 1, &[ch]) {
                let inner = chars[index + 1..end].iter().collect::<String>();
                if hugs(&inner) {
                    out.push_str(&format!("<em>{}</em>", inline(&inner)));
                    index = end + 1;
                    continue;
                }
            }
        }
        out.push_str(&escape(&ch.to_string()));
        index += 1;
    }
    out
}

/// Emphasis marks hug their text: `*so*` is emphasis, `2 * 3 * 4` is not.
fn hugs(inner: &str) -> bool {
    !inner.is_empty()
        && !inner.starts_with(char::is_whitespace)
        && !inner.ends_with(char::is_whitespace)
}

/// Where `pattern` next starts at or after `from`.
fn find(chars: &[char], from: usize, pattern: &[char]) -> Option<usize> {
    (from..chars.len()).find(|start| chars[*start..].starts_with(pattern))
}

/// The `)` that closes a link target opened just before `from`, past any
/// balanced pairs inside it, as in `(https://en.wikipedia.org/wiki/Rust_(language))`.
fn closing_paren(chars: &[char], from: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, ch) in chars.iter().enumerate().skip(from) {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(index),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn safe_href(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with('#')
        || (!lower.contains(':') && !lower.starts_with("//"))
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
