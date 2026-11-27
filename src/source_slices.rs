//! A source file cut at its top-level items, exactly as written.
//!
//! Tools that show code to someone who will edit it as text must show the text
//! that is on disk, not a reformatting of it: an agent replaces exact strings,
//! and a string it never saw cannot be found. So these slices are byte ranges
//! of the file, line endings and comments included, and they join back into
//! the file byte for byte.

use std::path::Path;

use crate::ast::{Item, Program};
use crate::parser::parse_file_detailed;

/// One top-level item's part of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemSlice {
    /// The item's node id, such as `@function.parse_report`.
    pub id: String,
    /// The 1-based line the slice starts on.
    pub start_line: usize,
    /// The slice's text exactly as in the file, up to where the next item's
    /// slice starts.
    pub text: String,
}

/// Where each top-level item starts: its first attribute line, or its header
/// when it has none. The program comes back too, for callers that need it.
pub fn item_starts(path: &Path, source: &str) -> Result<(Program, Vec<(String, usize)>), String> {
    let parsed = parse_file_detailed(path, source);
    let Some(program) = parsed.program else {
        return Err(format!(
            "{} does not parse:\n{}",
            path.display(),
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.clone())
                .collect::<Vec<_>>()
                .join("\n")
        ));
    };
    let mut starts = Vec::new();
    for item in &program.items {
        let id = crate::ast::item_node_id(item);
        let Some(header) = parsed
            .source_map
            .nodes
            .iter()
            .find(|node| node.node == id)
            .map(|node| node.span.start_line)
        else {
            return Err(format!("{}: no source position for {id}", path.display()));
        };
        let attrs = match item {
            Item::Struct(decl) => decl.attrs.len(),
            Item::Enum(decl) => decl.attrs.len(),
            Item::Function(function) => function.attrs.len(),
            Item::Capsule(capsule) => capsule.attrs.len(),
            Item::Data(section) => section.attrs.len(),
            Item::Blob(section) => section.attrs.len(),
            Item::Note(note) => note.attrs.len(),
            Item::Cell(cell) => cell.attrs.len(),
            _ => 0,
        };
        starts.push((id.to_string(), header.saturating_sub(attrs).max(1)));
    }
    Ok((program, starts))
}

/// The file cut into one slice per top-level item. Comment lines written flush
/// against the left margin directly above an item belong to that item, since
/// that is what they describe; anything before the first item belongs to the
/// first. A file with no items is one slice with an empty id.
pub fn item_slices(path: &Path, source: &str) -> Result<Vec<ItemSlice>, String> {
    let (_, starts) = item_starts(path, source)?;
    // Lines with their endings, so the slices keep `\r\n` where the file has it.
    let lines = source.split_inclusive('\n').collect::<Vec<_>>();
    if starts.is_empty() {
        return Ok(vec![ItemSlice {
            id: String::new(),
            start_line: 1,
            text: source.to_string(),
        }]);
    }
    // 0-based first line of each slice.
    let mut firsts = starts.iter().map(|(_, line)| line - 1).collect::<Vec<_>>();
    for index in 1..firsts.len() {
        let floor = firsts[index - 1] + 1;
        while firsts[index] > floor && is_margin_comment(lines[firsts[index] - 1]) {
            firsts[index] -= 1;
        }
    }
    firsts[0] = 0;
    Ok(starts
        .iter()
        .enumerate()
        .map(|(index, (id, _))| {
            let end = firsts.get(index + 1).copied().unwrap_or(lines.len());
            ItemSlice {
                id: id.clone(),
                start_line: firsts[index] + 1,
                text: lines[firsts[index]..end].concat(),
            }
        })
        .collect())
}

fn is_margin_comment(line: &str) -> bool {
    line.starts_with('#')
}
