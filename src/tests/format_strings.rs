// Format strings: `f"total: {sum} of {count}"`.
//
// Before these, building text from values meant nesting `str_concat` and
// `int_to_str` calls, and a float could not be shown at all. A format string
// renders each value in its hole, in order; a plain string keeps its braces as
// text, so no existing string changes meaning.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn report(name: str, count: i64, ratio: f64, done: bool) -> str:
    return f\"{name}: {count} items, {ratio} done={done}\"


fn every_kind() -> str:
    return report(\"jobs\", 3 * 10, 2.0, true)


fn negative_and_fraction() -> str:
    let below: i32 = -7
    let half: f64 = 0.5
    return f\"{below} {half} {-below}\"


fn adjacent() -> str:
    let a: i64 = 1
    let b: i64 = 2
    return f\"{a}{b}\"


fn literal_braces() -> str:
    return f\"{{not a hole}} \\\"quoted\\\"\\t{str_concat(\"a\", \"}\")}\"


fn plain_string_keeps_braces() -> str:
    return \"{name}\"
";

const EXPECTED: [(&str, &str); 5] = [
    ("every_kind", r#""return": "jobs: 30 items, 2.0 done=true""#),
    // A float shows as its literal is written; a negative value keeps its sign.
    ("negative_and_fraction", r#""return": "-7 0.5 7""#),
    ("adjacent", r#""return": "12""#),
    // Doubled braces are text, escapes apply, and a hole may hold a string.
    (
        "literal_braces",
        r#""return": "{not a hole} \"quoted\"\ta}""#,
    ),
    ("plain_string_keeps_braces", r#""return": "{name}""#),
];

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn a_format_string_renders_each_value_in_its_hole() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry} from IR: {report}");
    }
}

#[test]
fn a_format_string_round_trips_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("f\"{a}{b}\""), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    assert_eq!(crate::format::format_human(&reparsed), PROGRAM);
}

#[test]
fn the_canonical_form_keeps_one_more_text_than_values() {
    let program = parse_human("fn f(a: i64, b: i64) -> str:\n    return f\"{a}{b}\"\n").unwrap();
    let canonical = program.to_canonical_json();
    assert!(
        canonical.contains("\"kind\": \"format_string\""),
        "{canonical}"
    );
    assert!(
        canonical.contains("\"texts\": [\"\", \"\", \"\"]"),
        "{canonical}"
    );
    assert!(canonical.contains(".value.1"), "{canonical}");
}

#[test]
fn only_integers_floats_bools_and_strings_can_be_shown() {
    let list = "fn f() -> str effects [alloc]:\n    let xs: Vec[i64] = [1]\n    return f\"{xs}\"\n";
    assert_eq!(
        codes(list),
        vec!["format_value_not_displayable".to_string()]
    );
    let program = parse_human(list).unwrap();
    let message = crate::typecheck::check(&program)[0].message.clone();
    assert!(message.ends_with("not Vec[i64]"), "{message}");

    // Rendering text needs no declared effect, as `str_concat` needs none.
    assert!(codes("fn f(n: i64) -> str:\n    return f\"n={n}\"\n").is_empty());
}

#[test]
fn a_shown_value_is_read_not_moved() {
    let source = "struct Packet:\n    value: u8\n\nfn take(packet: Packet) -> u8:\n    return packet.value\n\nfn f(packet: Packet) -> u8:\n    let label: str = f\"{packet.value}\"\n    return take(packet)\n";
    assert!(codes(source).is_empty(), "{:?}", codes(source));
}

#[test]
fn a_malformed_hole_is_a_parse_error_that_says_how_to_write_a_brace() {
    for (body, expected) in [
        ("f\"{x\"", "unclosed '{'"),
        ("f\"x}\"", "write '}}' for a brace"),
        ("f\"{}\"", "write '{{' for a brace"),
        ("f\"{1 +}\"", "in format string"),
    ] {
        let source = format!("fn f(x: i64) -> str:\n    return {body}\n");
        let error = parse_human(&source).expect_err(body);
        assert!(error.contains(expected), "{body}: {error}");
    }
}

#[test]
fn the_optimizer_reaches_inside_a_format_string() {
    let mut program = parse_human("fn f() -> str:\n    return f\"{2 * 3}\"\n").unwrap();
    crate::optimize::optimize_program(&mut program);
    let printed = crate::format::format_human(&program);
    assert!(printed.contains("f\"{6}\""), "{printed}");
}

#[test]
fn native_backends_refuse_a_format_string_rather_than_lower_it_weakly() {
    let dir =
        std::env::temp_dir().join(format!("forgentex_{}_format_string_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"text\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "fn label(n: i64) -> str:\n    return f\"n={n}\"\n",
    )
    .unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("op:format_string"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_inside_a_hole_may_hold_an_escape_or_a_hash() {
    let source = "fn main() -> str effects [alloc]:\n    let xs: Vec[str] = [\"a\", \"b\"]\n    return f\"{xs.join(\" # \")}{xs.join(\"\\n\")}!\"  # said\n";
    let lexed = crate::lexer::lex("t.fgx", source);
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    assert_eq!(lexed.comments.len(), 1, "{:?}", lexed.comments);
    let json =
        crate::interp::run_entry_json(&crate::parser::parse_human(source).unwrap(), "main", "{}")
            .unwrap();
    assert!(json.contains("\"return\": \"a # ba\\nb!\""), "{json}");
}
