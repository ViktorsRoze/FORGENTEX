// `match` on everything a program branches on: a program's enums, `Option`
// and `Result` (`Some(x)`, `None`, `Ok(v)`, `Err(e)`), bools, integers, and
// strings, each with the rule for when every case is covered.

use crate::format::{format_agent, format_human};
use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

fn call(source: &str, entry: &str, args: &str) -> String {
    let program = parse_human(source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    run_entry_json(&program, entry, args).expect("entry should run")
}

const PROGRAM: &str = "\
fn describe(n: i64) -> str:
    match n:
        case 0:
            return \"zero\"
        case -1:
            return \"minus one\"
        case _:
            return \"many\"

fn verb(word: str) -> i64:
    match word:
        case \"add\":
            return 1
        case \"say \\\"hi\\\"\":
            return 2
        case _:
            return 0

fn flag(b: bool) -> str:
    match b:
        case true:
            return \"yes\"
        case false:
            return \"no\"

fn find(xs: &[i64], want: i64) -> Option[usize]:
    for i in 0 .. xs.len:
        if xs[i] == want:
            return Some(i)
    return None

fn position(want: i64) -> str effects [alloc]:
    let xs: Vec[i64] = [4, 5, 6]
    match find(xs, want):
        case Some(i):
            return f\"at {i}\"
        case None:
            return \"missing\"

fn doubled(text: str) -> str:
    match text.to_int().ok_or(f\"not a number: {text}\"):
        case Ok(value):
            return f\"{value * 2}\"
        case Err(message):
            return message

fn ignored(o: Option[i64]) -> bool:
    match o:
        case Some(_):
            return true
        case None:
            return false
";

#[test]
fn literals_choose_an_arm_by_value() {
    for (entry, args, want) in [
        ("describe", "{\"args\": {\"n\": 0}}", "\"zero\""),
        ("describe", "{\"args\": {\"n\": -1}}", "\"minus one\""),
        ("describe", "{\"args\": {\"n\": 7}}", "\"many\""),
        ("verb", "{\"args\": {\"word\": \"add\"}}", "1"),
        ("verb", "{\"args\": {\"word\": \"say \\\"hi\\\"\"}}", "2"),
        ("verb", "{\"args\": {\"word\": \"other\"}}", "0"),
        ("flag", "{\"args\": {\"b\": true}}", "\"yes\""),
        ("flag", "{\"args\": {\"b\": false}}", "\"no\""),
    ] {
        let json = call(PROGRAM, entry, args);
        assert!(
            json.contains(&format!("\"return\": {want}")),
            "{entry} {args}: {json}"
        );
    }
}

#[test]
fn an_option_or_a_result_is_taken_apart_by_its_variants() {
    for (entry, args, want) in [
        ("position", "{\"args\": {\"want\": 5}}", "\"at 1\""),
        ("position", "{\"args\": {\"want\": 9}}", "\"missing\""),
        ("doubled", "{\"args\": {\"text\": \"12\"}}", "\"24\""),
        (
            "doubled",
            "{\"args\": {\"text\": \"x\"}}",
            "\"not a number: x\"",
        ),
        ("ignored", "{\"args\": {\"o\": {\"Some\": 3}}}", "true"),
    ] {
        let json = call(PROGRAM, entry, args);
        assert!(
            json.contains(&format!("\"return\": {want}")),
            "{entry} {args}: {json}"
        );
    }
}

#[test]
fn patterns_are_written_back_as_they_were_written_in_both_views() {
    let program = parse_human(PROGRAM).unwrap();
    let human = format_human(&program);
    for arm in [
        "        case -1:\n",
        "        case \"say \\\"hi\\\"\":\n",
        "        case true:\n",
        "        case Some(i):\n",
        "        case None:\n",
        "        case Err(message):\n",
        "        case Some(_):\n",
    ] {
        // `Some(_)` binds nothing, and is written as `Some`.
        let arm = arm.replace("Some(_)", "Some");
        assert!(human.contains(&arm), "{arm:?} in\n{human}");
    }
    let agent = format_agent(&program);
    assert!(agent.contains("    -1 => {\n"), "{agent}");
    assert!(agent.contains("    Ok(value) => {\n"), "{agent}");
    assert!(parse_human(&human).unwrap().canonical_eq(&program));
    assert!(parse_agent(&agent).unwrap().canonical_eq(&program));
}

#[test]
fn every_case_must_be_covered() {
    assert_eq!(
        lines("enum Color:\n    Red\n    Blue\n\nfn a(o: Option[i64], r: Result[i64, str], t: bool, n: i64, s: str, c: Color) -> i64:\n    match o:\n        case Some(x):\n            return x\n    match r:\n        case Err(e):\n            return 0\n    match t:\n        case true:\n            return 1\n    match n:\n        case 2:\n            return 2\n    match s:\n        case \"a\":\n            return 1\n    match c:\n        case Color::Red:\n            return 1\n    return 0\n"),
        vec![
            "non_exhaustive_match @function.a: match does not cover: None",
            "non_exhaustive_match @function.a: match does not cover: Ok",
            "non_exhaustive_match @function.a: match does not cover: false",
            "non_exhaustive_match @function.a: a match on i64 covers every value only with `case _:`",
            "non_exhaustive_match @function.a: a match on str covers every value only with `case _:`",
            "non_exhaustive_match @function.a: match does not cover: Blue",
        ]
    );
}

#[test]
fn a_pattern_must_fit_what_it_matches() {
    assert_eq!(
        lines("enum Color:\n    Red\n    Blue\n\nfn b(r: Result[i64, str], c: Color, n: i64, o: Option[i64]) -> i64:\n    match r:\n        case Ok(v):\n            return v\n        case None:\n            return 0\n        case _:\n            return 0\n    match c:\n        case Some(x):\n            return 1\n        case 3:\n            return 2\n        case _:\n            return 3\n    match n:\n        case \"x\":\n            return 1\n        case Some(x):\n            return 1\n        case _:\n            return 2\n    match o:\n        case None(x):\n            return 1\n        case _:\n            return 0\n    match 1.5:\n        case _:\n            return 0\n"),
        vec![
            "pattern_type_mismatch @function.b: a Result is matched by Ok(x) and Err(x), not 'None'",
            "pattern_type_mismatch @function.b: pattern 'Some' is not a variant of enum 'Color'",
            "pattern_type_mismatch @function.b: the literal pattern `3` cannot match Color",
            "pattern_type_mismatch @function.b: the literal pattern `\"x\"` cannot match i64",
            "pattern_type_mismatch @function.b: pattern 'Some' is a variant, and this match takes a value apart by literals",
            "binding_on_data_less_variant @function.b: variant 'None' has no payload to bind",
            "match_not_enum @function.b: match takes an enum, an Option, a Result, an integer, a string, or a bool, not a float literal (found $float)",
        ]
    );
    // A float is never matched exactly.
    let float = parse_human("fn f(x: f64) -> i64:\n    match x:\n        case 1.5:\n            return 1\n        case _:\n            return 0\n").unwrap_err();
    assert!(float.contains("a float is not matched exactly"), "{float}");
    let shape = parse_human("fn f(x: i64) -> i64:\n    match x:\n        case x + 1:\n            return 1\n        case _:\n            return 0\n").unwrap_err();
    assert!(shape.contains("a pattern is `_`, a literal"), "{shape}");
}

#[test]
fn a_payload_bound_by_a_pattern_is_owned_by_its_arm() {
    // The bound list is the arm's own: using it after moving it is caught, as
    // it is for an enum's payload.
    assert_eq!(
        lines("fn take(xs: Vec[i64]) -> usize:\n    return xs.len\n\nfn twice(o: Option[Vec[i64]]) -> usize:\n    match o:\n        case Some(xs):\n            let first: usize = take(xs)\n            return first + take(xs)\n        case None:\n            return 0\n"),
        vec!["use_after_move @function.twice: value 'xs' is used after it was moved; to keep it, lend it to a `&[i64]` parameter, or pass a `.clone()` (expected Vec[i64], found moved_value)"]
    );
}

#[test]
fn native_code_refuses_a_match_it_does_not_lower() {
    let dir = std::env::temp_dir().join(format!("forgentex_{}_match_native", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"matches\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "export fn describe(n: i64) -> i64:\n    match n:\n        case 0:\n            return 10\n        case _:\n            return 20\n",
    )
    .unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("op:match_pattern"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}
