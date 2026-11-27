// Notebooks: a file's cells, run in order in one session.
//
// `cell <name>:` holds statements and `cell <name> markdown:` holds prose.
// Code cells share a session, so a binding one makes is in scope for the
// next; each declares its effects, and is checked as a function over the
// session before it. `show` and `markdown` produce a cell's outputs.

use crate::interp::notebook::run_notebook;
use crate::parser::{parse_agent, parse_human};

fn diagnostics(source: &str) -> Vec<(String, String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.node, diagnostic.message))
        .collect()
}

fn example() -> crate::ast::Program {
    let path = "examples/notebooks/triage.fgx";
    let source = std::fs::read_to_string(path).unwrap();
    crate::parser::parse_file(std::path::Path::new(path), &source).unwrap()
}

#[test]
fn the_example_notebook_checks_and_runs_cell_by_cell() {
    let program = example();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let run = run_notebook(&program);
    assert!(run.ok(), "{run:?}");
    let summary = run
        .cells
        .iter()
        .map(|cell| (cell.id.as_str(), cell.kind, cell.status, cell.outputs.len()))
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        vec![
            ("@cell.intro", "markdown", "shown", 0),
            ("@cell.load", "code", "ok", 1),
            ("@cell.models", "markdown", "shown", 0),
            ("@cell.classify", "code", "ok", 2),
            ("@cell.overview", "markdown", "shown", 0),
            ("@cell.chart", "code", "ok", 1),
        ]
    );
    // A list of records is a table, its columns in the struct's field order.
    let table = &run.cells[1].outputs[0];
    assert_eq!(table.mime, "application/vnd.forgentex.table+json");
    assert!(
        table
            .data
            .starts_with("{\"columns\": [\"severity\", \"service\", \"message\"]"),
        "{}",
        table.data
    );
    // The second cell used the first one's `reports`.
    let classify = &run.cells[3];
    assert_eq!(classify.outputs[0].mime, "text/markdown");
    assert_eq!(
        classify.outputs[0].data,
        "\"**2 of 4** reports page someone.\""
    );
    assert!(
        classify.outputs[1].data.contains("\"auth\""),
        "{:?}",
        classify.outputs
    );
    assert!(
        !classify.outputs[1].data.contains("\"billing\""),
        "{:?}",
        classify.outputs
    );
}

#[test]
fn a_notebook_round_trips_through_both_syntaxes() {
    let path = "examples/notebooks/triage.fgx";
    let source = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let program = example();
    assert_eq!(crate::format::format_human(&program), source);
    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("MDCELL intro\n"), "{agent}");
    assert!(agent.contains("CELL load effects[alloc] {\n"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(
        canonical.contains("\"cell_kind\": \"markdown\""),
        "{canonical}"
    );
    assert!(canonical.contains("\"@cell.load.stmt.0\""), "{canonical}");
}

#[test]
fn a_cell_sees_the_session_before_it_and_nothing_after() {
    let found = diagnostics(
        "cell first:\n    let total: i64 = later + 1\n\n\ncell second:\n    let later: i64 = 2\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "unknown_symbol");
    assert_eq!(found[0].1, "@cell.first");
    // A later cell sees an earlier one's binding, with its declared type.
    let typed =
        diagnostics("cell first:\n    let n: i64 = 2\n\n\ncell second:\n    let s: str = n\n");
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert_eq!(typed[0].0, "type_mismatch");
    assert_eq!(typed[0].1, "@cell.second");
}

#[test]
fn cells_have_rules_of_their_own() {
    let returns = diagnostics("cell first:\n    let n: i64 = 1\n    return\n");
    assert_eq!(returns.len(), 1, "{returns:?}");
    assert_eq!(returns[0].0, "return_in_cell");
    let twice = diagnostics("cell same:\n    let a: i64 = 1\n\n\ncell same:\n    let b: i64 = 2\n");
    assert!(
        twice.iter().any(|(code, _, _)| code == "duplicate_cell"),
        "{twice:?}"
    );
    // A cell declares its effects as a function does.
    let effects = diagnostics("cell build:\n    let xs: Vec[i64] = [1]\n");
    assert_eq!(effects.len(), 1, "{effects:?}");
    assert_eq!(effects[0].0, "undeclared_effect");
    assert_eq!(effects[0].1, "@cell.build");
}

#[test]
fn a_cell_that_fails_or_stops_ends_the_run() {
    let program = parse_human(
        "cell parse:\n    let n: i64 = \"x7\".to_int().ok_or(\"not a number\")?\n    show(n)\n\n\ncell after:\n    show(\"never\")\n",
    )
    .unwrap();
    assert!(crate::typecheck::check(&program).is_empty());
    let run = run_notebook(&program);
    assert!(!run.ok());
    assert_eq!(run.cells[0].status, "stopped");
    assert!(
        run.cells[0]
            .error
            .as_deref()
            .unwrap()
            .contains("not a number"),
        "{run:?}"
    );
    assert_eq!(run.cells[1].status, "skipped");
    assert!(run.to_json().contains("\"status\": \"stopped\""));

    // Arithmetic traps at the declared width, including on a binding an
    // earlier cell made.
    let program = parse_human(
        "cell first:\n    let x: i32 = 2147483647\n\n\ncell second:\n    let y: i32 = x + 1\n",
    )
    .unwrap();
    let run = run_notebook(&program);
    assert_eq!(run.cells[1].status, "error", "{run:?}");
    assert!(
        run.cells[1].error.as_deref().unwrap().contains("overflow"),
        "{run:?}"
    );
}

#[test]
fn show_presents_a_value_by_its_shape() {
    let program = parse_human(
        "@copy\nstruct P:\n    x: i64\n    name: str\n\n\ncell all effects [alloc]:\n    show(5)\n    show(\"text\")\n    show([1, 2])\n    let m: Map[str, i64] = map_new()\n    m.set(\"a\", 1)\n    show(m)\n    show(P(x: 1, name: \"p\"))\n    show(\"7\".to_int())\n    markdown(\"*prose*\")\n",
    )
    .unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let run = run_notebook(&program);
    let outputs = run.cells[0]
        .outputs
        .iter()
        .map(|display| (display.mime.as_str(), display.data.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        outputs,
        vec![
            ("text/plain", "\"5\""),
            ("text/plain", "\"text\""),
            (
                "application/vnd.forgentex.table+json",
                "{\"columns\": [\"value\"], \"rows\": [[1], [2]]}"
            ),
            (
                "application/vnd.forgentex.table+json",
                "{\"columns\": [\"key\", \"value\"], \"rows\": [[\"a\", 1]]}"
            ),
            (
                "application/vnd.forgentex.table+json",
                "{\"columns\": [\"field\", \"value\"], \"rows\": [[\"x\", 1], [\"name\", \"p\"]]}"
            ),
            ("text/plain", "\"Option.Some(7)\""),
            ("text/markdown", "\"*prose*\""),
        ]
    );
}
