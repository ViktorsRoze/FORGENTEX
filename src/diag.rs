use crate::ast::Type;

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub code: String,
    pub node: String,
    pub message: String,
    pub expected: Option<String>,
    pub found: Option<String>,
    pub suggested_patches: Vec<String>,
}

impl Diagnostic {
    pub fn new(code: &str, node: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            node: node.into(),
            message: message.into(),
            expected: None,
            found: None,
            suggested_patches: Vec::new(),
        }
    }

    pub fn with_types(mut self, expected: &Type, found: &Type) -> Self {
        self.expected = Some(expected.to_agent());
        self.found = Some(found.to_agent());
        self
    }

    pub fn suggest(mut self, patch: &str) -> Self {
        self.suggested_patches.push(patch.to_string());
        self
    }
}

/// One diagnostic as one line, for anyone reading a terminal, agent or person:
/// `code node: message`, then the expected and found types where they say
/// something the message does not. The JSON report keeps every field; the line
/// keeps what a reader needs to act. Measured with o200k_base over fourteen
/// typical mistakes, the lines cost 284 tokens where the pretty JSON cost 885,
/// and since a tool's output stays in an agent's context for every later turn,
/// that difference is paid again on each one.
pub fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    let mut line = format!(
        "{} {}: {}",
        diagnostic.code, diagnostic.node, diagnostic.message
    );
    let message = diagnostic.message.as_str();
    match (
        adds(diagnostic.expected.as_deref(), message),
        adds(diagnostic.found.as_deref(), message),
    ) {
        (Some(expected), Some(found)) => {
            line.push_str(&format!(" (expected {expected}, found {found})"))
        }
        (Some(expected), None) => line.push_str(&format!(" (expected {expected})")),
        (None, Some(found)) => line.push_str(&format!(" (found {found})")),
        (None, None) => {}
    }
    line
}

/// Diagnostics as lines, one each, in order, without a trailing newline.
pub fn diagnostics_to_lines(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(diagnostic_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A type worth printing: known, and not already named by the message.
fn adds<'a>(ty: Option<&'a str>, message: &str) -> Option<&'a str> {
    ty.filter(|ty| *ty != "unknown" && !mentions(message, ty))
}

/// Whether `text` names `word` as a whole word, so `str` is not found inside
/// `struct`.
fn mentions(text: &str, word: &str) -> bool {
    let part_of_name = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(part_of_name) && !after.is_some_and(part_of_name)
    })
}

pub fn diagnostics_to_json(diagnostics: &[Diagnostic]) -> String {
    format!(
        "{{\n  \"schema\": \"{}\",\n  \"diagnostics\": {}\n}}",
        crate::public_compat::DIAGNOSTICS_SCHEMA,
        diagnostics_array_to_json(diagnostics)
    )
}

pub fn diagnostics_array_to_json(diagnostics: &[Diagnostic]) -> String {
    let mut out = String::from("[");
    for (idx, diagnostic) in diagnostics.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        out.push_str(&format!(
            "\n      \"error\": \"{}\",\n      \"node\": \"{}\",\n      \"message\": \"{}\"",
            escape(&diagnostic.code),
            escape(&diagnostic.node),
            escape(&diagnostic.message)
        ));
        if let Some(expected) = &diagnostic.expected {
            out.push_str(&format!(",\n      \"expected\": \"{}\"", escape(expected)));
        }
        if let Some(found) = &diagnostic.found {
            out.push_str(&format!(",\n      \"found\": \"{}\"", escape(found)));
        }
        out.push_str(",\n      \"suggested_patches\": [");
        for (patch_idx, patch) in diagnostic.suggested_patches.iter().enumerate() {
            if patch_idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("\"{}\"", escape(patch)));
        }
        out.push_str("]\n    }");
    }
    out.push_str("\n  ]");
    out
}

use crate::json::escape;
