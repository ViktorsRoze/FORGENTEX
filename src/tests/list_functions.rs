// List functions that take a function: `scores.filter(|s: i64| s > limit)`.
//
// map, filter, any, all, find, and fold call the function they are given once
// per element, in order, and are typed by it: `map` over a `Vec[T]` with an
// `Fn[T, U]` is a `Vec[U]`. A list function performs its function's effects,
// and `map` and `filter` allocate, as growing a list with `push` does.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn double(n: i64) -> i64:
    return n * 2


fn summary(scores: Vec[i64], limit: i64) -> str effects [alloc]:
    let high: Vec[i64] = scores.filter(|s: i64| s > limit).map(double)
    let total: i64 = high.fold(0, |acc: i64, s: i64| acc + s)
    let first: i64 = unwrap_or(scores.find(|s: i64| s % 2 == 0), -1)
    let any_high: bool = scores.any(|s: i64| s > 90)
    let all_positive: bool = scores.all(|s: i64| s > 0)
    return f\"{high.len} {total} {first} {any_high} {all_positive} {scores.contains(7)}\"


fn names(words: Vec[str]) -> str effects [alloc]:
    return words.map(|w: str| w.trim().to_upper()).filter(|w: str| w != \"\").join(\",\")


fn stops_early() -> str effects [alloc]:
    let xs: Vec[i64] = [1, 4, 3]
    let some: bool = xs.any(|n: i64| 10 / (3 - n) > 0)
    let every: bool = xs.all(|n: i64| 10 / (3 - n) > 0)
    let found: i64 = unwrap_or(xs.find(|n: i64| 10 / (3 - n) > 0), 0)
    return f\"{some} {every} {found}\"
";

const CASES: [(&str, &str, &str); 4] = [
    (
        "summary",
        r#"{"scores": [5, 40, 12, 95, 7], "limit": 10}"#,
        r#""return": "3 294 40 true true true""#,
    ),
    (
        "summary",
        r#"{"scores": [], "limit": 10}"#,
        r#""return": "0 0 -1 false true false""#,
    ),
    (
        "names",
        r#"{"words": [" ann", "", "bo "]}"#,
        r#""return": "ANN,BO""#,
    ),
    // Each stops at the element that decides it, before 3 divides by zero.
    ("stops_early", "{}", r#""return": "true false 1""#),
];

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn list_functions_call_their_function_per_element_in_order() {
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
    }
}

#[test]
fn list_functions_round_trip_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let reparsed = parse_agent(&crate::format::format_agent(&program)).unwrap();
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
}

#[test]
fn a_list_function_performs_its_functions_effects() {
    // The closure reads a file, so the call reads a file.
    let reads = diagnostics(
        "fn f(paths: Vec[str]) -> usize effects [alloc]:\n    return paths.map(|p: str| core_fs_read_text(p)).len\n",
    );
    assert!(
        reads
            .iter()
            .any(|(code, message)| code == "undeclared_effect" && message.contains("fs.read")),
        "{reads:?}"
    );
    // A new list is grown, so `map` allocates; `any` builds nothing.
    let grows =
        diagnostics("fn f(xs: Vec[i64]) -> usize:\n    return xs.map(|n: i64| n * 2).len\n");
    assert_eq!(grows.len(), 1, "{grows:?}");
    assert!(grows[0].1.contains("'alloc'"), "{grows:?}");
    let reads_only =
        diagnostics("fn f(xs: Vec[i64]) -> bool:\n    return xs.any(|n: i64| n > 2)\n");
    assert!(reads_only.is_empty(), "{reads_only:?}");
}

#[test]
fn a_list_function_is_typed_by_the_function_it_is_given() {
    for (body, ending) in [
        (
            "    return xs.any(|n: i64| n)\n",
            "vec_any's function must return bool, not i64",
        ),
        (
            "    let b: Vec[i64] = xs.map(|s: str| 1)\n    return true\n",
            "vec_map's function must take i64, not str",
        ),
        (
            "    let c: i64 = xs.fold(0, |acc: i64, n: i64| acc > n)\n    return true\n",
            "vec_fold's function must return the accumulator, an integer, not bool",
        ),
        (
            "    return xs.contains(\"x\")\n",
            "vec_contains looks for a i64",
        ),
        ("    return (5).any(|n: i64| n > 1)\n", "called as a method"),
    ] {
        let source = format!("fn f(xs: Vec[i64]) -> bool effects [alloc]:\n{body}");
        let found = diagnostics(&source);
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(found[0].1.ends_with(ending), "{body}: {found:?}");
    }
}

#[test]
fn native_backends_refuse_list_functions_by_name() {
    let dir =
        std::env::temp_dir().join(format!("forgentex_{}_list_functions_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"lists\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "export fn positive(xs: &[i64]) -> bool:\n    return xs.all(|n: i64| n > 0)\n",
    )
    .unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("intrinsic:vec_all"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}
