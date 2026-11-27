//! How a value in a format string is laid out: `f"{price:.2}"`,
//! `f"{count:5}"`, `f"{id:05}"`, `f"{name:<12}"`, `f"{mask:x}"`.
//!
//! The spec follows the hole's expression after a `:`, in the syntax Rust and
//! Python share, so an agent's habit carries over:
//!
//! ```text
//! spec  ::= [[fill] align] ["0"] [width] ["." precision] [type]
//! align ::= "<" | ">" | "^"            left, right, centred
//! type  ::= "x" | "X" | "b" | "o"      an integer in base 16, 16, 2, or 8
//!         | "e"                        a float in scientific notation
//!         | "f" | "d" | "s"            accepted and changing nothing: a float,
//!                                      an integer, text
//! ```
//!
//! Numbers align right by default and text left. `0` pads a number with zeros
//! after its sign. A precision is a float's digits after the point.

/// A parsed spec.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormatSpec {
    pub fill: Option<char>,
    pub align: Option<char>,
    pub zero: bool,
    pub width: usize,
    pub precision: Option<usize>,
    pub kind: Option<char>,
}

/// Wider than any reasonable line, so a mistaken width is an error, not a
/// gigabyte of spaces.
const MAX_WIDTH: usize = 1 << 16;
const MAX_PRECISION: usize = 64;

impl FormatSpec {
    pub fn parse(text: &str) -> Result<Self, String> {
        let chars = text.chars().collect::<Vec<_>>();
        let mut spec = FormatSpec::default();
        let mut index = 0;
        let is_align = |ch: Option<&char>| matches!(ch, Some('<' | '>' | '^'));
        if chars.len() >= 2 && is_align(chars.get(1)) {
            spec.fill = Some(chars[0]);
            spec.align = Some(chars[1]);
            index = 2;
        } else if is_align(chars.first()) {
            spec.align = Some(chars[0]);
            index = 1;
        }
        if chars.get(index) == Some(&'0') {
            spec.zero = true;
            index += 1;
        }
        let digits = |index: &mut usize| {
            let start = *index;
            while chars.get(*index).is_some_and(char::is_ascii_digit) {
                *index += 1;
            }
            chars[start..*index].iter().collect::<String>()
        };
        let width = digits(&mut index);
        if !width.is_empty() {
            spec.width = width
                .parse::<usize>()
                .ok()
                .filter(|width| *width <= MAX_WIDTH)
                .ok_or_else(|| format!("format width {width} is too large"))?;
        }
        if chars.get(index) == Some(&'.') {
            index += 1;
            let precision = digits(&mut index);
            spec.precision = Some(
                precision
                    .parse::<usize>()
                    .ok()
                    .filter(|precision| *precision <= MAX_PRECISION)
                    .ok_or_else(|| {
                        format!(
                            "a precision is digits after the `.`, up to {MAX_PRECISION}: {text}"
                        )
                    })?,
            );
        }
        if let Some(kind) = chars.get(index) {
            if !matches!(kind, 'x' | 'X' | 'b' | 'o' | 'e' | 'f' | 'd' | 's') {
                return Err(grammar(text));
            }
            spec.kind = Some(*kind);
            index += 1;
        }
        if index != chars.len() || text.is_empty() {
            return Err(grammar(text));
        }
        Ok(spec)
    }

    /// What the spec asks of the value's type, as a phrase, if anything:
    /// `"an integer"` for `x`, `"a float"` for a precision.
    pub fn requires(&self) -> Option<&'static str> {
        match self.kind {
            Some('x' | 'X' | 'b' | 'o' | 'd') => Some("an integer"),
            Some('e' | 'f') => Some("a float"),
            Some('s') => Some("text"),
            _ if self.precision.is_some() => Some("a float"),
            _ if self.zero => Some("a number"),
            _ => None,
        }
    }

    /// Lay out a value already shown as text by the format string's rules.
    /// `number` says whether it is a number, which aligns right and takes
    /// zeros; an integer's digits are re-based by `x`, `b`, or `o` first.
    pub fn apply(&self, shown: &str, number: bool) -> String {
        let (sign, digits) = match shown.strip_prefix('-') {
            Some(rest) if number => ("-", rest),
            _ => ("", shown),
        };
        let length = sign.chars().count() + digits.chars().count();
        if length >= self.width {
            return format!("{sign}{digits}");
        }
        let missing = self.width - length;
        if self.zero && number && self.align.is_none() {
            return format!("{sign}{}{digits}", "0".repeat(missing));
        }
        let fill = self.fill.unwrap_or(' ').to_string();
        let align = self.align.unwrap_or(if number { '>' } else { '<' });
        let (before, after) = match align {
            '<' => (0, missing),
            '^' => (missing / 2, missing - missing / 2),
            _ => (missing, 0),
        };
        format!(
            "{}{sign}{digits}{}",
            fill.repeat(before),
            fill.repeat(after)
        )
    }

    /// An integer in the spec's base, with its sign: `-ff` for -255 in `x`.
    pub fn integer(&self, value: i128) -> String {
        let magnitude = value.unsigned_abs();
        let digits = match self.kind {
            Some('x') => format!("{magnitude:x}"),
            Some('X') => format!("{magnitude:X}"),
            Some('b') => format!("{magnitude:b}"),
            Some('o') => format!("{magnitude:o}"),
            _ => magnitude.to_string(),
        };
        if value < 0 {
            format!("-{digits}")
        } else {
            digits
        }
    }

    /// A float by the spec's precision and kind.
    pub fn float(&self, value: f64) -> String {
        match (self.kind, self.precision) {
            (Some('e'), Some(precision)) => format!("{value:.precision$e}"),
            (Some('e'), None) => format!("{value:e}"),
            (_, Some(precision)) => format!("{value:.precision$}"),
            _ => crate::format::float_text(value),
        }
    }
}

fn grammar(text: &str) -> String {
    format!(
        "invalid format spec `{text}`: a spec is [[fill]align][0][width][.precision][type], as in `.2`, `5`, `05`, `<12`, `*^9`, or `x`; the types are x, X, b, o, e, f, d, s"
    )
}

/// Split a format-string hole into its expression and its spec at the last
/// `:` outside parentheses, brackets, and strings: `price:.2` is `price` laid
/// out by `.2`. A hole without one is all expression. The `::` of a qualified
/// call, `Named::name(d)`, is never a split.
pub fn split_hole(source: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut split = None;
    let bytes = source.as_bytes();
    let doubled = |index: usize| {
        bytes.get(index + 1) == Some(&b':') || (index > 0 && bytes[index - 1] == b':')
    };
    for (index, ch) in source.char_indices() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ':' if depth == 0 && !doubled(index) => split = Some(index),
            _ => {}
        }
    }
    match split {
        Some(index) => (&source[..index], Some(&source[index + 1..])),
        None => (source, None),
    }
}
