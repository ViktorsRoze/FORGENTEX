// Diagnostics as lines: what `fgx check` prints, and what every refusal to run
// or build a program reports.
//
// A line is `code node: message`, then the expected and found types where
// they say something the message does not, so a reader can act on it without
// asking for the JSON.

use crate::diag::{diagnostic_line, diagnostics_to_lines, Diagnostic};
use crate::parser::parse_human;
use crate::typecheck::check;

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    check(&program).iter().map(diagnostic_line).collect()
}

#[test]
fn a_line_carries_the_types_its_message_does_not_name() {
    assert_eq!(
        lines("fn label(flag: str, n: i64) -> str:\n    if flag:\n        return \"x\"\n    return n\n"),
        vec![
            // `bool` is in the message; what was found is not.
            "if_not_bool @function.label: if condition must be bool (found str)",
            "return_type_mismatch @function.label: return expression does not match function return type (expected str, found i64)",
        ]
    );
}

#[test]
fn an_unknown_type_or_one_the_message_names_is_not_repeated() {
    assert_eq!(
        lines("fn count() -> i64:\n    let n = 0\n    return n\n\nfn grow(items: Vec[i64]) -> i64:\n    push(items, 1)\n    return 0\n"),
        vec![
            // The expected type is unknown; what the literal is, is the hint.
            "local_type_required @function.count: let binding 'n' requires an explicit type: an untyped literal or an empty list does not say which (found $int)",
            // The message names the effect, and nothing was found but a missing declaration.
            "undeclared_effect @function.grow: effect 'alloc' is inferred but not declared",
        ]
    );
}

#[test]
fn a_type_is_matched_as_a_whole_word() {
    let mut diagnostic = Diagnostic::new(
        "unknown_field",
        "@function.f",
        "struct 'Report' has no field 'x'",
    );
    diagnostic.found = Some("str".to_string());
    assert_eq!(
        diagnostic_line(&diagnostic),
        "unknown_field @function.f: struct 'Report' has no field 'x' (found str)"
    );
    diagnostic.message = "a str is not a number".to_string();
    assert_eq!(
        diagnostic_line(&diagnostic),
        "unknown_field @function.f: a str is not a number"
    );
}

#[test]
fn diagnostics_are_one_line_each_in_order() {
    let first = Diagnostic::new("unknown_function", "@function.a", "first");
    let second = Diagnostic::new("call_arity", "@function.b", "second");
    assert_eq!(
        diagnostics_to_lines(&[first, second]),
        "unknown_function @function.a: first\ncall_arity @function.b: second"
    );
    assert_eq!(diagnostics_to_lines(&[]), "");
}
