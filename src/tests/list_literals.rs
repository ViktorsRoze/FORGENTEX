// List literals: `[a, b, c]`.
//
// Before these, building a list meant `vec_new()` and one `push` per element,
// and the AST had no way to say "these values, in this order". A literal is
// typed by its context — `Vec[T]`, a fixed `[T; N]`, or a lent `&[T]` — and
// every problem with one is reported once, by whichever step can see it best.

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn total() -> i64 effects [alloc]:
    let values: Vec[i64] = [10, 20, 30]
    let sum: i64 = 0
    for i in 0 .. values.len:
        sum = sum + values[i]
    return sum


fn first_of_fixed() -> i32:
    let fixed: [i32; 3] = [7, 8, 9]
    return fixed[0]


fn nested() -> i64 effects [alloc]:
    let grid: Vec[Vec[i64]] = [[1, 2], [3, 4]]
    return grid[1][0]


fn empty_len() -> usize effects [alloc]:
    let none: Vec[str] = []
    return none.len
";

fn run(entry: &str) -> String {
    let program = parse_human(PROGRAM).expect("program should parse");
    run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report")
}

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn list_literals_evaluate_in_order_and_by_context() {
    assert!(crate::typecheck::check(&parse_human(PROGRAM).unwrap()).is_empty());
    for (entry, expected) in [
        ("total", "\"return\": 60"),
        // A fixed array, built in place: no allocation.
        ("first_of_fixed", "\"return\": 7"),
        ("nested", "\"return\": 3"),
        // An empty literal takes its element type from the binding.
        ("empty_len", "\"return\": 0"),
    ] {
        let report = run(entry);
        assert!(report.contains(expected), "{entry}: {report}");
    }
}

#[test]
fn a_list_literal_round_trips_through_both_syntaxes() {
    // A literal is part of the canonical AST, so both views must carry it and
    // a dropped element would change the canonical form.
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("[10, 20, 30]"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());

    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"kind\": \"array\""), "{canonical}");
    assert!(canonical.contains("\"items\""), "{canonical}");
}

#[test]
fn a_trailing_comma_is_accepted_and_formatted_away() {
    let program = parse_human(
        "fn f() -> usize effects [alloc]:\n    let xs: Vec[i32] = [1, 2,]\n    return xs.len\n",
    )
    .unwrap();
    assert!(crate::format::format_human(&program).contains("[1, 2]"));
}

#[test]
fn each_mistake_in_a_list_is_reported_once() {
    // One diagnostic per problem: inference reports disagreeing elements, the
    // context check reports the rest, and neither repeats the other.
    let cases = [
        (
            "let bytes: Vec[u8] = [1, 300]\n    return bytes.len",
            "integer_literal_out_of_range",
        ),
        (
            "let mixed: Vec[i64] = [1, true]\n    return mixed.len",
            "array_element_type_mismatch",
        ),
        (
            "let names: Vec[str] = [1, 2]\n    return names.len",
            "type_mismatch",
        ),
    ];
    for (body, expected) in cases {
        let source = format!("fn f() -> usize effects [alloc]:\n    {body}\n");
        let found = codes(&source);
        assert_eq!(found, vec![expected.to_string()], "{body}");
    }

    let wrong_length =
        codes("fn f() -> i32:\n    let fixed: [i32; 3] = [1, 2]\n    return fixed[0]\n");
    assert_eq!(
        wrong_length,
        vec!["array_literal_length_mismatch".to_string()]
    );
}

#[test]
fn an_element_is_moved_into_its_list() {
    // A non-copy value cannot be used again once it is listed, as with a call
    // argument moved into its callee.
    let found = codes(
        "fn f() -> usize effects [alloc]:\n    let inner: Vec[i64] = [1, 2]\n    let outer: Vec[Vec[i64]] = [inner]\n    return inner.len\n",
    );
    assert_eq!(found, vec!["use_after_move".to_string()]);

    // A copy element is read, not moved.
    let fine = codes(
        "fn f() -> i64 effects [alloc]:\n    let x: i64 = 4\n    let xs: Vec[i64] = [x, x]\n    return x\n",
    );
    assert!(fine.is_empty(), "{fine:?}");
}

#[test]
fn a_growable_list_allocates_and_a_fixed_one_does_not() {
    let growable = codes("fn f() -> usize:\n    let xs: Vec[i64] = [1, 2]\n    return xs.len\n");
    assert_eq!(growable, vec!["undeclared_effect".to_string()]);

    let fixed = codes("fn f() -> i64:\n    let xs: [i64; 2] = [1, 2]\n    return xs[0]\n");
    assert!(fixed.is_empty(), "{fixed:?}");
}

#[test]
fn native_backends_refuse_a_list_literal_rather_than_lower_it_weakly() {
    let dir = std::env::temp_dir().join(format!("forgentex_{}_list_literal_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"lists\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/main.fgx"), PROGRAM).unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("op:array_literal"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}
