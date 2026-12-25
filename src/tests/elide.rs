// Opt-in elision: `@elide(let_types)` (token plan step 3).
//
// The language is explicit by default. A file that declares an elision at its
// top may leave out what the compiler restores exactly; the parser puts it
// back, so every pass, and the canonical form, sees the explicit program, and
// the formatter writes the file in the style it declares.

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const ELIDED: &str = "\
@elide(let_types)

struct Point:
    x: i64
    y: i64


fn norm(p: Point) -> i64:
    return p.x * p.x + p.y * p.y


fn summary(points: Vec[Point]) -> str effects [alloc]:
    let total: i64 = 0
    let names = [\"a\", \"b\"]
    for p in points:
        let n = norm(p)
        if n > 10:
            let big = n * 2
            total += big
        else:
            total += n
    let first = names.first()
    match first:
        case Some(name):
            let shown = f\"{name}={total}\"
            return shown
        case None:
            return \"none\"
";

const EXPLICIT: &str = "\
struct Point:
    x: i64
    y: i64


fn norm(p: Point) -> i64:
    return p.x * p.x + p.y * p.y


fn summary(points: Vec[Point]) -> str effects [alloc]:
    let total: i64 = 0
    let names: Vec[str] = [\"a\", \"b\"]
    for p in points:
        let n: i64 = norm(p)
        if n > 10:
            let big: i64 = n * 2
            total += big
        else:
            total += n
    let first: Option[str] = names.first()
    match first:
        case Some(name):
            let shown: str = f\"{name}={total}\"
            return shown
        case None:
            return \"none\"
";

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn an_elided_file_is_its_explicit_program() {
    let elided = parse_human(ELIDED).expect("the elided file should parse");
    let explicit = parse_human(EXPLICIT).expect("the explicit file should parse");
    assert!(elided.elide.let_types && !explicit.elide.let_types);
    // Every pass sees the restored types: the same canonical form, the same
    // check, the same run.
    assert_eq!(elided.to_canonical_json(), explicit.to_canonical_json());
    assert!(crate::typecheck::check(&elided).is_empty());
    let args = "{\"args\": {\"points\": [{\"x\": 3, \"y\": 4}, {\"x\": 1, \"y\": 1}]}}";
    let report = run_entry_json(&elided, "summary", args).unwrap();
    assert!(report.contains("\"return\": \"a=52\""), "{report}");
}

#[test]
fn a_file_is_written_in_the_style_it_declares() {
    let elided = parse_human(ELIDED).unwrap();
    assert_eq!(crate::format::format_human(&elided), ELIDED);
    // `fgx fmt --explicit` writes everything and drops the declaration.
    let explicit = crate::elide::explicit(&elided);
    assert_eq!(crate::format::format_human(&explicit), EXPLICIT);
    // Declaring the elision on the explicit file writes the elided one: what
    // is left out is exactly what would be put back.
    let mut declared = parse_human(EXPLICIT).unwrap();
    declared.elide.declare("let_types").unwrap();
    assert_eq!(crate::format::format_human(&declared), ELIDED);
    // An untyped literal says no type, so its binding keeps its own.
    assert!(ELIDED.contains("let total: i64 = 0"));
}

#[test]
fn the_agent_view_declares_and_elides_too() {
    let elided = parse_human(ELIDED).unwrap();
    let agent = crate::format::format_agent(&elided);
    assert!(agent.starts_with("ELIDE let_types\n"), "{agent}");
    assert!(agent.contains("LET n = norm(p)"), "{agent}");
    assert!(agent.contains("LET total: i64 = 0"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert!(reparsed.elide.let_types);
    assert_eq!(reparsed.to_canonical_json(), elided.to_canonical_json());
    assert_eq!(crate::format::format_agent(&reparsed), agent);
}

#[test]
fn a_declaration_comes_first_and_names_a_known_kind() {
    let after = parse_human("fn f() -> i64:\n    return 0\n\n\n@elide(let_types)\n").unwrap_err();
    assert!(
        after.contains("@elide(...) declares how a whole file is written, so it comes before the file's first item"),
        "{after}"
    );
    let unknown =
        parse_human("@elide(let_types, effects)\n\nfn f() -> i64:\n    return 0\n").unwrap_err();
    assert!(
        unknown.contains("unknown elision 'effects'; the kinds are let_types"),
        "{unknown}"
    );
    let agent = parse_agent("F f() -> i64 {\n  R 0\n}\nELIDE let_types\n").unwrap_err();
    assert!(
        agent.contains("ELIDE declares how a whole file is written"),
        "{agent}"
    );
}

#[test]
fn a_let_without_a_type_says_what_would_give_it_one() {
    assert_eq!(
        lines("fn f(n: i64) -> i64:\n    let a = n + 1\n    let b = 0\n    return a + b\n"),
        vec![
            "local_type_required @function.f: let binding 'a' requires an explicit type, here i64; a file that declares `@elide(let_types)` may leave out one its initializer gives",
            "local_type_required @function.f: let binding 'b' requires an explicit type: an untyped literal or an empty list does not say which (found $int)",
        ]
    );
    // An elided file restores `a`; `b` still needs its type.
    assert_eq!(
        lines("@elide(let_types)\n\nfn f(n: i64) -> i64:\n    let a = n + 1\n    let b = 0\n    return a + b\n"),
        vec!["local_type_required @function.f: let binding 'b' requires an explicit type: an untyped literal or an empty list does not say which (found $int)"]
    );
}

#[test]
fn a_notebooks_cells_elide_as_functions_do() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/notebooks/triage.fgx"
    ))
    .unwrap();
    let mut program = parse_human(&source).unwrap();
    program.elide.declare("let_types").unwrap();
    let elided = crate::format::format_human(&program);
    assert!(elided.starts_with("@elide(let_types)\n"), "{elided}");
    let reparsed = parse_human(&elided).unwrap();
    assert!(crate::typecheck::check(&reparsed).is_empty());
    assert_eq!(
        reparsed.to_canonical_json(),
        parse_human(&source).unwrap().to_canonical_json()
    );
    assert_eq!(
        crate::format::format_human(&crate::elide::explicit(&reparsed)),
        crate::format::format_human(&parse_human(&source).unwrap())
    );
}
