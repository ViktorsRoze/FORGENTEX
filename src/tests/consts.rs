// Top-level consts: `const LIMIT: i64 = 10`.
//
// Before these, a named value was a function returning a literal, called at
// every use, or the literal repeated. A const has a written type, a value
// known before the program runs, and a name that means one thing everywhere.

use std::fs;

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
const LIMIT: i64 = 10
const TWICE: i64 = LIMIT * 2
const GREETING: str = \"hello\"
const RATE: f64 = 0.25
const SMALL: u8 = 200
const LOUD: bool = TWICE > 15


fn scaled(n: i64) -> f64:
    return f64(n) * RATE


fn summary() -> str effects [alloc]:
    let total: i64 = 0
    for i: i64 in 0 .. LIMIT:
        total += i
    return f\"{GREETING} {TWICE} {scaled(TWICE):.1} {SMALL} {LOUD} {total} {GREETING.to_upper()} {GREETING.chars().len}\"
";

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn a_const_is_read_by_name_in_any_function() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let report = run_entry_json(&program, "summary", "{\"args\": {}}").unwrap();
    assert!(
        report.contains("\"return\": \"hello 20 5.0 200 true 45 HELLO 5\""),
        "{report}"
    );
}

#[test]
fn consts_round_trip_as_one_block() {
    let program = parse_human(PROGRAM).unwrap();
    // Consts in a row are one block, without blank lines between them.
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let agent = crate::format::format_agent(&program);
    assert!(
        agent.starts_with("CONST LIMIT i64 = 10\nCONST TWICE i64 = LIMIT * 2\n"),
        "{agent}"
    );
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"kind\": \"const\""), "{canonical}");
    assert!(
        canonical.contains("\"id\": \"@const.LIMIT\""),
        "{canonical}"
    );
}

#[test]
fn a_const_is_known_before_the_program_runs() {
    assert_eq!(
        lines("const A: i64 = B + 1\nconst B: i64 = A\nconst C: i64 = f()\nconst D: Vec[i64] = 1\nconst E: i8 = 300\nconst F: str = 5\n\n\nfn f() -> i64:\n    return 1\n"),
        vec![
            "const_cycle @const.A: const 'A' is defined by itself: A -> B -> A",
            "const_cycle @const.B: const 'B' is defined by itself: B -> A -> B",
            "const_not_constant @const.C: a const's value is known before the program runs, made of literals, other consts, and operators; `f()` is not",
            "const_type @const.D: a const is an integer, a float, a bool, or str, not Vec[i64]",
            "integer_literal_out_of_range @const.E: integer literal 300 is outside the range -128..127 for i8 (found $int)",
            "const_type_mismatch @const.F: const 'F' has incompatible type (expected str, found $int)",
        ]
    );
}

#[test]
fn a_const_name_means_one_thing() {
    assert_eq!(
        lines("const C: i64 = 1\nconst C: i64 = 2\nconst f: i64 = 3\n\n\nfn f() -> i64:\n    return 1\n\n\nfn g(C: i64) -> i64:\n    let f: i64 = 1\n    for C in 0 .. 3:\n        return 1\n    return f\n"),
        vec![
            "const_name_taken @const.C: const 'C' is declared twice",
            "const_name_taken @const.f: const 'f' has the name of a function",
            "const_shadowed @function.g: 'C' is a const; a local or parameter takes another name",
            "const_shadowed @function.g: 'f' is a const; a local or parameter takes another name",
            "const_shadowed @function.g: 'C' is a const; a local or parameter takes another name",
        ]
    );
    assert_eq!(
        lines("const LIMIT: i64 = 3\n\n\nfn f() -> i64:\n    LIMIT += 1\n    return LIMIT\n"),
        vec!["const_assigned @function.f: 'LIMIT' is a const, which keeps its value; a `let` makes a local that can change"]
    );
}

#[test]
fn a_const_is_written_with_its_type_and_value() {
    let refused = |line: &str| parse_human(&format!("{line}\n")).unwrap_err();
    assert!(refused("const X: i64").contains("a const has a value: `const NAME: TYPE = VALUE`"));
    assert!(refused("const X = 1").contains("a const names its type: `const NAME: TYPE = VALUE`"));
    assert!(refused("const 1X: i64 = 1").contains("a const's name is a name, not `1X`"));
    assert!(parse_agent("CONST X = 1\n")
        .unwrap_err()
        .contains("a const names its type: `CONST NAME TYPE = VALUE`"));
}

#[test]
fn a_method_on_a_const_carries_its_effects() {
    assert_eq!(
        lines("const GREETING: str = \"hello\"\n\n\nfn letters() -> Vec[str]:\n    return GREETING.chars()\n"),
        vec!["undeclared_effect @function.letters: effect 'alloc' is inferred but not declared"]
    );
}

#[test]
fn native_code_reads_a_const_as_its_value() {
    let root = std::env::temp_dir().join(format!("forgentex_{}_consts_native", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Forgentex.toml"),
        "[package]\nname = \"consts-native\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/limits.fgx"),
        "module consts.native\nconst LIMIT: i64 = 10\nconst TWICE: i64 = LIMIT * 2\n\n\nexport fn total() -> i64:\n    let t: i64 = 0\n    for i: i64 in 0 .. TWICE:\n        t = t + i\n    return t + LIMIT\n",
    )
    .unwrap();
    let (_header, c) = crate::c_backend::generate_c_for_project(&root).unwrap();
    assert!(!c.contains("LIMIT") && !c.contains("TWICE"), "{c}");
    assert!(c.contains("fgx_checked_i64_add(t, ((int64_t)(10)))"), "{c}");
    let zig = crate::zig_backend::generate_zig_for_project(&root).unwrap();
    assert!(!zig.contains("LIMIT") && !zig.contains("TWICE"), "{zig}");
    let _ = fs::remove_dir_all(root);
}
