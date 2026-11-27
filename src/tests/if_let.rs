// `if let Some(x) = opt:`: one case of a value, taken apart in one line.
//
// Taking the `Some` of an `Option` or the `Ok` of a `Result` was a `match` of
// two arms, one of them often empty. `if let` is that match, written as what
// it means; every pass reads it as the match it is.

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn parse(text: str) -> Result[i64, str]:
    if text == \"\":
        return Err(\"empty\")
    return Ok(42)


fn describe(xs: Vec[i64]) -> str effects [alloc]:
    let out: str = \"\"
    if let Some(top) = xs.max():
        out = f\"max {top}\"
    else:
        out = \"empty\"
    if let Ok(n) = parse(\"x\"):
        out = out + f\" n={n}\"
    if let Err(e) = parse(\"\"):
        out = out + f\" e={e}\"
    if let None = xs.first():
        out = out + \" none\"
    return out
";

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn if_let_runs_its_body_when_the_pattern_matches() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let full = run_entry_json(&program, "describe", "{\"args\": {\"xs\": [3, 9]}}").unwrap();
    assert!(
        full.contains("\"return\": \"max 9 n=42 e=empty\""),
        "{full}"
    );
    let empty = run_entry_json(&program, "describe", "{\"args\": {\"xs\": []}}").unwrap();
    assert!(
        empty.contains("\"return\": \"empty n=42 e=empty none\""),
        "{empty}"
    );
}

#[test]
fn if_let_prints_back_as_written_and_is_a_match_underneath() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("IF LET Some(top) = xs.max() {"), "{agent}");
    assert!(agent.contains("EL {"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"kind\": \"match\""), "{canonical}");
    assert!(canonical.contains("\"if_let\": true"), "{canonical}");
    // A `match` keeps the canonical form it always had.
    let plain = parse_human("fn f(x: Option[i64]) -> i64:\n    match x:\n        case Some(v):\n            return v\n        case None:\n            return 0\n").unwrap();
    assert!(!plain.to_canonical_json().contains("if_let"));
}

#[test]
fn if_let_is_checked_as_a_match() {
    // The pattern must fit the value, and its payload lives in the body only.
    assert_eq!(
        lines(
            "fn f(x: Option[i64]) -> i64:\n    if let Ok(v) = x:\n        return v\n    return 0\n"
        ),
        vec![
            "pattern_type_mismatch @function.f: a Option is matched by Some(x) and None, not 'Ok'",
            "unknown_symbol @function.f: unknown symbol 'v'",
        ]
    );
    assert_eq!(
        lines("fn f(x: Option[i64]) -> i64:\n    if let Some(v) = x:\n        return v\n    else:\n        return v\n"),
        vec!["unknown_symbol @function.f: unknown symbol 'v'"]
    );
    let missing = parse_human(
        "fn f(x: Option[i64]) -> i64:\n    if let Some(v) x:\n        return v\n    return 0\n",
    )
    .unwrap_err();
    assert!(
        missing.contains("`if let` takes a pattern and a value, `if let Some(x) = value:`"),
        "{missing}"
    );
}
