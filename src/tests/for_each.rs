// For-each loops: `for x in xs:`.
//
// Before these, walking a list meant `for i in 0 .. xs.len:` and `xs[i]` in the
// body. A for-each evaluates its collection once and binds each element the
// way indexing would, over a `Vec[T]`, a fixed `[T; N]`, or a lent `&[T]`.

use crate::ast::Stmt;
use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn sum_slice(values: &[i64]) -> i64:
    let sum: i64 = 0
    for value in values:
        sum = sum + value
    return sum


fn total() -> i64 effects [alloc]:
    let values: Vec[i64] = [10, 20, 30]
    let sum: i64 = 0
    for value in values:
        sum = sum + value
    return sum + sum_slice(values[1 .. 3])


fn last_digit() -> i32:
    let digits: [i32; 3] = [7, 8, 9]
    let last: i32 = 0
    for digit in digits:
        last = digit
    return last


fn in_order() -> i64 effects [alloc]:
    let grid: Vec[Vec[i64]] = [[1, 2], [3, 4]]
    let seen: i64 = 0
    for row in grid:
        for cell in row:
            seen = seen * 10 + cell
    require grid.len == 2
    return seen


fn first_even() -> i64 effects [alloc]:
    let found: i64 = 0
    for n in [3, 5, 8, 9, 10]:
        if n % 2 == 0:
            found = n
            break
    return found


fn odd_sum() -> i64 effects [alloc]:
    let sum: i64 = 0
    for n in [1, 2, 3, 4, 5]:
        if n % 2 == 0:
            continue
        sum = sum + n
    return sum


fn snapshot() -> usize effects [alloc]:
    let xs: Vec[i64] = [1, 2, 3]
    for x in xs:
        push(xs, x)
    return xs.len
";

const EXPECTED: [(&str, &str); 6] = [
    // 60 from the Vec, then 50 from the slice of its last two elements.
    ("total", "\"return\": 110"),
    ("last_digit", "\"return\": 9"),
    // Elements in order, row by row, and the grid is still there afterwards.
    ("in_order", "\"return\": 1234"),
    ("first_even", "\"return\": 8"),
    ("odd_sum", "\"return\": 9"),
    // The loop walks the three elements it started with, not the ones the
    // body appends, so it ends.
    ("snapshot", "\"return\": 6"),
];

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn a_for_each_visits_every_element_once_in_order() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
    }
}

#[test]
fn a_for_each_runs_the_same_from_the_lowered_ir() {
    // The interpreter can run a function from its backend IR, so the loop has
    // to survive lowering and reconstruction with its collection intact.
    let program = parse_human(PROGRAM).unwrap();
    let ir = lower_program_to_run_ir(&program);
    assert!(format!("{ir:?}").contains("op: \"foreach\""), "{ir:?}");
    for (entry, expected) in EXPECTED {
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
    }
}

#[test]
fn a_for_each_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("FE value values {"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());

    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"kind\": \"for_each\""), "{canonical}");
    assert!(canonical.contains("\"iterable\""), "{canonical}");
}

#[test]
fn only_a_top_level_range_makes_a_range_loop() {
    let loop_of = |header: &str| {
        let source =
            format!("fn f(xs: &[i64]) -> i64:\n    {header}\n        return 0\n    return 1\n");
        let program = parse_human(&source).expect("loop should parse");
        let first = program.functions().next().unwrap().body[0].clone();
        first
    };
    assert!(matches!(loop_of("for i in 0 .. 3:"), Stmt::For { .. }));
    // The `..` of a slice projection is inside brackets: this walks a slice.
    assert!(matches!(
        loop_of("for x in xs[1 .. 3]:"),
        Stmt::ForEach { .. }
    ));
    assert!(matches!(loop_of("for x in xs:"), Stmt::ForEach { .. }));
}

#[test]
fn only_lists_can_be_walked() {
    for iterable in ["5", "\"abc\"", "true"] {
        let source =
            format!("fn f() -> i64:\n    for x in {iterable}:\n        return 0\n    return 1\n");
        assert_eq!(
            codes(&source),
            vec!["for_each_not_iterable".to_string()],
            "{iterable}"
        );
    }
    // The message names what was found the way a person would say it, not by
    // the checker's internal name for an untyped literal.
    let program = parse_human(
        "fn f() -> i64:
    for x in 5:
        return 0
    return 1
",
    )
    .unwrap();
    let message = crate::typecheck::check(&program)[0].message.clone();
    assert!(message.ends_with("not an integer literal"), "{message}");
}

#[test]
fn the_loop_variable_has_the_element_type() {
    let narrowing = codes(
        "fn f(xs: &[i64]) -> i32:\n    for x in xs:\n        let y: i32 = x\n        return y\n    return 0\n",
    );
    assert_eq!(narrowing, vec!["type_mismatch".to_string()]);

    // Untyped literals with nothing to say otherwise are i64.
    let literal = codes(
        "fn f() -> i64 effects [alloc]:\n    for x in [1, 2]:\n        let y: i64 = x\n        return y\n    return 0\n",
    );
    assert!(literal.is_empty(), "{literal:?}");
}

#[test]
fn walking_a_list_reads_it_rather_than_moving_it() {
    // An owned element is bound the way `grid[i]` binds it, and the grid
    // itself is only read, so it is still usable after the loop.
    let source = "fn f() -> usize effects [alloc]:\n    let grid: Vec[Vec[i64]] = [[1], [2]]\n    let widest: usize = 0\n    for row in grid:\n        widest = row.len\n    return grid.len + widest\n";
    assert!(codes(source).is_empty(), "{:?}", codes(source));
}

#[test]
fn walking_a_literal_list_allocates_it() {
    // With no binding to make it a fixed array, a literal is a `Vec`.
    let undeclared =
        codes("fn f() -> i64:\n    for x in [1, 2]:\n        return x\n    return 0\n");
    assert_eq!(undeclared, vec!["undeclared_effect".to_string()]);
}

#[test]
fn native_backends_refuse_a_for_each_rather_than_lower_it_weakly() {
    let dir = std::env::temp_dir().join(format!("forgentex_{}_for_each_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"loops\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    let source = PROGRAM.split("\n\n\nfn total").next().unwrap();
    std::fs::write(dir.join("src/main.fgx"), format!("{source}\n")).unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("op:for_each"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

const PACKETS: &str = "\
struct Packet:
    value: u8

fn take(packet: Packet) -> u8:
    return packet.value
";

#[test]
fn each_element_can_be_consumed_but_an_outer_value_only_once() {
    // Every pass binds the next element, so consuming it is not a second move
    // of the value the previous pass consumed.
    let elements = format!(
        "{PACKETS}\nfn each(packets: &[Packet]) -> u8:\n    let last: u8 = 0\n    for packet in packets:\n        last = take(packet)\n    return last\n"
    );
    assert!(codes(&elements).is_empty(), "{:?}", codes(&elements));

    // A value from outside the loop is the same value on every pass.
    let outer = format!(
        "{PACKETS}\nfn again(packets: &[Packet], kept: Packet) -> u8:\n    let last: u8 = 0\n    for packet in packets:\n        last = take(kept)\n    return last\n"
    );
    assert_eq!(codes(&outer), vec!["use_after_move".to_string()]);
}
