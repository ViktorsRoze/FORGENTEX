// `to_json(value)`: any value a program holds, as compact JSON.
//
// A program that reported structured results to a tool or another agent had
// to build the JSON text by hand, escapes included.

use crate::interp::run_entry_json;
use crate::parser::parse_human;

const PROGRAM: &str = "\
enum Shape:
    Circle(f64)
    Empty


struct User:
    name: str
    age: i64
    tags: Vec[str]
    nick: Option[str]
    shape: Shape


fn user() -> str effects [alloc]:
    let u: User = User(name: \"a \\\"q\\\"\\n\", age: 3, tags: [\"x\", \"y\"], nick: None, shape: Shape::Circle(1.5))
    let first: str = to_json(u)
    return first + \" \" + to_json(u.age)


fn others() -> str effects [alloc]:
    let scores: Map[str, i64] = {\"ada\": 36, \"bob\": 41}
    let bad: Result[i64, str] = Err(\"no\")
    let good: Result[i64, str] = Ok(1)
    return to_json(scores) + to_json(bad) + to_json(good) + to_json([Shape::Empty]) + to_json(Some(2.0)) + to_json(true)
";

fn returned(entry: &str) -> String {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
    report
        .split("\"return\": ")
        .nth(1)
        .and_then(|rest| rest.split(",\n").next())
        .expect("a return value")
        .to_string()
}

#[test]
fn a_struct_is_an_object_with_its_fields_in_declared_order() {
    // The report quotes the text, so its own quotes and backslashes are escaped
    // once more here.
    assert_eq!(
        returned("user"),
        r#""{\"name\":\"a \\\"q\\\"\\n\",\"age\":3,\"tags\":[\"x\",\"y\"],\"nick\":null,\"shape\":{\"Circle\":1.5}} 3""#
    );
}

#[test]
fn maps_results_enums_and_options_have_one_form_each() {
    assert_eq!(
        returned("others"),
        r#""{\"ada\":36,\"bob\":41}{\"err\":\"no\"}{\"ok\":1}[\"Empty\"]2.0true""#
    );
}

#[test]
fn to_json_reads_its_value_rather_than_moving_it() {
    // Serializing a struct leaves it usable, in both of the checker's passes.
    let program = parse_human("struct U:\n    n: i64\n\n\nfn f() -> str:\n    let u: U = U(n: 1)\n    let a: str = to_json(u)\n    return a + to_json(u)\n").unwrap();
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn what_json_cannot_hold_is_refused_with_the_reason() {
    let program = parse_human("fn keys() -> str effects [alloc]:\n    let m: Map[i64, str] = {1: \"a\"}\n    return to_json(m)\n\n\nfn big() -> str:\n    return to_json(pow(10.0, 400.0))\n").unwrap();
    let error = run_entry_json(&program, "keys", "{\"args\": {}}").unwrap_err();
    assert!(error.contains("json_unwritable"), "{error}");
    assert!(
        error.contains("a map whose keys are not text as an object; JSON's keys are strings"),
        "{error}"
    );
    // A float overflowed to infinity has no JSON number.
    let error = run_entry_json(&program, "big", "{\"args\": {}}").unwrap_err();
    assert!(
        error.contains("to_json cannot write inf, which JSON has no number for"),
        "{error}"
    );
}
