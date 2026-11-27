// Methods on built-in types: `line.split(",")`, `scores.set(name, 3)`.
//
// A method call whose name reaches nothing else is the built-in for its
// receiver's type — `str_`, `vec_`, or `map_` with the method's name — so text
// and collections read the way other languages' do without a second set of
// names. Alongside, the everyday text built-ins: trim, prefix and suffix tests,
// replace, case, joining, and parsing numbers into an Option.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn parse_scores(line: str) -> Result[i64, str] effects [alloc]:
    let total: i64 = 0
    for part in line.split(\",\"):
        let field: str = part.trim()
        if field == \"\":
            continue
        total = total + field.to_int().ok_or(f\"not a number: {field}\")?
    return Ok(total)


fn shout(name: str) -> str:
    return f\"hello {name}\".to_upper().replace(\"HELLO\", \"HI\")


fn headline(words: Vec[str]) -> str:
    return words.join(\" | \")


fn tally() -> i64 effects [alloc]:
    let counts: Map[str, i64] = map_new()
    counts.set(\"a\", 1)
    counts.set(\"b\", 2)
    return unwrap_or(counts.get(\"b\"), 0) * 10 if counts.has(\"b\") else 0


fn next_word(calls: &mut [i64]) -> str:
    calls[0] = calls[0] + 1
    return \" padded \"


fn temporary_once(calls: &mut [i64]) -> str:
    return next_word(calls).trim().to_upper()


fn numbers() -> str:
    let parsed: i64 = unwrap_or(\"+5\".to_int(), -1) + unwrap_or(\"-0\".to_int(), -1)
    let rejected: bool = \"9223372036854775808\".to_int().is_none() && \" 5\".to_int().is_none()
    let float: f64 = unwrap_or(\"1e3\".to_float(), 0.0)
    let not_finite: bool = \"inf\".to_float().is_none() && \"NaN\".to_float().is_none()
    return f\"{parsed} {rejected} {float} {not_finite} {\"abc\".starts_with(\"ab\")} {\"abc\".ends_with(\"bc\")}\"
";

const CASES: [(&str, &str, &str); 7] = [
    (
        "parse_scores",
        r#"{"line": "3, 4,, 10 "}"#,
        r#""return": {"Ok": 17}"#,
    ),
    (
        "parse_scores",
        r#"{"line": "3,x"}"#,
        r#""return": {"Err": "not a number: x"}"#,
    ),
    ("shout", r#"{"name": "bo"}"#, r#""return": "HI BO""#),
    (
        "headline",
        r#"{"words": ["a", "b", "c"]}"#,
        r#""return": "a | b | c""#,
    ),
    // A built-in that changes its receiver changes the variable.
    ("tally", "{}", r#""return": 20"#),
    // `next_word` ran once, though its value had to be looked at to choose
    // the built-in, and again at each step of the chain.
    ("temporary_once", r#"{"calls": [0]}"#, r#""calls": [1]"#),
    (
        "numbers",
        "{}",
        r#""return": "5 true 1000.0 true true true""#,
    ),
];

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_method_reaches_the_built_in_for_its_receivers_type() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, args, expected) in CASES {
        let input = format!("{{\"args\": {args}}}");
        let report = run_entry_json(&program, entry, &input).expect("run should report");
        assert!(report.contains(expected), "{entry}{args}: {report}");
        let report =
            run_entry_json_with_ir(&program, &ir, entry, &input).expect("run should report");
        assert!(report.contains(expected), "{entry}{args} from IR: {report}");
        // Names held for a temporary receiver do not outlive the call.
        assert!(!report.contains("\\u0000"), "{entry}: {report}");
    }
}

#[test]
fn built_in_methods_round_trip_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let reparsed = parse_agent(&crate::format::format_agent(&program)).unwrap();
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
}

#[test]
fn a_built_in_method_is_checked_like_the_built_in() {
    for (body, code, ending) in [
        (
            "    return t.replace(\"a\")\n",
            "call_arity",
            "expects 3 argument(s)",
        ),
        (
            "    let b: bool = t.starts_with(5)\n    return t\n",
            "argument_type_mismatch",
            "argument has wrong type",
        ),
        (
            "    return n.trim()\n",
            "unknown_function",
            "called as a method",
        ),
        (
            "    let b: bool = t.starts_with(prefix: \"a\")\n    return t\n",
            "argument_label_unsupported",
            "takes no argument labels",
        ),
    ] {
        let source = format!("fn f(t: str, n: i64) -> str:\n{body}");
        let found = diagnostics(&source);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert_eq!(found[0].0, code, "{body}");
        assert!(found[0].1.ends_with(ending), "{body}: {found:?}");
    }
    // A function of the same name answers first, as it would for any call.
    let own = diagnostics(
        "fn trim(text: str) -> i64:\n    return 7\n\n\nfn f(t: str) -> i64:\n    return t.trim()\n",
    );
    assert!(own.is_empty(), "{own:?}");
}

#[test]
fn an_empty_replacement_pattern_traps() {
    let program = parse_human("fn f(t: str) -> str:\n    return t.replace(\"\", \"x\")\n").unwrap();
    let outcome = run_entry_json(&program, "f", "{\"args\": {\"t\": \"ab\"}}");
    let text = match outcome {
        Ok(report) => report,
        Err(error) => error,
    };
    assert!(text.contains("empty_pattern"), "{text}");
}

#[test]
fn native_backends_refuse_the_new_text_built_ins_by_name() {
    let dir = std::env::temp_dir().join(format!(
        "forgentex_{}_builtin_methods_c",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"text\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "export fn clean(t: str) -> str:\n    return t.trim()\n",
    )
    .unwrap();
    // The method was resolved to the built-in before lowering, so the
    // blocker names what native code would have to provide.
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("intrinsic:str_trim"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ok_or_turns_a_missing_value_into_an_error_try_can_return() {
    // An untyped literal error takes the function's error type under `?`.
    let literal = diagnostics(
        "fn f(t: str) -> Result[i64, i64]:\n    let n: i64 = t.to_int().ok_or(0)?\n    return Ok(n)\n",
    );
    assert!(literal.is_empty(), "{literal:?}");
    let not_option =
        diagnostics("fn f(n: i64) -> Result[i64, str]:\n    return n.ok_or(\"none\")\n");
    assert_eq!(not_option.len(), 1, "{not_option:?}");
    assert!(
        not_option[0].1.ends_with("ok_or needs an Option, not i64"),
        "{not_option:?}"
    );
}
