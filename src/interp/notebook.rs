//! Running a notebook: its cells in file order, in one session.
//!
//! Code cells share an environment, so a binding one cell makes is there for
//! the next, as in Jupyter. Each cell's displays — what `show` and `markdown`
//! produced — are gathered with it. A cell that fails, or that a `?` stops,
//! ends the run: the cells after it are skipped rather than run against a
//! session missing what the failed cell would have made.

use super::*;
use crate::ast::{CellBody, Item, Param};

/// What running a notebook produced, cell by cell.
#[derive(Clone, Debug, PartialEq)]
pub struct NotebookRun {
    pub cells: Vec<CellRun>,
}

/// One cell's part of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct CellRun {
    pub id: String,
    pub name: String,
    /// `markdown` or `code`.
    pub kind: &'static str,
    /// `shown` for prose; `ok`, `error`, `stopped` (by a `?`), or `skipped`
    /// (after an earlier cell failed) for code.
    pub status: &'static str,
    /// A markdown cell's prose.
    pub text: Option<String>,
    pub outputs: Vec<Display>,
    pub error: Option<String>,
}

/// Run a checked notebook's cells in order.
pub fn run_notebook(program: &Program) -> NotebookRun {
    run_notebook_through(program, None)
}

/// Run a checked notebook's cells in order, stopping after the cell with this
/// id, as running one cell does when the session is rebuilt for it: every
/// cell before it runs first, so it sees the session it would in a full run.
pub fn run_notebook_through(program: &Program, through: Option<&str>) -> NotebookRun {
    run_notebook_live(program, through, None)
}

/// Run a notebook as `run_notebook_through` does, hosted when `live` is
/// given: a cell's call to a capsule runs its foreign code in the language's
/// real runtime, and files, endpoints, and environment variables are
/// reachable as granted, as for `fgx run --live`. Without it a capsule call
/// traps, and a run stays deterministic.
pub fn run_notebook_live(
    program: &Program,
    through: Option<&str>,
    live: Option<LiveGrants>,
) -> NotebookRun {
    let (io, net, capsules, host) = match live {
        Some(grants) => (
            Some(IoContext::new(grants.fs)),
            Some(NetContext::new(grants.net)),
            grants.capsules.then(|| {
                match grants.capsule_effects {
                    Some(allow) => CapsuleHost::with_effects(allow),
                    None => CapsuleHost::new(),
                }
                .with_warm(grants.policy.warm)
                .with_managed_policy(grants.policy.managed)
            }),
            host::Host::live(grants.env, grants.run),
        ),
        None => (None, None, None, host::Host::default()),
    };
    let interpreter = Interpreter {
        program,
        int_widths: std::cell::RefCell::new(Vec::new()),
        known: Default::default(),
        fir: None,
        io,
        net,
        capsules,
        concurrency: ConcurrencyTrace::default(),
        tracer: None,
        early_return: Default::default(),
        displays: Default::default(),
        console: super::console::Console::new(ConsoleMode::Displays),
        host,
    };
    let mut env = Env::new();
    let mut session: Vec<Param> = Vec::new();
    let mut failed = false;
    let mut cells = Vec::new();
    for item in &program.items {
        let Item::Cell(cell) = item else {
            continue;
        };
        let mut run = CellRun {
            id: cell.id.clone(),
            name: cell.name.clone(),
            kind: cell.kind_name(),
            status: "shown",
            text: None,
            outputs: Vec::new(),
            error: None,
        };
        match &cell.body {
            CellBody::Markdown(lines) => run.text = Some(lines.join("\n")),
            CellBody::Code { .. } if failed => run.status = "skipped",
            CellBody::Code { body, .. } => {
                interpreter.displays.borrow_mut().clear();
                interpreter.console.start_cell();
                // Settled as a function's body is; the session's bindings are
                // this cell's parameters.
                let mut settled = crate::notebook::cell_function(cell, &[], body, &session);
                let widths = crate::settle::function(program, &mut settled);
                let prepared = std::rc::Rc::new(Prepared {
                    body: settled.body,
                    widths,
                });
                let outcome = interpreter.with_int_widths(prepared.clone(), || {
                    let node = format!("{}.stmt", cell.id);
                    interpreter.run_body(&prepared.body, &mut env, &node)
                });
                run.outputs = std::mem::take(&mut *interpreter.displays.borrow_mut());
                match outcome {
                    Ok(Control::Return(value)) => {
                        run.status = "stopped";
                        run.error = Some(format!("stopped at `?` with {}", value_to_text(&value)));
                    }
                    Ok(_) => run.status = "ok",
                    Err(error) => {
                        run.status = "error";
                        run.error = Some(error);
                    }
                }
                failed = run.status != "ok";
                for (name, ty) in crate::notebook::cell_bindings(body) {
                    session.retain(|param| param.name != name);
                    session.push(Param::new(name, ty));
                }
            }
        }
        let last = through.is_some_and(|target| target == cell.id);
        cells.push(run);
        if last {
            break;
        }
    }
    NotebookRun { cells }
}

impl NotebookRun {
    /// Whether every code cell ran to its end.
    pub fn ok(&self) -> bool {
        self.cells
            .iter()
            .all(|cell| matches!(cell.status, "shown" | "ok"))
    }

    pub fn to_json(&self) -> String {
        let cells = self
            .cells
            .iter()
            .map(|cell| {
                let mut fields = vec![
                    format!("\"id\": {}", crate::json::string(&cell.id)),
                    format!("\"name\": {}", crate::json::string(&cell.name)),
                    format!("\"kind\": \"{}\"", cell.kind),
                    format!("\"status\": \"{}\"", cell.status),
                ];
                if let Some(text) = &cell.text {
                    fields.push(format!("\"text\": {}", crate::json::string(text)));
                }
                if cell.kind == "code" {
                    let outputs = cell
                        .outputs
                        .iter()
                        .map(display_json)
                        .collect::<Vec<_>>()
                        .join(", ");
                    fields.push(format!("\"outputs\": [{outputs}]"));
                }
                if let Some(error) = &cell.error {
                    fields.push(format!("\"error\": {}", crate::json::string(error)));
                }
                format!("    {{{}}}", fields.join(", "))
            })
            .collect::<Vec<_>>()
            .join(",\n");
        format!(
            "{{\n  \"schema\": \"forgentex.notebook_run.v1\",\n  \"status\": \"{}\",\n  \"cells\": [\n{cells}\n  ]\n}}\n",
            if self.ok() { "ok" } else { "stopped" }
        )
    }

    /// The run as a person reads it in a terminal: prose as written, values
    /// as text, tables aligned in columns.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for cell in &self.cells {
            out.push_str(&format!("── {} [{}]\n", cell.id, cell.status));
            if let Some(text) = &cell.text {
                for line in text.lines() {
                    out.push_str(&format!("  {line}\n"));
                }
            }
            for display in &cell.outputs {
                for line in display_text(display).lines() {
                    out.push_str(&format!("  {line}\n"));
                }
            }
            if let Some(error) = &cell.error {
                out.push_str(&format!("  ! {error}\n"));
            }
        }
        out
    }
}

impl Interpreter<'_> {
    /// How `show` presents a value. Text for a single value; a table for a
    /// list of records (columns in field order), a list of plain values, a
    /// map, or one record's fields; JSON for anything else.
    pub(in crate::interp) fn display_for(&self, value: &Value) -> Display {
        match value {
            Value::Int(_)
            | Value::UInt(_)
            | Value::Float(_)
            | Value::Bool(_)
            | Value::String(_) => {
                text_display(&display_value(value).unwrap_or_else(|_| value_to_text(value)))
            }
            Value::Variant { .. } => text_display(&value_to_text(value)),
            Value::Array(items) => {
                if let Some(Value::Struct(name, _)) = items.first() {
                    if items
                        .iter()
                        .all(|item| matches!(item, Value::Struct(other, _) if other == name))
                    {
                        let columns = self.field_order(name, items);
                        let rows = items
                            .iter()
                            .map(|item| {
                                let Value::Struct(_, fields) = item else {
                                    unreachable!("every item was checked to be this struct")
                                };
                                columns
                                    .iter()
                                    .map(|column| {
                                        fields
                                            .get(column)
                                            .map(value_to_json)
                                            .unwrap_or_else(|| "null".to_string())
                                    })
                                    .collect()
                            })
                            .collect();
                        return table_display(&columns, rows);
                    }
                }
                if !items.is_empty() && items.iter().all(is_plain) {
                    let rows = items.iter().map(|item| vec![value_to_json(item)]).collect();
                    return table_display(&["value".to_string()], rows);
                }
                json_display(value)
            }
            Value::Map(entries) => {
                let rows = entries
                    .iter()
                    .map(|(key, value)| vec![value_to_json(key), value_to_json(value)])
                    .collect();
                table_display(&["key".to_string(), "value".to_string()], rows)
            }
            Value::Struct(name, _) if name == crate::ast::TUPLE => {
                text_display(&value_to_text(value))
            }
            Value::Struct(name, fields) => {
                let columns = self.field_order(name, std::slice::from_ref(value));
                let rows = columns
                    .iter()
                    .map(|field| {
                        vec![
                            crate::json::string(field),
                            fields
                                .get(field)
                                .map(value_to_json)
                                .unwrap_or_else(|| "null".to_string()),
                        ]
                    })
                    .collect();
                table_display(&["field".to_string(), "value".to_string()], rows)
            }
            _ => json_display(value),
        }
    }

    /// A struct's fields in declaration order, so a table reads the way the
    /// struct is written; a struct the program does not declare is sorted.
    fn field_order(&self, name: &str, records: &[Value]) -> Vec<String> {
        if let Some(decl) = self.program.structs().find(|decl| decl.name == name) {
            return decl.fields.iter().map(|field| field.name.clone()).collect();
        }
        let mut names = records
            .iter()
            .filter_map(|record| match record {
                Value::Struct(_, fields) => Some(fields.keys().cloned().collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        names.sort();
        names.dedup();
        names
    }
}

/// A chart as a display: its data, with its SVG and its text alongside.
pub(in crate::interp) fn chart_display(chart: &crate::chart::Chart) -> Display {
    Display {
        mime: "application/vnd.forgentex.chart+json".to_string(),
        data: chart.to_json(),
        also: vec![
            Display {
                mime: "image/svg+xml".to_string(),
                data: crate::json::string(&chart.to_svg()),
                also: Vec::new(),
            },
            Display {
                mime: "text/plain".to_string(),
                data: crate::json::string(&chart.to_text()),
                also: Vec::new(),
            },
        ],
    }
}

/// Media: its bytes for a viewer, and a line about it for a terminal.
pub(in crate::interp) fn media_display(media: &crate::media::Media) -> Display {
    Display {
        mime: crate::media::MEDIA_MIME.to_string(),
        data: media.to_json(),
        also: vec![text_display(&media.to_text())],
    }
}

/// A chart's values as numbers.
pub(in crate::interp) fn chart_numbers(values: &[Value]) -> Result<Vec<f64>, String> {
    values
        .iter()
        .map(|value| match value {
            Value::Int(value) => Ok(*value as f64),
            Value::UInt(value) => Ok(*value as f64),
            Value::Float(value) => Ok(*value),
            _ => Err(trap("type_error", "a chart's values must be numbers")),
        })
        .collect()
}

fn is_plain(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_) | Value::UInt(_) | Value::Float(_) | Value::Bool(_) | Value::String(_)
    )
}

fn text_display(text: &str) -> Display {
    Display {
        mime: "text/plain".to_string(),
        data: crate::json::string(text),
        also: Vec::new(),
    }
}

fn json_display(value: &Value) -> Display {
    Display {
        mime: "application/json".to_string(),
        data: value_to_json(value),
        also: Vec::new(),
    }
}

/// `{"columns": [...], "rows": [[...], ...]}`, each cell a JSON value.
fn table_display(columns: &[String], rows: Vec<Vec<String>>) -> Display {
    let columns = columns
        .iter()
        .map(|column| crate::json::string(column))
        .collect::<Vec<_>>()
        .join(", ");
    let rows = rows
        .iter()
        .map(|row| format!("[{}]", row.join(", ")))
        .collect::<Vec<_>>()
        .join(", ");
    Display {
        mime: "application/vnd.forgentex.table+json".to_string(),
        data: format!("{{\"columns\": [{columns}], \"rows\": [{rows}]}}"),
        also: Vec::new(),
    }
}

/// A display as JSON: its MIME type and data, and any other renderings.
fn display_json(display: &Display) -> String {
    let also = if display.also.is_empty() {
        String::new()
    } else {
        format!(
            ", \"also\": [{}]",
            display
                .also
                .iter()
                .map(display_json)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "{{\"mime\": {}, \"data\": {}{also}}}",
        crate::json::string(&display.mime),
        display.data
    )
}

/// A display as plain text, for a terminal: its own text rendering if it
/// carries one.
fn display_text(display: &Display) -> String {
    if let Some(text) = display.also.iter().find(|other| other.mime == "text/plain") {
        return display_text(text);
    }
    match display.mime.as_str() {
        "text/plain" | "text/markdown" => match JsonParser::new(&display.data).parse() {
            Ok(JsonValue::String(text)) => text,
            _ => display.data.clone(),
        },
        "application/vnd.forgentex.table+json" => {
            table_text(&display.data).unwrap_or_else(|| display.data.clone())
        }
        _ => display.data.clone(),
    }
}

/// A table cell as text: a string as itself, anything else as written.
fn cell_text(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(value) => value.to_string(),
        JsonValue::Int(value) => value.to_string(),
        JsonValue::UInt(value) => value.to_string(),
        JsonValue::Float(value) => crate::format::float_text(*value),
        JsonValue::String(text) => text.clone(),
        JsonValue::Array(items) => format!(
            "[{}]",
            items.iter().map(cell_text).collect::<Vec<_>>().join(", ")
        ),
        JsonValue::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, value)| format!("{key}: {}", cell_text(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// A table's JSON as aligned columns.
fn table_text(data: &str) -> Option<String> {
    let value = JsonParser::new(data).parse().ok()?;
    let JsonValue::Object(fields) = value else {
        return None;
    };
    let Some(JsonValue::Array(columns)) = fields.get("columns") else {
        return None;
    };
    let Some(JsonValue::Array(rows)) = fields.get("rows") else {
        return None;
    };
    let mut grid = vec![columns.iter().map(cell_text).collect::<Vec<_>>()];
    for row in rows {
        let JsonValue::Array(cells) = row else {
            return None;
        };
        grid.push(cells.iter().map(cell_text).collect());
    }
    let widths = (0..grid[0].len())
        .map(|column| {
            grid.iter()
                .map(|row| {
                    row.get(column)
                        .map(|cell| cell.chars().count())
                        .unwrap_or(0)
                })
                .max()
                .unwrap_or(0)
        })
        .collect::<Vec<_>>();
    let line = |row: &[String]| {
        row.iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let mut out = vec![line(&grid[0])];
    out.push(
        widths
            .iter()
            .map(|width| "-".repeat(*width))
            .collect::<Vec<_>>()
            .join("  "),
    );
    out.extend(grid[1..].iter().map(|row| line(row)));
    Some(out.join("\n"))
}
