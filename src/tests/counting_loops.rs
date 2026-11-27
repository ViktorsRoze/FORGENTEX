// Range loops that name their counter's type: `for i: i64 in 1 .. n:`.
//
// A range loop counts in `usize`, which is right for indexing and wrong for
// arithmetic on `i64`: `for i in 1 .. 16: fizz(i)` with `fizz(n: i64)` did not
// check, and the fix was a cast at every use. Naming the counter's type keeps
// the loop explicit, and the bounds take that type.

use std::fs;

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn label(n: i64) -> str effects [alloc]:
    if n % 15 == 0:
        return \"FizzBuzz\"
    if n % 3 == 0:
        return \"Fizz\"
    if n % 5 == 0:
        return \"Buzz\"
    return n.to_str()


fn fizzbuzz(last: i64) -> str effects [alloc]:
    let out: str = \"\"
    for i: i64 in 1 .. last + 1:
        out = out + label(i) + \" \"
    return out


fn signed_sum() -> i64:
    let total: i64 = 0
    for k: i64 in -3 .. 5:
        total += k
    return total


fn narrow() -> i32:
    let total: i32 = 0
    for j: i32 in 0 .. 5:
        total += j
    return total


fn shifted(a: usize, n: usize) -> usize:
    let total: usize = 0
    for i in a + 1 .. n:
        total += i
    return total
";

const EXPECTED: &[(&str, &str, &str)] = &[
    (
        "fizzbuzz",
        "{\"args\": {\"last\": 15}}",
        "\"return\": \"1 2 Fizz 4 Buzz Fizz 7 8 Fizz Buzz 11 Fizz 13 14 FizzBuzz \"",
    ),
    ("signed_sum", "{\"args\": {}}", "\"return\": 4"),
    ("narrow", "{\"args\": {}}", "\"return\": 10"),
    (
        "shifted",
        "{\"args\": {\"a\": 1, \"n\": 5}}",
        "\"return\": 9",
    ),
];

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn a_counter_counts_in_the_type_it_names() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, args, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, args).expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
        let lowered =
            run_entry_json_with_ir(&program, &ir, entry, args).expect("run should report");
        assert!(lowered.contains(expected), "{entry} from the IR: {lowered}");
    }
}

#[test]
fn a_typed_counter_round_trips_and_is_canonical() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("FOR i:i64 1 last + 1 {"), "{agent}");
    // A start with a space in it is one parenthesized word.
    assert!(agent.contains("FOR i (a + 1) n {"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"var_type\": \"i64\""), "{canonical}");
    let plain = parse_human(
        "fn f(n: usize) -> usize:\n    for i in 0 .. n:\n        return i\n    return 0\n",
    )
    .unwrap();
    assert!(!plain.to_canonical_json().contains("var_type"));
}

#[test]
fn the_bounds_have_the_counter_type_and_a_mismatch_names_the_fix() {
    assert_eq!(
        lines("fn f(n: i64) -> i64:\n    let t: i64 = 0\n    for i in 0 .. n:\n        t += i64(i)\n    return t\n"),
        vec!["for_end_type @function.f: for end must be usize; count in i64 with `for i: i64 in 0 .. n:`, or convert with `usize(n)`"]
    );
    assert_eq!(
        lines("fn f(xs: &[i64]) -> i64:\n    let t: i64 = 0\n    for i: i64 in 0 .. xs.len:\n        t += i\n    return t\n"),
        vec!["for_end_type @function.f: for end must be i64; convert with `i64(xs.len)` (found usize)"]
    );
    // Any two integer widths: the fix is a checked conversion, written out.
    assert_eq!(
        lines("fn g(n: i64) -> i64:\n    return n\n\nfn f(xs: &[i64]) -> i64:\n    let n: usize = xs.len\n    let m: i32 = 0\n    let k: i64 = m\n    return g(n)\n"),
        vec![
            "type_mismatch @function.f: let binding 'k' has incompatible type; convert with `i64(m)` (found i32)",
            "argument_type_mismatch @function.f: argument 'n' has wrong type; convert with `i64(n)` (found usize)",
        ]
    );
}

#[test]
fn only_a_range_loop_names_an_integer_counter() {
    let refused = |header: &str| {
        parse_human(&format!(
            "fn f(xs: &[i64]) -> i64:\n    {header}\n        return 0\n    return 1\n"
        ))
        .unwrap_err()
    };
    assert!(
        refused("for x: f64 in 0 .. 3:").contains("a range loop counts in an integer type"),
        "{}",
        refused("for x: f64 in 0 .. 3:")
    );
    assert!(
        refused("for x: i64 in xs:")
            .contains("a for-each takes its element's type from what it walks: `for x in xs:`"),
        "{}",
        refused("for x: i64 in xs:")
    );
}

#[test]
fn a_foreign_loop_helper_names_the_loop_that_does_it() {
    assert_eq!(
        lines("fn f(xs: Vec[i64], m: Map[str, i64]) -> i64:\n    let a: i64 = xs.enumerate()\n    let b: i64 = m.items()\n    return 0\n"),
        vec![
            "unknown_function @function.f: unknown function 'enumerate', called as a method; did you mean `for i, x in list:`, which binds the position?",
            "unknown_function @function.f: unknown function 'items', called as a method; did you mean `for key, value in map:`, which walks the map itself?",
        ]
    );
}

#[test]
fn native_code_counts_in_the_named_type() {
    let root = std::env::temp_dir().join(format!("forgentex_{}_typed_counter", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Forgentex.toml"),
        "[package]\nname = \"typed-counter\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/count.fgx"),
        "module typed.counter\nexport fn total(n: i64) -> i64:\n    let t: i64 = 0\n    for i: i64 in -2 .. n:\n        t = t + i\n    return t\n",
    )
    .unwrap();
    let (_header, c) = crate::c_backend::generate_c_for_project(&root).unwrap();
    assert!(
        c.contains("for (int64_t i = (int64_t)((-2)); i < (int64_t)(n); ++i)"),
        "{c}"
    );
    let zig = crate::zig_backend::generate_zig_for_project(&root).unwrap();
    assert!(zig.contains("var i: i64 = (-2);"), "{zig}");
    let _ = fs::remove_dir_all(root);
}
