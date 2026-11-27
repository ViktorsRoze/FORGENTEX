// The `?` operator: `digit(text)?`.
//
// Before it, every fallible step meant a `match` and an explicit early return.
// `x?` is the payload of a `Some` or an `Ok`; on a `None` or an `Err` the
// enclosing function returns that value as it is, so the function must return
// the same kind, and a `Result` the same error type.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn digit(text: str) -> Result[i64, str]:
    if text == \"7\":
        return Ok(7)
    return Err(f\"not a digit: {text}\")


fn sum_two(a: str, b: str) -> Result[i64, str]:
    let x: i64 = digit(a)?
    let y: i64 = digit(b)?
    return Ok(x + y)


fn good() -> Result[i64, str]:
    return sum_two(\"7\", \"7\")


fn bad() -> Result[i64, str]:
    return sum_two(\"x\", \"7\")


fn all_digits() -> Result[i64, str] effects [alloc]:
    let total: i64 = 0
    for text in [\"7\", \"x\", \"y\"]:
        total = total + digit(text)?
    return Ok(total)


fn recovered() -> i64:
    let failed: Result[i64, str] = sum_two(\"7\", \"x\")
    return 5


fn last_doubled() -> Option[i64] effects [alloc]:
    let xs: Vec[i64] = []
    let last: i64 = pop(xs)?
    return Some(last * 2)
";

const EXPECTED: [(&str, &str); 5] = [
    ("good", r#""return": {"Ok": 14}"#),
    ("bad", r#""return": {"Err": "not a digit: x"}"#),
    // Inside a loop body, the first Err ends the function, not just the pass.
    ("all_digits", r#""return": {"Err": "not a digit: x"}"#),
    // The callee returned early; the caller carries on with the result.
    ("recovered", r#""return": 5"#),
    ("last_doubled", r#""return": {"None": null}"#),
];

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_none_or_an_err_returns_from_the_function_that_met_it() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry} from IR: {report}");
    }
}

#[test]
fn try_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("digit(a)?"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    assert!(program.to_canonical_json().contains("\"kind\": \"try\""));

    // A postfix binds tighter than a prefix operator, in both directions.
    for source in [
        "fn f(x: i64) -> i64:\n    return (-x)?\n",
        "fn f(x: i64) -> i64:\n    return -x?\n",
    ] {
        let program = parse_human(source).unwrap();
        assert_eq!(crate::format::format_human(&program), source);
    }
}

#[test]
fn the_function_must_return_what_try_returns() {
    let base = "fn digit(text: str) -> Result[i64, str]:\n    return Ok(7)\n\n\n";
    for (function, code, ending) in [
        ("fn f(n: i64) -> Option[i64]:\n    let x: i64 = n?\n    return Some(x)\n", "try_operand_type", "not i64"),
        (
            "fn f(a: str) -> i64:\n    let x: i64 = digit(a)?\n    return x\n",
            "try_return_mismatch",
            "must return a Result with error type str, not i64",
        ),
        (
            "fn f(a: str) -> Result[i64, i64]:\n    let x: i64 = digit(a)?\n    return Ok(x)\n",
            "try_return_mismatch",
            "error type must be str, not i64",
        ),
        (
            "fn f(xs: Vec[i64]) -> Result[i64, str] effects [alloc]:\n    let x: i64 = pop(xs)?\n    return Ok(x)\n",
            "try_return_mismatch",
            "must return an Option, not Result[i64, str]",
        ),
        (
            "fn f(a: str) -> Result[i64, str]:\n    let g: Fn[str, i64] = |t: str| digit(t)?\n    return Ok(g(a))\n",
            "try_in_closure",
            "cannot appear in a closure",
        ),
    ] {
        let found = diagnostics(&format!("{base}{function}"));
        assert_eq!(found.len(), 1, "{function}: {found:?}");
        assert_eq!(found[0].0, code, "{function}");
        assert!(found[0].1.ends_with(ending), "{function}: {found:?}");
    }
}

#[test]
fn taking_an_owned_payload_moves_the_operand() {
    let packets = "struct Packet:\n    value: u8\n\n\n";
    let once = format!("{packets}fn f(maybe: Option[Packet]) -> Option[u8]:\n    let p: Packet = maybe?\n    return Some(p.value)\n");
    assert!(diagnostics(&once).is_empty(), "{:?}", diagnostics(&once));
    let twice = format!("{packets}fn f(maybe: Option[Packet]) -> Option[u8]:\n    let p: Packet = maybe?\n    let q: Packet = maybe?\n    return Some(p.value + q.value)\n");
    let found = diagnostics(&twice);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "use_after_move");
}

#[test]
fn native_backends_refuse_try_rather_than_lower_it_weakly() {
    let dir = std::env::temp_dir().join(format!("forgentex_{}_try_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"tries\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "fn half(n: Option[i64]) -> Option[i64]:\n    let value: i64 = n?\n    return Some(value / 2)\n",
    )
    .unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("op:try"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unchecked_try_in_a_closure_traps_instead_of_returning_from_the_caller() {
    // The checker rejects this; the interpreter must not rely on that.
    let source = "fn digit(text: str) -> Result[i64, str]:\n    return Err(text)\n\n\nfn f() -> Result[i64, str]:\n    let g: Fn[str, i64] = |t: str| digit(t)?\n    return Ok(g(\"x\"))\n";
    let program = parse_human(source).unwrap();
    let outcome = run_entry_json(&program, "f", "{\"args\": {}}");
    let text = match outcome {
        Ok(report) => report,
        Err(error) => error,
    };
    assert!(text.contains("try_in_closure"), "{text}");
    assert!(!text.contains("\"Err\""), "{text}");
}
