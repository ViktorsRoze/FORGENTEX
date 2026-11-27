//! `fgx read <file> --session <state>`: reading a file again shows only what
//! changed since this session last read it.
//!
//! An agent re-reads a file after nearly every edit, and each read stays in
//! its context for every later turn. The first read in a session prints the
//! file exactly as it is on disk. Later reads print, in file order, each item
//! whose text changed or that is new, exactly as on disk, so an agent can still
//! edit by replacing text; a run of items it already has is one line naming
//! them, and items that are gone are named at the end.
//!
//! The session is a small file the caller names, so there is no hidden state
//! and no shared temporary path. It records only what was shown: which items,
//! in which order, with a hash of each one's text. A session whose reader no
//! longer holds what it was shown (a new conversation, a compacted one, a
//! switched model) must start again with `--fresh`, or with a new state file:
//! an unchanged item is not re-explained, only named.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::source_slices::ItemSlice;

const HEADER: &str = "forgentex.read_session.v1";

/// What a session has shown, per file: each item's id and text hash, in the
/// order the file had them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadSession {
    files: BTreeMap<String, Vec<(String, String)>>,
}

impl ReadSession {
    /// The session in `path`; a session that does not exist yet is empty.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => {
                return Err(format!(
                    "failed to read session {}: {error}",
                    path.display()
                ))
            }
        };
        Self::parse(&text).map_err(|error| format!("session {}: {error}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        // Written beside the session and renamed over it, so a reader never
        // sees half a session.
        let partial = path.with_extension("partial");
        fs::write(&partial, self.render())
            .and_then(|()| fs::rename(&partial, path))
            .map_err(|error| format!("failed to write session {}: {error}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err(format!("not a {HEADER} file"));
        }
        let mut session = Self::default();
        let mut current = None;
        for line in lines {
            if let Some(file) = line.strip_prefix("file ") {
                session.files.insert(file.to_string(), Vec::new());
                current = Some(file.to_string());
            } else if let Some((id, hash)) = line.split_once(' ') {
                let file = current.as_ref().ok_or("an item before any file")?;
                session
                    .files
                    .get_mut(file)
                    .expect("the file was inserted when it was named")
                    .push((id.to_string(), hash.to_string()));
            } else if !line.is_empty() {
                return Err(format!("unreadable line: {line}"));
            }
        }
        Ok(session)
    }

    fn render(&self) -> String {
        let mut out = format!("{HEADER}\n");
        for (file, items) in &self.files {
            out.push_str(&format!("file {file}\n"));
            for (id, hash) in items {
                out.push_str(&format!("{id} {hash}\n"));
            }
        }
        out
    }

    /// Show `slices` of `file` to this session's reader: all of them the first
    /// time or when `fresh`, and afterwards only what changed. Records what
    /// was shown.
    pub fn read(&mut self, file: &str, slices: &[ItemSlice], fresh: bool) -> String {
        let now = slices
            .iter()
            .map(|slice| (slice.id.clone(), crate::patch::hash_text(&slice.text)))
            .collect::<Vec<_>>();
        let before = if fresh { None } else { self.files.get(file) };
        let out = match before {
            None => slices.iter().map(|slice| slice.text.as_str()).collect(),
            Some(before) if *before == now => "no changes since the last read\n".to_string(),
            Some(before) => changes(before, &now, slices),
        };
        self.files.insert(file.to_string(), now);
        out
    }

    /// Forget a file, as when it was shown whole without items to record.
    pub fn forget(&mut self, file: &str) {
        self.files.remove(file);
    }
}

fn changes(before: &[(String, String)], now: &[(String, String)], slices: &[ItemSlice]) -> String {
    let known = before
        .iter()
        .map(|(id, hash)| (id.as_str(), hash.as_str()))
        .collect::<BTreeMap<_, _>>();
    let mut out = String::new();
    let mut unchanged = Vec::new();
    for ((id, hash), slice) in now.iter().zip(slices) {
        if known.get(id.as_str()) == Some(&hash.as_str()) {
            unchanged.push(id.as_str());
            continue;
        }
        flush(&mut out, &mut unchanged);
        out.push_str(&slice.text);
        if !slice.text.ends_with('\n') {
            out.push('\n');
        }
    }
    flush(&mut out, &mut unchanged);
    let removed = before
        .iter()
        .filter(|(id, _)| !now.iter().any(|(current, _)| current == id))
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>();
    if !removed.is_empty() {
        out.push_str(&format!("removed: {}\n", removed.join(" ")));
    }
    out
}

fn flush(out: &mut String, unchanged: &mut Vec<&str>) {
    if !unchanged.is_empty() {
        out.push_str(&format!("unchanged: {}\n", unchanged.join(" ")));
        unchanged.clear();
    }
}
