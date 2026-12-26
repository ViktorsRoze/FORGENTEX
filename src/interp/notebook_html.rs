//! A notebook run as one self-contained HTML page: the report a person reads
//! to review what a notebook did, cell by cell.
//!
//! The page leads with the run's outcome — how many cells ran, and whether any
//! failed or stopped — and then follows the notebook in order: prose rendered,
//! each code cell with its status, the effects it declared, its source behind
//! a disclosure, and its outputs as text, tables, or charts. Nothing loads
//! from the network; the page works opened from disk. Light and dark come from
//! the reader's setting, or a `data-theme` on the root.

use super::notebook::{CellRun, NotebookRun};
use super::*;
use crate::ast::{CellBody, Item};
use crate::markdown::{escape, to_html as markdown_html};

/// How a page wraps the report: a complete document to open from disk, or
/// the title, styles, and content alone, for a host that supplies the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageForm {
    Document,
    Fragment,
}

/// The viewer for media, the one the editor uses, module by module, each
/// after those it imports.
const VIEWER: &[&str] = &[
    include_str!("../../tools/vscode/forgentex/viewer_math.js"),
    include_str!("../../tools/vscode/forgentex/viewer_documents.js"),
    include_str!("../../tools/vscode/forgentex/viewer_graphs.js"),
    include_str!("../../tools/vscode/forgentex/renderer.js"),
];

/// The viewer as one script, for a page to carry: the modules in order,
/// without the lines that import one from another.
fn viewer_script() -> String {
    VIEWER
        .iter()
        .flat_map(|module| module.lines())
        .filter(|line| !line.starts_with("import {"))
        .flat_map(|line| [line, "\n"])
        .collect()
}

impl NotebookRun {
    /// The run as an HTML page. `program` supplies each cell's source and
    /// declared effects; `file` names the notebook.
    pub fn to_html(&self, program: &Program, file: &str, form: PageForm) -> String {
        let title = self.page_title(file);
        let mut body = String::new();
        body.push_str(&self.header(file));
        for cell in &self.cells {
            body.push_str(&match cell.kind {
                "markdown" => format!(
                    "<section class=\"prose\" id=\"{}\">\n{}</section>\n",
                    anchor(&cell.id),
                    markdown_html(cell.text.as_deref().unwrap_or(""))
                ),
                _ => code_cell(cell, program),
            });
        }
        body.push_str(
            "<footer class=\"foot\">Rendered by <code>fgx notebook render</code> from a run of every cell, in order, in one session.</footer>\n",
        );
        let shows_media = self
            .cells
            .iter()
            .flat_map(|cell| &cell.outputs)
            .any(|display| display.mime == crate::media::MEDIA_MIME);
        if shows_media {
            body.push_str(&format!(
                "<script type=\"module\">\n{}mountAll();\n</script>\n",
                viewer_script()
            ));
        }
        let head = format!(
            "<title>{}</title>\n<meta name=\"claude:viewport-fit-sides\" content=\"cover\">\n<style>\n{}</style>\n",
            escape(&title),
            STYLE
        );
        let content = format!("{head}<main class=\"page\">\n{body}</main>\n");
        match form {
            PageForm::Fragment => content,
            PageForm::Document => format!(
                "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">\n{head}</head>\n<body>\n<main class=\"page\">\n{body}</main>\n</body>\n</html>\n"
            ),
        }
    }

    /// The notebook's own name: its first heading, or its file's.
    fn page_title(&self, file: &str) -> String {
        self.cells
            .iter()
            .filter_map(|cell| cell.text.as_deref())
            .flat_map(str::lines)
            .find_map(|line| line.strip_prefix("# "))
            .map(|heading| heading.trim().to_string())
            .unwrap_or_else(|| file_stem(file))
    }

    /// The outcome first: which notebook, and how its cells ended.
    fn header(&self, file: &str) -> String {
        let code = self
            .cells
            .iter()
            .filter(|cell| cell.kind == "code")
            .collect::<Vec<_>>();
        let count = |status: &str| code.iter().filter(|cell| cell.status == status).count();
        let mut pills = String::new();
        for (status, label) in [
            ("ok", "ran"),
            ("error", "failed"),
            ("stopped", "stopped"),
            ("skipped", "skipped"),
        ] {
            let n = count(status);
            if n > 0 || status == "ok" {
                pills.push_str(&format!(
                    "<span class=\"pill {status}\">{}<span>{n} {label}</span></span>",
                    status_icon(status)
                ));
            }
        }
        let outcome = if self.ok() {
            "Every code cell ran to its end."
        } else {
            "The run stopped at a cell; the cells after it did not run."
        };
        format!(
            "<header class=\"head\">\n<p class=\"eyebrow\">Forgentex notebook · <code>{}</code></p>\n<div class=\"summary\">{pills}</div>\n<p class=\"outcome\">{outcome}</p>\n</header>\n",
            escape(&file_name(file))
        )
    }
}

fn code_cell(cell: &CellRun, program: &Program) -> String {
    let decl = program.items.iter().find_map(|item| match item {
        Item::Cell(decl) if decl.id == cell.id => Some(decl),
        _ => None,
    });
    let effects = match decl.map(|decl| &decl.body) {
        Some(CellBody::Code { effects, .. }) if !effects.is_empty() => effects
            .iter()
            .map(|effect| format!("<span class=\"chip\">{}</span>", escape(effect)))
            .collect::<String>(),
        _ => "<span class=\"chip quiet\">no effects</span>".to_string(),
    };
    let source = decl
        .map(|decl| {
            format!(
                "<details class=\"source\"><summary>Source</summary><div class=\"scroll\"><pre><code>{}</code></pre></div></details>\n",
                escape(crate::format::format_cell_source(decl).trim_end())
            )
        })
        .unwrap_or_default();
    let mut outputs = cell.outputs.iter().map(display_html).collect::<String>();
    if let Some(error) = &cell.error {
        outputs.push_str(&format!(
            "<div class=\"callout {}\" role=\"note\">{}<div><strong>{}</strong><pre>{}</pre></div></div>\n",
            cell.status,
            status_icon(cell.status),
            if cell.status == "stopped" { "The cell stopped" } else { "The cell failed" },
            escape(error)
        ));
    }
    if cell.status == "skipped" {
        outputs
            .push_str("<p class=\"skipped\">Not run: an earlier cell stopped the notebook.</p>\n");
    }
    format!(
        "<section class=\"cell {status}\" id=\"{id_anchor}\">\n<div class=\"cell-head\"><span class=\"pill {status}\">{icon}<span>{label}</span></span><code class=\"cell-id\">{id}</code><span class=\"chips\">{effects}</span></div>\n{source}<div class=\"outputs\">\n{outputs}</div>\n</section>\n",
        status = cell.status,
        id_anchor = anchor(&cell.id),
        icon = status_icon(cell.status),
        label = status_label(cell.status),
        id = escape(&cell.id),
    )
}

/// One display as HTML, from the richest rendering it carries.
fn display_html(display: &Display) -> String {
    let parsed = JsonParser::new(&display.data).parse().ok();
    match (display.mime.as_str(), parsed) {
        ("text/plain", Some(JsonValue::String(text))) => {
            format!(
                "<div class=\"scroll\"><pre class=\"text\">{}</pre></div>\n",
                escape(&text)
            )
        }
        ("text/markdown", Some(JsonValue::String(text))) => {
            format!(
                "<div class=\"prose out\">\n{}</div>\n",
                markdown_html(&text)
            )
        }
        ("application/vnd.forgentex.table+json", Some(JsonValue::Object(table))) => {
            table_html(&table).unwrap_or_else(|| raw(display))
        }
        ("application/vnd.forgentex.chart+json", Some(JsonValue::Object(chart))) => {
            let svg = display
                .also
                .iter()
                .find(|other| other.mime == "image/svg+xml")
                .and_then(|svg| match JsonParser::new(&svg.data).parse() {
                    Ok(JsonValue::String(svg)) => Some(svg),
                    _ => None,
                });
            let data = chart_table(&chart).unwrap_or_default();
            match svg {
                Some(svg) => format!(
                    "<figure class=\"chart\"><div class=\"scroll\">{svg}</div><details class=\"data\"><summary>Data</summary>{data}</details></figure>\n"
                ),
                None => data,
            }
        }
        (crate::media::MEDIA_MIME, Some(_)) => {
            // Inside a script element only `<` could end it early, and JSON
            // may spell it as an escape. Without scripts, a line says what
            // is not shown.
            let text = display.also.first().map(display_html).unwrap_or_default();
            format!(
                "<div class=\"media\" data-fgx-media><script type=\"application/json\">{}</script><noscript>{text}</noscript></div>\n",
                display.data.replace('<', "\\u003c")
            )
        }
        _ => raw(display),
    }
}

fn raw(display: &Display) -> String {
    format!(
        "<div class=\"scroll\"><pre class=\"text\">{}</pre></div>\n",
        escape(&display.data)
    )
}

fn table_html(table: &std::collections::BTreeMap<String, JsonValue>) -> Option<String> {
    let JsonValue::Array(columns) = table.get("columns")? else {
        return None;
    };
    let JsonValue::Array(rows) = table.get("rows")? else {
        return None;
    };
    let rows = rows
        .iter()
        .map(|row| match row {
            JsonValue::Array(cells) => Some(cells),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    // A column of numbers aligns right, its heading with it, so digits line
    // up by place; a column with any text in it stays left.
    let numeric = (0..columns.len())
        .map(|index| {
            let values = rows.iter().filter_map(|cells| cells.get(index));
            let mut values = values
                .filter(|value| !matches!(value, JsonValue::Null))
                .peekable();
            values.peek().is_some()
                && values.all(|value| {
                    matches!(
                        value,
                        JsonValue::Int(_) | JsonValue::UInt(_) | JsonValue::Float(_)
                    )
                })
        })
        .collect::<Vec<_>>();
    let class = |index: usize| {
        if numeric.get(index).copied().unwrap_or(false) {
            " class=\"num\""
        } else {
            ""
        }
    };
    let mut out = String::from("<div class=\"scroll\"><table>\n<thead><tr>");
    for (index, column) in columns.iter().enumerate() {
        out.push_str(&format!(
            "<th scope=\"col\"{}>{}</th>",
            class(index),
            escape(&cell_text(column))
        ));
    }
    out.push_str("</tr></thead>\n<tbody>\n");
    for cells in rows {
        out.push_str("<tr>");
        for (index, cell) in cells.iter().enumerate() {
            out.push_str(&format!(
                "<td{}>{}</td>",
                class(index),
                escape(&cell_text(cell))
            ));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table></div>\n");
    Some(out)
}

/// A chart's data as a table: one row per label, a column per series.
fn chart_table(chart: &std::collections::BTreeMap<String, JsonValue>) -> Option<String> {
    let JsonValue::Array(labels) = chart.get("labels")? else {
        return None;
    };
    let JsonValue::Array(series) = chart.get("series")? else {
        return None;
    };
    let named = series
        .iter()
        .filter_map(|series| match series {
            JsonValue::Object(fields) => match (fields.get("name"), fields.get("values")) {
                (Some(JsonValue::String(name)), Some(JsonValue::Array(values))) => {
                    Some((name.clone(), values.clone()))
                }
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut columns = vec![JsonValue::String(String::new())];
    columns.extend(
        named
            .iter()
            .map(|(name, _)| JsonValue::String(name.clone())),
    );
    let rows = labels
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let mut row = vec![label.clone()];
            // A chart's values travel as floats; a whole one reads as the
            // chart labels it, `4` and not `4.0`.
            row.extend(named.iter().map(|(_, values)| match values.get(index) {
                Some(JsonValue::Float(value)) if value.fract() == 0.0 && value.abs() < 1e15 => {
                    JsonValue::Int(*value as i64)
                }
                Some(value) => value.clone(),
                None => JsonValue::Null,
            }));
            JsonValue::Array(row)
        })
        .collect::<Vec<_>>();
    let mut table = std::collections::BTreeMap::new();
    table.insert("columns".to_string(), JsonValue::Array(columns));
    table.insert("rows".to_string(), JsonValue::Array(rows));
    table_html(&table)
}

fn cell_text(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => String::new(),
        JsonValue::Bool(value) => value.to_string(),
        JsonValue::Int(value) => value.to_string(),
        JsonValue::UInt(value) => value.to_string(),
        JsonValue::Float(value) => crate::format::float_text(*value),
        JsonValue::String(text) => text.clone(),
        JsonValue::Array(items) => items.iter().map(cell_text).collect::<Vec<_>>().join(", "),
        JsonValue::Object(fields) => fields
            .iter()
            .map(|(key, value)| format!("{key}: {}", cell_text(value)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// A status never relies on colour: each has an icon and a word.
fn status_icon(status: &str) -> &'static str {
    match status {
        "ok" => "<svg class=\"icon\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"M3.5 8.5l3 3 6-7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>",
        "error" => "<svg class=\"icon\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"M4.5 4.5l7 7M11.5 4.5l-7 7\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"/></svg>",
        "stopped" => "<svg class=\"icon\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><rect x=\"4.5\" y=\"4.5\" width=\"7\" height=\"7\" rx=\"1\" fill=\"currentColor\"/></svg>",
        _ => "<svg class=\"icon\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"M4 8h8\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"/></svg>",
    }
}

fn status_label(status: &str) -> &'static str {
    match status {
        "ok" => "Ran",
        "error" => "Failed",
        "stopped" => "Stopped",
        _ => "Skipped",
    }
}

fn anchor(id: &str) -> String {
    escape(&id.trim_start_matches('@').replace('.', "-"))
}

fn file_name(file: &str) -> String {
    std::path::Path::new(file)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| file.to_string())
}

fn file_stem(file: &str) -> String {
    std::path::Path::new(file)
        .file_stem()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| file.to_string())
}

/// The page's look. One reading column, as a notebook is read top to bottom;
/// the run's outcome first; code cells set apart on the surface, prose not.
/// The neutrals and status colours are the charts' own, so a chart sits in
/// the page as part of it.
const STYLE: &str = r#"/* layout: one reading column — outcome first, then the notebook in order */
:root {
  --bg: #f9f9f7;
  --surface: #fcfcfb;
  --ink: #0b0b0b;
  --ink-2: #52514e;
  --muted: #6f6d68;
  --rule: #e1e0d9;
  --accent: #2a78d6;
  --good: #0a7d0a;
  --good-wash: rgba(12, 163, 12, 0.10);
  --warn: #8a5a00;
  --warn-wash: rgba(250, 178, 25, 0.16);
  --bad: #c22f2f;
  --bad-wash: rgba(208, 59, 59, 0.10);
  --sans: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  --mono: ui-monospace, "SF Mono", "Cascadia Code", Consolas, "Liberation Mono", monospace;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #0d0d0d; --surface: #1a1a19; --ink: #f0efec; --ink-2: #c3c2b7; --muted: #9a988f;
    --rule: #2c2c2a; --accent: #6aa8f0; --good: #3fc23f; --good-wash: rgba(12, 163, 12, 0.18);
    --warn: #fab219; --warn-wash: rgba(250, 178, 25, 0.14); --bad: #f07070; --bad-wash: rgba(208, 59, 59, 0.18);
    color-scheme: dark;
  }
}
:root[data-theme="dark"] {
  --bg: #0d0d0d; --surface: #1a1a19; --ink: #f0efec; --ink-2: #c3c2b7; --muted: #9a988f;
  --rule: #2c2c2a; --accent: #6aa8f0; --good: #3fc23f; --good-wash: rgba(12, 163, 12, 0.18);
  --warn: #fab219; --warn-wash: rgba(250, 178, 25, 0.14); --bad: #f07070; --bad-wash: rgba(208, 59, 59, 0.18);
  color-scheme: dark;
}
body {
  margin: 0;
  background: var(--bg);
  color: var(--ink);
  font: 15px/1.6 var(--sans);
}
.page {
  max-width: 820px;
  margin: 0 auto;
  padding-block: 40px 56px;
  padding-left: max(16px, env(safe-area-inset-left, 0px));
  padding-right: max(16px, env(safe-area-inset-right, 0px));
  display: flex;
  flex-direction: column;
  gap: 28px;
}
code, pre { font-family: var(--mono); font-size: 13px; }
a { color: var(--accent); }
:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 4px; }
.head { display: flex; flex-direction: column; gap: 10px; padding-bottom: 20px; border-bottom: 1px solid var(--rule); }
.eyebrow { margin: 0; color: var(--muted); font-size: 12px; letter-spacing: 0.04em; text-transform: uppercase; }
.eyebrow code { text-transform: none; letter-spacing: 0; color: var(--ink-2); }
.summary { display: flex; flex-wrap: wrap; gap: 8px; }
.outcome { margin: 0; color: var(--ink-2); }
.pill {
  display: inline-flex; align-items: center; gap: 6px;
  padding: 2px 10px 2px 8px; border-radius: 999px;
  font-size: 12px; font-weight: 600; letter-spacing: 0.02em; white-space: nowrap;
}
.pill.ok { color: var(--good); background: var(--good-wash); }
.pill.error { color: var(--bad); background: var(--bad-wash); }
.pill.stopped { color: var(--warn); background: var(--warn-wash); }
.pill.skipped { color: var(--muted); background: transparent; box-shadow: inset 0 0 0 1px var(--rule); }
.icon { width: 14px; height: 14px; flex: none; }
.prose { min-width: 0; }
.prose > :first-child { margin-top: 0; }
.prose > :last-child { margin-bottom: 0; }
.prose h1 { font-size: 30px; line-height: 1.2; letter-spacing: -0.015em; text-wrap: balance; margin: 0 0 12px; }
.prose h2 { font-size: 21px; line-height: 1.3; text-wrap: balance; margin: 24px 0 8px; }
.prose h3 { font-size: 17px; margin: 20px 0 6px; }
.prose p, .prose li { max-width: 68ch; color: var(--ink); }
.prose code { background: var(--surface); box-shadow: inset 0 0 0 1px var(--rule); padding: 1px 5px; border-radius: 4px; }
.prose blockquote { margin: 0; padding-left: 14px; border-left: 2px solid var(--rule); color: var(--ink-2); }
.cell {
  min-width: 0;
  background: var(--surface);
  border: 1px solid var(--rule);
  border-radius: 10px;
  padding: 14px 16px 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.cell-head { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; }
.cell-id { color: var(--ink-2); font-size: 13px; }
.chips { display: flex; flex-wrap: wrap; gap: 6px; margin-left: auto; }
.chip {
  font-family: var(--mono); font-size: 11px; color: var(--ink-2);
  padding: 1px 7px; border-radius: 4px; box-shadow: inset 0 0 0 1px var(--rule);
}
.chip.quiet { color: var(--muted); }
details > summary { cursor: pointer; color: var(--ink-2); font-size: 13px; width: fit-content; }
details > summary:hover { color: var(--ink); }
.source pre, .text { margin: 8px 0 0; padding: 12px 14px; background: var(--bg); border-radius: 6px; line-height: 1.5; }
.text { margin: 0; white-space: pre; }
.outputs { display: flex; flex-direction: column; gap: 14px; min-width: 0; }
.outputs:empty { display: none; }
.scroll { overflow-x: auto; min-width: 0; }
table { border-collapse: collapse; font-size: 13px; }
th, td { text-align: left; padding: 6px 14px 6px 0; border-bottom: 1px solid var(--rule); vertical-align: top; }
th { color: var(--muted); font-weight: 600; font-size: 12px; }
th.num { text-align: right; }
td.num { text-align: right; font-variant-numeric: tabular-nums; font-family: var(--mono); font-size: 12.5px; }
tbody tr:last-child td { border-bottom: none; }
.chart { margin: 0; display: flex; flex-direction: column; gap: 8px; }
/* a chart shrinks to the column, but not past where its labels stay legible; narrower, it scrolls */
.chart svg { max-width: 100%; min-width: 480px; height: auto; display: block; }
.data table { margin-top: 8px; }
.callout { display: flex; gap: 10px; align-items: flex-start; padding: 10px 12px; border-radius: 8px; }
.callout .icon { margin-top: 3px; }
.callout pre { margin: 4px 0 0; white-space: pre-wrap; word-break: break-word; }
.callout.error { color: var(--bad); background: var(--bad-wash); }
.callout.stopped { color: var(--warn); background: var(--warn-wash); }
.callout strong, .callout pre { color: var(--ink); }
.skipped { margin: 0; color: var(--muted); font-size: 13px; }
.foot { color: var(--muted); font-size: 12px; border-top: 1px solid var(--rule); padding-top: 16px; }
@media (max-width: 480px) {
  .page { padding-block: 24px 40px; gap: 22px; }
  .prose h1 { font-size: 25px; }
  .chips { margin-left: 0; }
}
"#;
