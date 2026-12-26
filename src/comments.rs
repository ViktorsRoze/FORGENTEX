//! Keeping a file's comments when the file is written again.
//!
//! The program holds no comments, so a formatter that prints the program
//! prints none. They are put back here: each comment is tied to the line of
//! code it is about, that line is found in the new text, and the comment is
//! written there. The same works when the new text is in the other syntax, or
//! when the program changed a little in between.
//!
//! A *line of code* is one statement, header, field, or entry, however many
//! lines of the file it takes. Both syntaxes print the same ones in the same
//! order, and that is what lets a comment cross from one to the other. The
//! two places where they differ are evened out here: the agent view writes a
//! struct or an enum on one line, which counts as one line of code per field,
//! and the human view writes a field's attributes on lines of their own, which
//! count with the field.
//!
//! Nothing is lost quietly. The new text is read back before it is returned:
//! it must hold every comment and the same program, or the caller gets an
//! error and the file it had.

use crate::ast::Program;
use crate::format::{format_agent, format_human};
use crate::lexer::{comment_start, Verbatim};
use crate::parser::{open_brackets, source_lines, split_agent_fields};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    Human,
    Agent,
}

impl Syntax {
    pub fn of(path: &str) -> Self {
        if path.ends_with(".fgai") {
            Syntax::Agent
        } else {
            Syntax::Human
        }
    }

    fn render(self, program: &Program) -> String {
        match self {
            Syntax::Human => format_human(program),
            Syntax::Agent => format_agent(program),
        }
    }

    fn parse(self, source: &str) -> Result<Program, String> {
        match self {
            Syntax::Human => crate::parser::parse_human(source),
            Syntax::Agent => crate::parser::parse_agent(source),
        }
    }

    fn indent(self, level: usize) -> String {
        " ".repeat(match self {
            Syntax::Human => level * 4,
            Syntax::Agent => level * 2,
        })
    }
}

/// One line of code and where it is in the file, in 0-based file lines.
#[derive(Clone, Debug)]
struct Line {
    first: usize,
    last: usize,
    /// Where a comment beside it goes: its last line, or its first when it
    /// opens a block carried verbatim.
    beside: usize,
    /// How many blocks it is inside.
    level: usize,
    /// Its text without spaces, to find it again.
    key: String,
    /// It is a field or variant written on the line of its struct or enum.
    folded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// On its own line, above a line of code.
    Above(usize),
    /// At the end of a line of code.
    Beside(usize),
    /// On its own line at the end of a block: after a line of code, at a
    /// level deeper than what comes next.
    After(usize, usize),
}

#[derive(Clone, Debug)]
struct Comment {
    text: String,
    place: Place,
    /// A blank line was above it, and below it.
    gap_above: bool,
    gap_below: bool,
}

#[derive(Debug, Default)]
struct Layout {
    lines: Vec<Line>,
    comments: Vec<Comment>,
}

/// A comment on its own line that waits for the next line of code.
struct Waiting {
    text: String,
    level: usize,
    gap_above: bool,
    gap_below: bool,
}

#[derive(Default)]
struct Reader {
    layout: Layout,
    waiting: Vec<Waiting>,
    /// The last thing read was a blank line.
    blank: bool,
}

impl Reader {
    fn blank(&mut self) {
        self.blank = true;
        if let Some(last) = self.waiting.last_mut() {
            last.gap_below = true;
        }
    }

    fn comment(&mut self, text: &str, level: usize) {
        self.waiting.push(Waiting {
            text: text.trim_end().to_string(),
            level,
            gap_above: self.blank,
            gap_below: false,
        });
        self.blank = false;
    }

    fn line(&mut self, line: Line, beside: Option<&str>) {
        let next = self.layout.lines.len();
        self.settle(Some((next, line.level)));
        self.layout.lines.push(line);
        if let Some(text) = beside {
            self.layout.comments.push(Comment {
                text: text.trim_end().to_string(),
                place: Place::Beside(next),
                gap_above: false,
                gap_below: false,
            });
        }
        self.blank = false;
    }

    /// Place the comments that waited for `next`, a line and its level, or
    /// for the end of the file.
    fn settle(&mut self, next: Option<(usize, usize)>) {
        let before = self.layout.lines.len().checked_sub(1);
        let mut above = false;
        let mut deepest = usize::MAX;
        for waiting in self.waiting.drain(..) {
            // Comments keep their order: after one that belongs to what comes
            // next, so do the rest, and none is deeper than the one above it.
            deepest = deepest.min(waiting.level);
            let place = match (before, next) {
                (Some(before), Some((_, level))) if !above && deepest > level => {
                    Place::After(before, deepest)
                }
                (_, Some((next, _))) => {
                    above = true;
                    Place::Above(next)
                }
                (Some(before), None) => Place::After(before, deepest),
                (None, None) => Place::Above(0),
            };
            self.layout.comments.push(Comment {
                text: waiting.text,
                place,
                gap_above: waiting.gap_above,
                gap_below: waiting.gap_below,
            });
        }
    }

    fn finish(mut self) -> Layout {
        self.settle(None);
        self.layout
    }
}

fn key(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn read(source: &str, syntax: Syntax) -> Layout {
    match syntax {
        Syntax::Human => read_human(source),
        Syntax::Agent => read_agent(source),
    }
}

fn read_human(source: &str) -> Layout {
    let lines = source_lines(source);
    let mut reader = Reader::default();
    // The indents of the last line of code and of the blocks it is inside.
    let mut open: Vec<usize> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = &lines[index];
        if line.carried {
            // Foreign code and section content end with their last line that
            // is not blank; what follows is outside.
            if !line.raw.trim().is_empty() {
                if let Some(owner) = reader.layout.lines.last_mut() {
                    owner.last = index;
                }
                reader.blank = false;
            } else {
                reader.blank = true;
            }
            index += 1;
            continue;
        }
        if line.text.is_empty() {
            match &line.comment {
                Some(text) => {
                    let level = open.iter().filter(|indent| **indent <= line.indent).count();
                    reader.comment(text, level.saturating_sub(1));
                }
                None => reader.blank(),
            }
            index += 1;
            continue;
        }
        while open.last().is_some_and(|indent| *indent >= line.indent) {
            open.pop();
        }
        let level = open.len();
        open.push(line.indent);
        // Comments inside a line that goes on over several are about the
        // whole of it, except the one that ends it.
        for inner in &lines[index..line.last] {
            if let Some(text) = &inner.comment {
                reader.comment(text, level);
            }
        }
        reader.line(
            Line {
                first: index,
                last: line.last,
                beside: line.last,
                level,
                key: key(&line.text),
                folded: false,
            },
            lines[line.last].comment.as_deref(),
        );
        index = line.last + 1;
    }
    reader.finish()
}

fn read_agent(source: &str) -> Layout {
    let mut reader = Reader::default();
    let mut verbatim = Verbatim::None;
    let mut level = 0usize;
    for (index, raw) in source.lines().enumerate() {
        let indent = raw.len() - raw.trim_start().len();
        if verbatim.carries(raw.trim(), indent) {
            if let Some(owner) = reader.layout.lines.last_mut() {
                owner.last = index;
            }
            reader.blank = false;
            continue;
        }
        let (text, comment) = match comment_start(raw) {
            Some(at) => (raw[..at].trim(), Some(&raw[at..])),
            None => (raw.trim(), None),
        };
        if text.is_empty() {
            match comment {
                Some(comment) => reader.comment(comment, level),
                None => reader.blank(),
            }
            continue;
        }
        if is_agent_block_end(text) {
            if let Some(comment) = comment {
                reader.comment(comment, level);
            }
            level = level.saturating_sub(1);
            reader.blank = false;
            continue;
        }
        // A markdown cell is one line of code: the human view has no line for
        // where its text starts.
        let owner = reader.layout.lines.last_mut();
        if let Some(cell) = owner.filter(|line| line.key.starts_with("MDCELL")) {
            if text.starts_with("BODY ") {
                cell.last = index;
                if let Some(comment) = comment {
                    reader.comment(comment, level);
                }
                continue;
            }
        }
        let line = |text: &str, level: usize, folded: bool| Line {
            first: index,
            last: index,
            beside: index,
            level,
            key: key(text),
            folded,
        };
        if let Some((head, fields)) = split_agent_fields(text) {
            reader.line(line(&head, level, false), comment);
            for field in fields {
                reader.line(line(&field, level + 1, true), None);
            }
            continue;
        }
        reader.line(line(text, level, false), comment);
        let opens = AGENT_BLOCK_STARTS.iter().any(|word| text.starts_with(word));
        if opens || open_brackets(text) > 0 {
            level += 1;
        }
    }
    reader.finish()
}

/// Blocks the agent view closes with a word rather than with `}`.
const AGENT_BLOCK_STARTS: &[&str] = &["CAP ", "DATA ", "MDCELL ", "BLOB ", "NOTE ", "PIPELINE "];
const AGENT_BLOCK_ENDS: &[&str] = &[
    "ENDCAP",
    "ENDDATA",
    "ENDCELL",
    "ENDBLOB",
    "ENDNOTE",
    "ENDPIPELINE",
];

fn is_agent_block_end(line: &str) -> bool {
    line == "}" || AGENT_BLOCK_ENDS.contains(&line)
}

/// Where the lines of one text are in another.
///
/// Lines with the same text are matched, in order. Between two matches the
/// rest pair up one to one when there are as many on both sides; otherwise a
/// line goes to the nearest one, and is marked as not found.
fn align(from: &[Line], to: &[Line]) -> Vec<(usize, bool)> {
    if from.len() == to.len() {
        return (0..to.len()).map(|index| (index, true)).collect();
    }
    let same = |a: usize, b: usize| from[a].key == to[b].key;
    let shorter = from.len().min(to.len());
    let head = (0..shorter).take_while(|&n| same(n, n)).count();
    let tail = (0..shorter - head)
        .take_while(|&n| same(from.len() - 1 - n, to.len() - 1 - n))
        .count();
    let (rows, columns) = (from.len() - head - tail, to.len() - head - tail);
    // Two versions with thousands of different lines are not worth a table
    // of every pair; the lines between then pair up by position alone.
    let (rows, columns) = if rows.saturating_mul(columns) > 4_000_000 {
        (0, 0)
    } else {
        (rows, columns)
    };
    // The longest common run of lines, not necessarily unbroken.
    let mut longest = vec![0u32; (rows + 1) * (columns + 1)];
    let at = |row: usize, column: usize| row * (columns + 1) + column;
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            longest[at(row, column)] = if same(head + row, head + column) {
                longest[at(row + 1, column + 1)] + 1
            } else {
                longest[at(row + 1, column)].max(longest[at(row, column + 1)])
            };
        }
    }
    let mut matches = (0..head).map(|n| (n, n)).collect::<Vec<_>>();
    let (mut row, mut column) = (0, 0);
    while row < rows && column < columns {
        if same(head + row, head + column) {
            matches.push((head + row, head + column));
            row += 1;
            column += 1;
        } else if longest[at(row + 1, column)] >= longest[at(row, column + 1)] {
            row += 1;
        } else {
            column += 1;
        }
    }
    matches.extend(
        (0..tail)
            .rev()
            .map(|n| (from.len() - 1 - n, to.len() - 1 - n)),
    );
    matches.push((from.len(), to.len()));

    let mut found = Vec::with_capacity(from.len());
    let mut next = 0;
    for (a, b) in matches {
        let (missing, room) = (a - found.len(), b - next);
        for n in 0..missing {
            found.push(if room == 0 {
                (b, false)
            } else {
                (next + n.min(room - 1), missing == room)
            });
        }
        if a < from.len() {
            found.push((b, true));
        }
        next = b + 1;
    }
    found
}

/// The lines of code that both syntaxes have one of, each as its first and
/// last line: a field written under its attributes is one.
fn units(layout: &Layout, syntax: Syntax) -> Vec<(usize, usize)> {
    let mut units = Vec::new();
    let mut start = None;
    for (index, line) in layout.lines.iter().enumerate() {
        let first = *start.get_or_insert(index);
        if syntax == Syntax::Human && line.level > 0 && line.key.starts_with('@') {
            continue;
        }
        units.push((first, index));
        start = None;
    }
    units
}

/// `program` written in `to`, with the comments of `source`, which is the
/// file it came from, in `from`. The program may have changed since.
pub fn render(source: &str, from: Syntax, program: &Program, to: Syntax) -> Result<String, String> {
    let rendered = to.render(program);
    let had = read(source, from);
    if had.comments.is_empty() {
        return Ok(rendered);
    }
    let count = had.comments.len();
    let lost = |why: &str| {
        format!(
            "this file has {count} comment{} that could not be kept ({why}), so it was not written",
            if count == 1 { "" } else { "s" }
        )
    };
    if program.items.is_empty() && had.lines.is_empty() {
        return Ok(source.trim_end().to_string() + "\n");
    }

    let here = read(&from.render(program), from);
    let found = align(&had.lines, &here.lines);
    let there = read(&rendered, to);
    // From a line of this syntax's text to one of the other's.
    let cross: Vec<(usize, usize)> = if from == to {
        (0..there.lines.len()).map(|index| (index, index)).collect()
    } else {
        let (left, right) = (units(&here, from), units(&there, to));
        if left.len() != right.len() {
            return Err(lost("its two views do not line up"));
        }
        let mut cross = Vec::with_capacity(here.lines.len());
        for ((first, last), target) in left.into_iter().zip(right) {
            cross.extend((first..=last).map(|_| target));
        }
        cross
    };

    let mut taken = vec![false; there.lines.len()];
    let comments = had
        .comments
        .iter()
        .map(|comment| {
            // `None` is past the last line of code.
            let target = |index: usize| {
                let (index, exact) = *found.get(index)?;
                cross.get(index).map(|span| (*span, exact))
            };
            let end = || Place::After(there.lines.len().saturating_sub(1), 0);
            let place = match comment.place {
                Place::Above(index) => match target(index) {
                    Some(((first, _), _)) => Place::Above(first),
                    None => end(),
                },
                Place::Beside(index) => match target(index) {
                    Some(((_, last), true)) if !taken[last] => {
                        taken[last] = true;
                        Place::Beside(last)
                    }
                    Some(((first, _), _)) => Place::Above(first),
                    None => end(),
                },
                Place::After(index, level) => match target(index) {
                    Some(((_, last), _)) => Place::After(last, level.min(there.lines[last].level)),
                    None => end(),
                },
            };
            Comment {
                place,
                ..comment.clone()
            }
        })
        .collect::<Vec<_>>();

    let written = weave(&rendered, there, &comments, to);
    let kept = read(&written, to);
    let texts = |comments: &[Comment]| {
        let mut texts = comments
            .iter()
            .map(|comment| comment.text.clone())
            .collect::<Vec<_>>();
        texts.sort();
        texts
    };
    if texts(&kept.comments) != texts(&had.comments) {
        return Err(lost("one would have been dropped"));
    }
    match to.parse(&written) {
        Ok(back) if to.render(&back) == rendered => Ok(written),
        Ok(_) => Err(lost("one would have changed the program")),
        Err(error) => Err(lost(&format!("one would have broken it: {error}"))),
    }
}

fn weave(rendered: &str, layout: Layout, comments: &[Comment], syntax: Syntax) -> String {
    // A struct on one line opens up when a comment belongs to a field.
    let mut opened = Vec::new();
    for comment in comments {
        let (Place::Above(index) | Place::Beside(index) | Place::After(index, _)) = comment.place;
        let inside = !matches!(comment.place, Place::After(_, 0));
        if inside && layout.lines[index].folded {
            opened.push(layout.lines[index].first);
        }
    }
    let (rendered, layout) = if opened.is_empty() {
        (rendered.to_string(), layout)
    } else {
        let text = open_up(rendered, &opened);
        let layout = read(&text, syntax);
        (text, layout)
    };

    let lines = rendered.lines().collect::<Vec<_>>();
    // Comments on their own line, by the file line they go above.
    let mut above: Vec<Vec<(String, &Comment)>> = vec![Vec::new(); lines.len() + 1];
    let mut beside: Vec<Option<&str>> = vec![None; lines.len()];
    for comment in comments {
        match comment.place {
            Place::Above(index) => {
                let line = &layout.lines[index];
                above[line.first].push((syntax.indent(line.level), comment));
            }
            Place::Beside(index) => {
                beside[layout.lines[index].beside] = Some(&comment.text);
            }
            Place::After(index, level) => {
                let line = &layout.lines[index];
                // The agent view closes a block on a line of its own; the
                // comment goes above the one that closes its block.
                let closed = match syntax {
                    Syntax::Human => 0,
                    Syntax::Agent => line.level - level,
                };
                above[line.last + 1 + closed].push((syntax.indent(level), comment));
            }
        }
    }

    let mut out: Vec<String> = Vec::new();
    for (index, waiting) in above.iter().enumerate() {
        let opens_block = |line: &String| {
            let code = &line[..comment_start(line).unwrap_or(line.len())];
            code.trim_end().ends_with([':', '{'])
        };
        for (n, (indent, comment)) in waiting.iter().enumerate() {
            let wants_gap = comment.gap_above
                && out
                    .last()
                    .is_some_and(|line| !line.trim().is_empty() && (n > 0 || !opens_block(line)));
            if wants_gap {
                out.push(String::new());
            }
            out.push(format!("{indent}{}", comment.text));
        }
        let ends_gap = waiting.last().is_some_and(|(_, comment)| comment.gap_below);
        let Some(line) = lines.get(index) else {
            break;
        };
        let closes = syntax == Syntax::Agent && is_agent_block_end(line.trim());
        if ends_gap && !line.trim().is_empty() && !closes {
            out.push(String::new());
        }
        out.push(match beside[index] {
            Some(comment) => format!("{line}  {comment}"),
            None => line.to_string(),
        });
    }
    out.join("\n") + "\n"
}

/// The agent text with the structs and enums on `opened` file lines written
/// with one field per line.
fn open_up(rendered: &str, opened: &[usize]) -> String {
    let mut out = String::new();
    for (index, line) in rendered.lines().enumerate() {
        match split_agent_fields(line).filter(|_| opened.contains(&index)) {
            Some((head, fields)) => {
                out.push_str(&format!("{head}\n"));
                for field in fields {
                    out.push_str(&format!("  {field}\n"));
                }
                out.push_str("}\n");
            }
            None => out.push_str(&format!("{line}\n")),
        }
    }
    out
}

/// A text with a comment above, beside, and after every line of code it has,
/// for tests. None is put between a field and its attributes: the agent view
/// has them on one line, so such a comment moves above both.
#[cfg(test)]
pub(crate) fn commented_everywhere(text: &str, syntax: Syntax) -> String {
    let layout = read(text, syntax);
    let mut comments = Vec::new();
    let mut add = |text: String, place: Place| {
        comments.push(Comment {
            text,
            place,
            gap_above: false,
            gap_below: false,
        });
    };
    for (index, line) in layout.lines.iter().enumerate() {
        let attribute = |line: &Line| line.level > 0 && line.key.starts_with('@');
        if index == 0 || !attribute(&layout.lines[index - 1]) {
            add(format!("# above {index}"), Place::Above(index));
        }
        if !attribute(line) {
            add(format!("# beside {index}"), Place::Beside(index));
        }
        let next = layout.lines.get(index + 1).map_or(0, |next| next.level);
        for level in (next + 1..=line.level).rev() {
            add(
                format!("# after {index} at {level}"),
                Place::After(index, level),
            );
        }
    }
    weave(text, layout, &comments, syntax)
}
