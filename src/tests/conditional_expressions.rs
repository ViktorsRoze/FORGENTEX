// Conditional expressions: `-1 if n < 0 else 1`.
//
// Before these, choosing a value meant a `let` and an `if` statement assigning
// it on each branch. A conditional is the loosest-binding expression, nests to
// the right on its else side, evaluates only the chosen branch, and lowers to
// C's `?:`, which has the same meaning.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn sign(n: i64) -> i64:
    return -1 if n < 0 else 1 if n > 0 else 0


fn clamp_byte(n: i64) -> u8:
    let small: u8 = 0 if n < 0 else 255 if n > 255 else u8(n)
    return small


fn label(n: i64) -> str:
    return f\"{n} is {\"even\" if n % 2 == 0 else \"odd\"}\"


fn safe_ratio(d: i64) -> i64:
    return 0 if d == 0 else 100 / d
";

const CASES: [(&str, i64, &str); 11] = [
    ("sign", -7, "-1"),
    ("sign", 0, "0"),
    ("sign", 9, "1"),
    ("clamp_byte", 300, "255"),
    ("clamp_byte", -3, "0"),
    ("clamp_byte", 77, "77"),
    ("label", 4, "\"4 is even\""),
    ("label", 7, "\"7 is odd\""),
    // Only the chosen branch runs: `100 / 0` would trap.
    ("safe_ratio", 0, "0"),
    ("safe_ratio", 4, "25"),
    ("safe_ratio", -50, "-2"),
];

fn input(n: i64) -> String {
    format!("{{\"args\": {{\"n\": {n}, \"d\": {n}}}}}")
}

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_conditional_yields_the_chosen_branch_and_runs_only_that() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, n, expected) in CASES {
        let expected = format!("\"return\": {expected}");
        let report = run_entry_json(&program, entry, &input(n)).expect("run should report");
        assert!(report.contains(&expected), "{entry}({n}): {report}");
        let report =
            run_entry_json_with_ir(&program, &ir, entry, &input(n)).expect("run should report");
        assert!(report.contains(&expected), "{entry}({n}) from IR: {report}");
    }
}

#[test]
fn a_conditional_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let agent = crate::format::format_agent(&program);
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(
        canonical.contains("\"kind\": \"conditional\""),
        "{canonical}"
    );
    assert!(
        canonical.contains(".then\"") && canonical.contains(".else\""),
        "{canonical}"
    );
}

#[test]
fn a_conditional_operand_keeps_the_parentheses_it_needs() {
    for body in [
        // As an operand of anything, it is parenthesized.
        "(1 if c else 2) + 1",
        "-(1 if c else 2)",
        "(1 if c else 2).g()",
        // As a value or a condition it is too; as the else side it nests bare.
        "(1 if c else 2) if c else 3",
        "1 if (c if c else c) else 2",
        "1 if c else 2 if c else 3",
        // A closure's body runs to the end, so as a value it is parenthesized.
        "(|x: i64| x) if c else f",
    ] {
        let source = format!("fn f(c: bool) -> i64:\n    return {body}\n");
        let program = parse_human(&source).unwrap();
        let printed = crate::format::format_human(&program);
        assert_eq!(printed, source, "{body}");
        assert!(
            program.canonical_eq(&parse_human(&printed).unwrap()),
            "{body}"
        );
    }
}

#[test]
fn the_branches_must_agree_and_the_condition_must_be_bool() {
    for (body, code, ending) in [
        (
            "    let x: u8 = 300 if c else 1\n    return 0\n",
            "integer_literal_out_of_range",
            "for u8",
        ),
        (
            "    return 1 if c else \"one\"\n",
            "conditional_branch_mismatch",
            "an integer literal and str",
        ),
        ("    return 1 if n else 2\n", "if_not_bool", "must be bool"),
        (
            "    let chosen: &[i64] = a if c else b\n    return chosen[0]\n",
            "conditional_borrow",
            "in each branch of an `if` statement",
        ),
    ] {
        let source = format!("fn f(c: bool, n: i64, a: &[i64], b: &[i64]) -> i64:\n{body}");
        let found = diagnostics(&source);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert_eq!(found[0].0, code, "{body}");
        assert!(found[0].1.ends_with(ending), "{body}: {found:?}");
    }
    let error = parse_human("fn f(c: bool) -> i64:\n    return 1 if c\n").unwrap_err();
    assert!(error.contains("needs an `else`"), "{error}");
}

#[test]
fn a_value_moved_in_either_branch_is_moved_afterwards() {
    let packets = "struct Packet:\n    value: u8\n\n\nfn take(packet: Packet) -> u8:\n    return packet.value\n\n\n";
    // Each branch starts from the same state, so using one value in both is fine.
    let both =
        format!("{packets}fn f(c: bool, p: Packet) -> u8:\n    return take(p) if c else take(p)\n");
    assert!(diagnostics(&both).is_empty(), "{:?}", diagnostics(&both));
    let after = format!("{packets}fn f(c: bool, p: Packet) -> u8:\n    let n: u8 = take(p) if c else 0\n    return take(p)\n");
    let found = diagnostics(&after);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "use_after_move");
}

#[test]
fn a_conditional_lowers_to_c_with_the_same_results() {
    if crate::native_build::detect_toolchain().is_none() {
        eprintln!("skipping: no host C toolchain");
        return;
    }
    let dir = std::env::temp_dir().join(format!("forgentex_{}_conditional_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"choices\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    let source = "export fn sign(n: i64) -> i64:\n    return -1 if n < 0 else 1 if n > 0 else 0\n\n\nexport fn safe_ratio(d: i64) -> i64:\n    return 0 if d == 0 else 100 / d\n";
    std::fs::write(dir.join("src/main.fgx"), source).unwrap();
    let (header, generated) = crate::c_backend::generate_c_for_project(&dir).unwrap();
    let program = parse_human(source).unwrap();
    for (entry, n) in [
        ("sign", -7),
        ("sign", 0),
        ("sign", 9),
        ("safe_ratio", 0),
        ("safe_ratio", 4),
    ] {
        let (args, return_value, bindings) =
            crate::interp::run_entry_values(&program, entry, &input(n)).unwrap();
        let function = program.find_function(entry).unwrap();
        let outcome = crate::backend_diff::compare_generated_c(
            function,
            &header,
            &generated,
            &args,
            &return_value,
            &bindings,
        );
        assert_eq!(
            outcome.status(),
            "matched",
            "{entry}({n}): {}",
            outcome.note()
        );
    }
    // Zig has no toolchain here to check a lowering against, so it refuses.
    let error = crate::zig_backend::generate_zig_for_project(&dir).unwrap_err();
    assert!(error.contains("op:conditional"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}
