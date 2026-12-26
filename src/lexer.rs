use crate::span::{escape, ParseDiagnostic, SourceSpan};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexedFile {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub diagnostics: Vec<ParseDiagnostic>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub lexeme: String,
    pub span: SourceSpan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Ident,
    Keyword,
    Number,
    String,
    Symbol,
    Operator,
    Newline,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub kind: CommentKind,
    pub text: String,
    pub name: Option<String>,
    pub payload: Option<String>,
    pub target: Option<String>,
    pub span: SourceSpan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommentKind {
    Line,
    Doc,
    ReviewAnnotation,
}

pub fn lex(file: &str, source: &str) -> LexedFile {
    let mut tokens = Vec::new();
    let mut comments = Vec::new();
    let mut diagnostics = Vec::new();

    // Lines a file carries verbatim are not Forgentex and are not tokenized:
    // a capsule's foreign code, a data section's content, a note's text, a
    // markdown cell's prose. Tokenized, a C `'x'` or a `~` would be reported
    // as an invalid token in a file that has nothing wrong with it.
    let mut verbatim = Verbatim::None;
    for (line_idx, raw_line) in source.lines().enumerate() {
        let line_no = line_idx + 1;
        let trimmed = raw_line.trim();
        let indent = raw_line.len() - raw_line.trim_start().len();
        if verbatim.carries(trimmed, indent) {
            tokens.push(Token {
                kind: TokenKind::Newline,
                lexeme: "\\n".to_string(),
                span: SourceSpan::new(
                    file,
                    line_no,
                    raw_line.len() + 1,
                    line_no,
                    raw_line.len() + 1,
                ),
            });
            continue;
        }
        let chars: Vec<char> = raw_line.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            let ch = chars[index];
            let col = index + 1;
            if ch.is_whitespace() {
                index += 1;
                continue;
            }
            if ch == '#' {
                let text: String = chars[index..].iter().collect();
                comments.push(parse_comment(file, line_no, col, raw_line.len() + 1, &text));
                break;
            }
            if ch == 'f' && starts_format_string(&chars, index) {
                if let Ok(end) = format_string_end(&chars, index) {
                    tokens.push(Token {
                        kind: TokenKind::String,
                        lexeme: chars[index..end].iter().collect(),
                        span: SourceSpan::new(file, line_no, col, line_no, end + 1),
                    });
                    index = end;
                    continue;
                }
            }
            if ch.is_ascii_alphabetic() || ch == '_' {
                let start = index;
                index += 1;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric() || chars[index] == '_')
                {
                    index += 1;
                }
                let lexeme: String = chars[start..index].iter().collect();
                let kind = if is_keyword(&lexeme) {
                    TokenKind::Keyword
                } else {
                    TokenKind::Ident
                };
                tokens.push(Token {
                    kind,
                    lexeme,
                    span: SourceSpan::new(file, line_no, start + 1, line_no, index + 1),
                });
                continue;
            }
            if ch.is_ascii_digit() {
                let start = index;
                index = number_end(&chars, index);
                tokens.push(Token {
                    kind: TokenKind::Number,
                    lexeme: chars[start..index].iter().collect(),
                    span: SourceSpan::new(file, line_no, start + 1, line_no, index + 1),
                });
                continue;
            }
            // A text block's opening `"""` ends its line; its text is on the
            // lines after, carried verbatim.
            if ch == '"' && chars[index..].iter().collect::<String>() == "\"\"\"" {
                tokens.push(Token {
                    kind: TokenKind::String,
                    lexeme: "\"\"\"".to_string(),
                    span: SourceSpan::new(file, line_no, col, line_no, col + 3),
                });
                break;
            }
            if ch == '"' {
                let start = index;
                index += 1;
                let mut escaped = false;
                while index < chars.len() {
                    let current = chars[index];
                    index += 1;
                    if escaped {
                        escaped = false;
                        continue;
                    }
                    if current == '\\' {
                        escaped = true;
                        continue;
                    }
                    if current == '"' {
                        break;
                    }
                }
                let closed = chars.get(index.saturating_sub(1)) == Some(&'"');
                let span = SourceSpan::new(file, line_no, start + 1, line_no, index + 1);
                tokens.push(Token {
                    kind: if closed {
                        TokenKind::String
                    } else {
                        TokenKind::Unknown
                    },
                    lexeme: chars[start..index].iter().collect(),
                    span: span.clone(),
                });
                if !closed {
                    diagnostics.push(
                        ParseDiagnostic::new("invalid_token", "unterminated string literal")
                            .with_span(span)
                            .suggest("close the string literal"),
                    );
                }
                continue;
            }
            if index + 1 < chars.len() {
                let two: String = chars[index..=index + 1].iter().collect();
                if is_two_char_operator(&two) {
                    tokens.push(Token {
                        kind: TokenKind::Operator,
                        lexeme: two,
                        span: SourceSpan::new(file, line_no, col, line_no, col + 2),
                    });
                    index += 2;
                    continue;
                }
            }
            if is_symbol(ch) {
                tokens.push(Token {
                    kind: TokenKind::Symbol,
                    lexeme: ch.to_string(),
                    span: SourceSpan::new(file, line_no, col, line_no, col + 1),
                });
                index += 1;
                continue;
            }
            if is_single_char_operator(ch) {
                tokens.push(Token {
                    kind: TokenKind::Operator,
                    lexeme: ch.to_string(),
                    span: SourceSpan::new(file, line_no, col, line_no, col + 1),
                });
                index += 1;
                continue;
            }
            let span = SourceSpan::new(file, line_no, col, line_no, col + 1);
            tokens.push(Token {
                kind: TokenKind::Unknown,
                lexeme: ch.to_string(),
                span: span.clone(),
            });
            diagnostics.push(
                ParseDiagnostic::new("invalid_token", format!("invalid token '{ch}'"))
                    .with_span(span)
                    .suggest("remove or replace the invalid character"),
            );
            index += 1;
        }
        tokens.push(Token {
            kind: TokenKind::Newline,
            lexeme: "\\n".to_string(),
            span: SourceSpan::new(
                file,
                line_no,
                raw_line.len() + 1,
                line_no,
                raw_line.len() + 1,
            ),
        });
    }

    LexedFile {
        tokens,
        comments,
        diagnostics,
    }
}

/// Where the format string starting at `start`, at its `f`, ends: past the
/// quote that closes it, and not a quote inside a `{...}` hole, which belongs
/// to a string in the hole's expression. Or what was left open.
pub(crate) fn format_string_end(chars: &[char], start: usize) -> Result<usize, &'static str> {
    let mut index = start + 2;
    let mut in_hole = false;
    let mut in_hole_string = false;
    let mut escaped = false;
    while index < chars.len() {
        let current = chars[index];
        index += 1;
        if escaped {
            escaped = false;
            // `\u{1F600}`: the braces belong to the escape.
            if current == 'u' && !in_hole && chars.get(index) == Some(&'{') {
                while index < chars.len() && chars[index] != '}' {
                    index += 1;
                }
                index = (index + 1).min(chars.len());
            }
        } else if current == '\\' {
            escaped = true;
        } else if in_hole_string {
            in_hole_string = current != '"';
        } else if in_hole {
            match current {
                '"' => in_hole_string = true,
                '}' => in_hole = false,
                _ => {}
            }
        } else {
            match current {
                '"' => return Ok(index),
                '{' if chars.get(index) == Some(&'{') => index += 1,
                '}' if chars.get(index) == Some(&'}') => index += 1,
                '{' => in_hole = true,
                _ => {}
            }
        }
    }
    // A hole left open swallows the closing quote, so say which.
    Err(if in_hole {
        "unclosed '{' in format string"
    } else {
        "unterminated format string"
    })
}

/// Where a line's comment starts, in bytes: at a `#` that is in no string.
pub(crate) fn comment_start(line: &str) -> Option<usize> {
    if !line.contains('#') {
        return None;
    }
    let chars = line.chars().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '#' => return Some(chars[..index].iter().map(|ch| ch.len_utf8()).sum()),
            'f' if starts_format_string(&chars, index) => {
                index = format_string_end(&chars, index).unwrap_or(chars.len());
            }
            '"' => {
                index += 1;
                while index < chars.len() && chars[index] != '"' {
                    index += if chars[index] == '\\' { 2 } else { 1 };
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

/// Whether an `f` at `index` opens a format string, and is not a name's end.
fn starts_format_string(chars: &[char], index: usize) -> bool {
    chars.get(index + 1) == Some(&'"')
        && !index
            .checked_sub(1)
            .is_some_and(|before| chars[before].is_alphanumeric() || chars[before] == '_')
        && chars[index + 1..].iter().collect::<String>() != "\"\"\""
}

/// Whether a line of code, trimmed, opens a text block: it ends with a `"""`
/// that is not inside a string literal, `let prompt: str = """`.
pub(crate) fn opens_text_block(line: &str) -> bool {
    // `"""` that ends a comment opens nothing.
    let line = line[..comment_start(line).unwrap_or(line.len())].trim_end();
    let Some(head) = line.strip_suffix("\"\"\"") else {
        return false;
    };
    // The quotes before the `"""` must close every string they open.
    let mut in_string = false;
    let mut escaped = false;
    for ch in head.chars() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
        } else if ch == '"' {
            in_string = true;
        }
    }
    !in_string && !head.ends_with('"')
}

/// Whether the lines after this one are carried verbatim, and how far.
#[derive(Clone, Copy)]
pub(crate) enum Verbatim {
    None,
    /// The human view: every following line that is blank or indented deeper
    /// than the line that opened the block.
    Indented(usize),
    /// The agent view: the block's header gives its length in lines.
    Counted(usize),
    /// A text block's lines, after a line that ends with `"""`, through the
    /// line that starts with the closing `"""`.
    Text,
}

impl Verbatim {
    /// Whether a line, trimmed, at `indent`, is carried verbatim; a line
    /// that is not either opens the next region or ends this one.
    pub(crate) fn carries(&mut self, trimmed: &str, indent: usize) -> bool {
        let carried = match *self {
            Verbatim::Counted(left) if left > 0 => {
                *self = Verbatim::Counted(left - 1);
                true
            }
            Verbatim::Indented(opener) if trimmed.is_empty() || indent > opener => true,
            Verbatim::Text => {
                if trimmed.starts_with("\"\"\"") {
                    *self = Verbatim::None;
                }
                return true;
            }
            _ => false,
        };
        if !carried {
            *self = Verbatim::opened_by(trimmed, indent);
        }
        carried
    }

    pub(crate) fn opened_by(line: &str, indent: usize) -> Self {
        // A comment may follow the word that opens a region.
        let line = line[..comment_start(line).unwrap_or(line.len())].trim_end();
        if opens_text_block(line) {
            return Verbatim::Text;
        }
        let human = matches!(line, "code:" | "content:" | "inline:" | "text:")
            || (line.starts_with("cell ") && line.ends_with(" markdown:"));
        if human {
            return Verbatim::Indented(indent);
        }
        let counted = line.rsplit_once(' ').and_then(|(head, count)| {
            let label = head.rsplit(' ').next().unwrap_or(head);
            matches!(label, "CODE" | "BODY" | "B64" | "TXT")
                .then(|| count.parse::<usize>().ok())
                .flatten()
        });
        match counted {
            Some(lines) => Verbatim::Counted(lines),
            None => Verbatim::None,
        }
    }
}

impl Token {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"kind\":\"{}\",\"lexeme\":\"{}\",\"span\":{}}}",
            self.kind.as_str(),
            escape(&self.lexeme),
            self.span.to_json()
        )
    }
}

impl TokenKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            TokenKind::Ident => "ident",
            TokenKind::Keyword => "keyword",
            TokenKind::Number => "number",
            TokenKind::String => "string",
            TokenKind::Symbol => "symbol",
            TokenKind::Operator => "operator",
            TokenKind::Newline => "newline",
            TokenKind::Unknown => "unknown",
        }
    }
}

impl Comment {
    pub fn to_json(&self) -> String {
        let name = self
            .name
            .as_ref()
            .map(|value| format!("\"{}\"", escape(value)))
            .unwrap_or_else(|| "null".to_string());
        let payload = self
            .payload
            .as_ref()
            .map(|value| format!("\"{}\"", escape(value)))
            .unwrap_or_else(|| "null".to_string());
        let target = self
            .target
            .as_ref()
            .map(|value| format!("\"{}\"", escape(value)))
            .unwrap_or_else(|| "null".to_string());
        format!(
            "{{\"kind\":\"{}\",\"text\":\"{}\",\"name\":{},\"payload\":{},\"target\":{},\"span\":{}}}",
            self.kind.as_str(),
            escape(&self.text),
            name,
            payload,
            target,
            self.span.to_json()
        )
    }
}

impl CommentKind {
    fn as_str(&self) -> &'static str {
        match self {
            CommentKind::Line => "line",
            CommentKind::Doc => "doc",
            CommentKind::ReviewAnnotation => "review_annotation",
        }
    }
}

fn parse_comment(
    file: &str,
    line_no: usize,
    start_col: usize,
    end_col: usize,
    text: &str,
) -> Comment {
    let span = SourceSpan::new(file, line_no, start_col, line_no, end_col);
    if let Some(rest) = text.strip_prefix("#@") {
        let rest = rest.trim();
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts
            .next()
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let payload = parts
            .next()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let target = payload
            .and_then(|value| value.split_whitespace().find(|part| part.starts_with('@')))
            .map(str::to_string);
        Comment {
            kind: CommentKind::ReviewAnnotation,
            text: text.to_string(),
            name,
            payload: payload.map(str::to_string),
            target,
            span,
        }
    } else if text.starts_with("##") {
        Comment {
            kind: CommentKind::Doc,
            text: text.to_string(),
            name: None,
            payload: Some(text.trim_start_matches('#').trim().to_string()),
            target: None,
            span,
        }
    } else {
        Comment {
            kind: CommentKind::Line,
            text: text.to_string(),
            name: None,
            payload: None,
            target: None,
            span,
        }
    }
}

fn is_keyword(value: &str) -> bool {
    matches!(
        value,
        "struct"
            | "fn"
            | "unsafe"
            | "let"
            | "return"
            | "require"
            | "if"
            | "for"
            | "in"
            | "asm"
            | "S"
            | "F"
            | "UF"
            | "LET"
            | "R"
            | "REQ"
            | "IF"
            | "FOR"
            | "FE"
            | "cell"
            | "CELL"
            | "MDCELL"
            | "ENDCELL"
            | "SET"
            | "ASM"
            | "PATCH"
            | "ADD_STRUCT_FIELD"
            | "REPLACE_RETURN_TYPE"
            | "RENAME_FUNCTION"
            | "INSERT_FAST_PATH"
            | "ADD_UNSAFE_ASM_STUB"
    )
}

fn is_symbol(ch: char) -> bool {
    // `@` opens an attribute, `@copy`, and a node id, `@function.name`.
    matches!(
        ch,
        '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '.' | '@'
    )
}

fn is_single_char_operator(ch: char) -> bool {
    // `?` is the postfix that returns a `None` or an `Err`; `^` is xor.
    matches!(
        ch,
        '+' | '-' | '*' | '/' | '%' | '<' | '>' | '=' | '!' | '&' | '|' | '^' | '?'
    )
}

/// Where the number literal starting at `start` ends. A number is decimal
/// digits with an optional fraction and exponent (`12`, `1.5`, `2e10`,
/// `1.5e-3`), or `0x`, `0b`, or `0o` and digits in that base; `_` may separate
/// digits anywhere after the first (`1_000_000`, `0xFF_FF`). A `.` starts a
/// fraction only before a digit, so `0 .. n`, `1..n`, and `3.abs()` are a
/// range and a method call.
pub(crate) fn number_end(chars: &[char], start: usize) -> usize {
    let digits = |mut index: usize, hex: bool| {
        while index < chars.len()
            && (chars[index] == '_'
                || chars[index].is_ascii_digit()
                || (hex && chars[index].is_ascii_hexdigit()))
        {
            index += 1;
        }
        index
    };
    let based = chars[start] == '0'
        && matches!(
            chars.get(start + 1),
            Some('x' | 'X' | 'b' | 'B' | 'o' | 'O')
        )
        && chars.get(start + 2).is_some_and(char::is_ascii_hexdigit);
    if based {
        return digits(start + 2, true);
    }
    let mut index = digits(start, false);
    if chars.get(index) == Some(&'.') && chars.get(index + 1).is_some_and(char::is_ascii_digit) {
        index = digits(index + 1, false);
    }
    if matches!(chars.get(index), Some('e' | 'E')) {
        let signed = matches!(chars.get(index + 1), Some('+' | '-'));
        let exponent = index + 1 + usize::from(signed);
        if chars.get(exponent).is_some_and(char::is_ascii_digit) {
            index = digits(exponent, false);
        }
    }
    index
}

fn is_two_char_operator(value: &str) -> bool {
    matches!(
        value,
        "==" | "!=" | "<=" | ">=" | "&&" | "||" | ">>" | "<<" | ".." | "->"
    )
}
