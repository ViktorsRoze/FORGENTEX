// Method calls: `xs.push(x)`.
//
// A method call is the call it spells, with the receiver first: `a.f(b)` is
// `f(a, b)`, resolved by the same rules, so every built-in and every function
// whose first parameter fits can be called either way. The AST records which
// way it was written, so the source prints back as written.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
struct Point:
    x: i64
    y: i64


fn shifted(point: Point, dx: i64) -> Point:
    return Point(point.x + dx, point.y)


fn manhattan(point: Point) -> i64:
    return point.x + point.y


fn magnitude(value: i64) -> i64:
    if value < 0:
        return -value
    return value


fn grown() -> usize effects [alloc]:
    let xs: Vec[i64] = [1, 2]
    xs.push(3)
    xs.push(xs[0] + xs[2])
    return xs.len


fn chained() -> i64:
    let origin: Point = Point(1, 2)
    return origin.shifted(10).shifted(-1).manhattan()


fn negated() -> i64:
    let value: i64 = 5
    return (-value).magnitude() + (2 - 9).magnitude()
";

const EXPECTED: [(&str, &str); 3] = [
    // The receiver of a mutating built-in is the vector itself.
    ("grown", "\"return\": 4"),
    // (1, 2) -> (11, 2) -> (10, 2) -> 12.
    ("chained", "\"return\": 12"),
    ("negated", "\"return\": 12"),
];

fn codes_and_messages(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_method_call_runs_as_the_call_it_spells() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
        // The backend IR carries expressions as text and reparses them.
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry} from IR: {report}");
    }
}

#[test]
fn a_method_call_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    // Including the parentheses a negated or computed receiver needs.
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(
        agent.contains("origin.shifted(10).shifted(-1).manhattan()"),
        "{agent}"
    );
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    assert_eq!(crate::format::format_human(&reparsed), PROGRAM);
}

#[test]
fn the_two_forms_differ_only_in_how_they_were_written() {
    let method = parse_human("fn f() -> usize effects [alloc]:\n    let xs: Vec[i64] = [1]\n    xs.push(2)\n    return xs.len\n").unwrap();
    let call = parse_human("fn f() -> usize effects [alloc]:\n    let xs: Vec[i64] = [1]\n    push(xs, 2)\n    return xs.len\n").unwrap();
    let method_json = method.to_canonical_json();
    let call_json = call.to_canonical_json();
    // The flag is the only difference, and a call written the older way has
    // none, so existing canonical forms are unchanged.
    assert!(method_json.contains("\"method\": true"), "{method_json}");
    assert!(!call_json.contains("\"method\""), "{call_json}");
    let unflagged = method_json
        .lines()
        .filter(|line| !line.contains("\"method\": true"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(unflagged, call_json.trim_end_matches('\n'));
}

#[test]
fn a_method_call_lowers_to_the_same_c_as_its_call_form() {
    let root =
        std::env::temp_dir().join(format!("forgentex_{}_method_calls_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let functions = "fn double(value: i64) -> i64:\n    return value * 2\n\n\nfn plus(value: i64, more: i64) -> i64:\n    return value + more\n\n\n";
    let mut generated = Vec::new();
    for (form, body) in [
        ("method", "seed.double().plus(3)"),
        ("call", "plus(double(seed), 3)"),
    ] {
        let dir = root.join(form);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Forgentex.toml"),
            "[package]\nname = \"calls\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
        )
        .unwrap();
        let source = format!("{functions}fn run(seed: i64) -> i64:\n    return {body}\n");
        std::fs::write(dir.join("src/main.fgx"), source).unwrap();
        let (_, c_source) = crate::c_backend::generate_c_for_project(&dir).unwrap();
        generated.push(c_source);
    }
    let _ = std::fs::remove_dir_all(&root);
    // Only the recorded source hash may differ: the text differs, the code not.
    let code = |text: &str| {
        text.lines()
            .filter(|line| !line.contains("source_hash") && !line.contains("sha256"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(code(&generated[0]), code(&generated[1]));
}

#[test]
fn a_property_called_like_a_method_is_named_as_a_property() {
    let found = codes_and_messages("fn f(xs: &[i64]) -> usize:\n    return xs.len()\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "unknown_function");
    assert!(
        found[0].1.contains("`.len` is a property of &[i64]"),
        "{found:?}"
    );

    let field =
        codes_and_messages("struct P:\n    x: i64\n\nfn f(p: P) -> i64:\n    return p.x()\n");
    assert!(field[0].1.contains("`.x` is a property of P"), "{field:?}");

    let missing = codes_and_messages("fn f(v: i64) -> i64:\n    return v.nosuch(1)\n");
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].1.ends_with("called as a method"), "{missing:?}");
}

#[test]
fn a_postfix_on_a_prefix_operand_keeps_its_parentheses() {
    // `(-p).x` is a field of the negation; printed as `-p.x` it would reparse
    // as the negation of a field. The same holds for indexing and methods.
    for source in [
        "fn f(p: i64) -> i64:\n    return (-p).x\n",
        "fn f(p: i64) -> i64:\n    return (-p)[0]\n",
        "fn f(p: i64) -> i64:\n    return (-p).g()\n",
        "fn f(p: i64) -> i64:\n    return (3).g()\n",
    ] {
        let program = parse_human(source).unwrap();
        let printed = crate::format::format_human(&program);
        assert_eq!(printed, source);
        assert!(
            program.canonical_eq(&parse_human(&printed).unwrap()),
            "{printed}"
        );
    }
}
