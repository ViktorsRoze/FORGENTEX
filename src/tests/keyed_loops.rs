// Loops that name the position or the key: `for i, x in xs:` and
// `for name, age in ages:`.
//
// Before these, a loop that needed the position counted `for i in 0 .. xs.len:`
// and indexed, and a map was walked through `keys()` and `get_or` with a
// fallback that could never happen.

use crate::ast::Stmt;
use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
@copy
struct Packet:
    size: i64


fn take(packet: Packet) -> i64:
    return packet.size


fn positions() -> str effects [alloc]:
    let names: Vec[str] = [\"ada\", \"bob\", \"cy\"]
    let out: str = \"\"
    for i, name in names:
        out = out + f\"{i}={name} \"
    return out


fn first_set_order() -> str effects [alloc]:
    let ages: Map[str, i64] = map_new()
    ages.set(\"bob\", 41)
    ages.set(\"ada\", 36)
    ages.set(\"bob\", 42)
    let out: str = \"\"
    for name, age in ages:
        out = out + f\"{name}:{age} \"
    return out


fn stops_and_skips() -> usize effects [alloc]:
    let xs: Vec[i64] = [5, -1, 7, 0, 9]
    let last: usize = 0
    for i, x in xs:
        if x < 0:
            continue
        if x == 0:
            break
        last = i
    return last


fn sizes() -> i64 effects [alloc]:
    let packets: Map[str, Packet] = map_new()
    packets.set(\"a\", Packet(size: 3))
    packets.set(\"b\", Packet(size: 4))
    let total: i64 = 0
    for name, packet in packets:
        total += take(packet)
    return total


fn slice_positions() -> usize effects [alloc]:
    let xs: Vec[i64] = [1, 2, 3, 4]
    let sum: usize = 0
    for i, x in xs[2 .. xs.len]:
        sum += i
    return sum
";

const EXPECTED: &[(&str, &str)] = &[
    ("positions", "\"return\": \"0=ada 1=bob 2=cy \""),
    // A key set again keeps its place and takes the new value.
    ("first_set_order", "\"return\": \"bob:42 ada:36 \""),
    ("stops_and_skips", "\"return\": 2"),
    ("sizes", "\"return\": 7"),
    // A slice's positions count from its own start.
    ("slice_positions", "\"return\": 1"),
];

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn a_loop_binds_the_position_or_the_key_with_the_element() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
    }
}

#[test]
fn a_keyed_loop_runs_the_same_from_the_lowered_ir() {
    let program = parse_human(PROGRAM).unwrap();
    let ir = lower_program_to_run_ir(&program);
    assert!(format!("{ir:?}").contains("\"key=i\""), "{ir:?}");
    for (entry, expected) in EXPECTED {
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
    }
}

#[test]
fn a_keyed_loop_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("FE i,name names {"), "{agent}");
    assert!(agent.contains("FE name,age ages {"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"key\": \"i\""), "{canonical}");
    // A loop with one name has the canonical form it always had.
    let plain =
        parse_human("fn f(xs: &[i64]) -> i64:\n    for x in xs:\n        return x\n    return 0\n")
            .unwrap();
    assert!(!plain.to_canonical_json().contains("\"key\""));
}

#[test]
fn the_position_is_a_usize_and_a_map_binds_its_own_types() {
    let source =
        |body: &str| format!("fn f(xs: &[i64], ages: Map[str, i64]) -> i64:\n{body}    return 0\n");
    assert_eq!(
        codes(&source("    for i, x in xs:\n        let p: i64 = i\n")),
        vec!["type_mismatch".to_string()]
    );
    assert!(codes(&source(
        "    for i, x in xs:\n        let p: i64 = i64(i) + x\n"
    ))
    .is_empty());
    assert_eq!(
        codes(&source(
            "    for name, age in ages:\n        let n: i64 = name\n"
        )),
        vec!["type_mismatch".to_string()]
    );
    assert!(codes(&source(
        "    for name, age in ages:\n        let n: str = name\n        let a: i64 = age\n"
    ))
    .is_empty());
}

#[test]
fn a_map_is_walked_with_both_names() {
    let program = parse_human(
        "fn f(ages: Map[str, i64]) -> i64:\n    for name in ages:\n        return 1\n    return 0\n",
    )
    .unwrap();
    let lines = crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect::<Vec<_>>();
    assert_eq!(
        lines,
        vec!["for_each_map_one_name @function.f: a map is walked as `for key, value in ages:`, or its keys as `for key in ages.keys():`"]
    );
    // Its keys alone are a list.
    assert!(codes("fn f(ages: Map[str, i64]) -> usize effects [alloc]:\n    let n: usize = 0\n    for name in ages.keys():\n        n += name.len\n    return n\n").is_empty());
    assert_eq!(
        codes("fn f(n: i64) -> i64:\n    for k, v in n:\n        return 1\n    return 0\n"),
        vec!["for_each_not_iterable".to_string()]
    );
}

#[test]
fn a_loops_names_are_checked_where_they_are_written() {
    let refused = |header: &str| {
        parse_human(&format!(
            "fn f(xs: &[i64]) -> i64:\n    {header}\n        return 0\n    return 1\n"
        ))
        .unwrap_err()
    };
    assert!(
        refused("for i, x in 0 .. 3:")
            .contains("a range loop binds one name, the count: `for x in 0 .. 3:`"),
        "{}",
        refused("for i, x in 0 .. 3:")
    );
    assert!(refused("for i, i in xs:").contains("two names must differ"));
    assert!(refused("for i, x, y in xs:").contains("a for loop binds a name, or two"));
    assert!(refused("for 1x in xs:").contains("`1x` is not a name"));
    let program = parse_human(
        "fn f(xs: &[i64]) -> i64:\n    for i, x in xs:\n        return x\n    return 0\n",
    )
    .unwrap();
    let first = program.functions().next().unwrap().body[0].clone();
    assert!(
        matches!(first, Stmt::ForEach { key: Some(ref key), ref var, .. } if key == "i" && var == "x")
    );
}

#[test]
fn each_value_can_be_consumed_but_an_outer_one_only_once() {
    let source = "@copy\nstruct Kept:\n    n: i64\n\nstruct Packet:\n    size: i64\n\nfn take(packet: Packet) -> i64:\n    return packet.size\n\nfn each(packets: Map[str, Packet]) -> i64:\n    let total: i64 = 0\n    for name, packet in packets:\n        total += take(packet)\n    return total\n";
    assert!(codes(source).is_empty(), "{:?}", codes(source));
    let outer = "struct Packet:\n    size: i64\n\nfn take(packet: Packet) -> i64:\n    return packet.size\n\nfn again(packets: Map[str, i64], kept: Packet) -> i64:\n    let total: i64 = 0\n    for name, n in packets:\n        total += take(kept)\n    return total\n";
    assert_eq!(codes(outer), vec!["use_after_move".to_string()]);
}
