// Format specs, `f"{price:.2}"`, and open slice ranges, `xs[2 ..]`.

use crate::format::format_human;
use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

fn text(body: &str) -> String {
    let source = format!("fn main() -> str effects [alloc]:\n{body}");
    let program = parse_human(&source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}\n{source}");
    let json = run_entry_json(&program, "main", "{}").expect("main should run");
    let start = json.find("\"return\": \"").expect("a string result") + 11;
    let end = json[start..].find("\",\n").expect("the result's end") + start;
    json[start..end].to_string()
}

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn a_float_is_laid_out_by_precision_width_and_alignment() {
    assert_eq!(
        text("    let p: f64 = 3.14159\n    return f\"[{p:.2}] [{p:8.3}] [{p:<8.1}] [{p:.2e}] [{2.0:.0}] [{p:.2f}] [{-1.5:07.2}]\"\n"),
        "[3.14] [   3.142] [3.1     ] [3.14e0] [2] [3.14] [-001.50]"
    );
}

#[test]
fn an_integer_is_padded_aligned_and_rebased() {
    assert_eq!(
        text("    let n: i64 = 42\n    let m: i64 = -7\n    return f\"[{n:5}] [{n:<5}] [{n:^6}] [{n:05}] [{m:05}] [{n:x}] [{n:X}] [{n:b}] [{n:o}] [{m:x}] [{n:08b}] [{n:d}] [{255:#>6x}]\"\n"),
        "[   42] [42   ] [  42  ] [00042] [-0007] [2a] [2A] [101010] [52] [-7] [00101010] [42] [####ff]"
    );
    // A value wider than its width is never cut.
    assert_eq!(text("    return f\"[{123456:3}]\"\n"), "[123456]");
}

#[test]
fn text_and_bools_align_left_by_default() {
    assert_eq!(
        text("    let name: str = \"ada\"\n    return f\"[{name:6}] [{name:>6}] [{name:*^9}] [{name:s}] [{true:>6}] [{\"é\":3}]\"\n"),
        // Width counts characters, not bytes.
        "[ada   ] [   ada] [***ada***] [ada] [  true] [é  ]"
    );
}

#[test]
fn a_spec_is_written_back_and_is_part_of_the_program() {
    let source = "fn f(p: f64, n: i64) -> str:\n    return f\"{p:.2} {n:>5} {{x}} {n}\"\n";
    let program = parse_human(source).unwrap();
    let human = format_human(&program);
    assert!(human.contains("f\"{p:.2} {n:>5} {{x}} {n}\""), "{human}");
    let agent = crate::format::format_agent(&program);
    assert!(parse_agent(&agent).unwrap().canonical_eq(&program));
    // Without a spec, the canonical form is what it always was; with one, it
    // differs from the same string without.
    let plain = parse_human("fn f(p: f64) -> str:\n    return f\"{p}\"\n").unwrap();
    assert!(!plain.to_canonical_json().contains("specs"));
    let laid_out = parse_human("fn f(p: f64) -> str:\n    return f\"{p:.2}\"\n").unwrap();
    assert!(laid_out.to_canonical_json().contains("\"specs\": [\".2\"]"));
}

#[test]
fn a_spec_must_fit_its_value() {
    assert_eq!(
        lines("fn f(n: i64, x: f64, s: str) -> str:\n    return f\"{n:.2} {x:x} {s:05} {s:b} {n:e}\"\n"),
        vec![
            "format_spec_type @function.f: the layout `.2` is for a float, and `n` is i64",
            "format_spec_type @function.f: the layout `x` is for an integer, and `x` is f64",
            "format_spec_type @function.f: the layout `05` is for a number, and `s` is str",
            "format_spec_type @function.f: the layout `b` is for an integer, and `s` is str",
            "format_spec_type @function.f: the layout `e` is for a float, and `n` is i64",
        ]
    );
    let bad = parse_human("fn f(n: i64) -> str:\n    return f\"{n:q}\"\n").unwrap_err();
    assert!(bad.contains("invalid format spec `q`"), "{bad}");
    assert!(
        bad.contains("[[fill]align][0][width][.precision][type]"),
        "{bad}"
    );
    let wide = parse_human("fn f(n: i64) -> str:\n    return f\"{n:999999}\"\n").unwrap_err();
    assert!(wide.contains("too large"), "{wide}");
}

#[test]
fn a_spec_is_split_at_the_last_colon_outside_brackets_strings_and_paths() {
    use crate::format_spec::split_hole;
    assert_eq!(split_hole("price:.2"), ("price", Some(".2")));
    assert_eq!(split_hole("f(x: 1):5"), ("f(x: 1)", Some("5")));
    assert_eq!(split_hole("f(x: 1)"), ("f(x: 1)", None));
    assert_eq!(split_hole("Named::name(d)"), ("Named::name(d)", None));
    assert_eq!(
        split_hole("Named::name(d):>5"),
        ("Named::name(d)", Some(">5"))
    );
    assert_eq!(split_hole("\"a:b\""), ("\"a:b\"", None));
    let source = "@copy\nstruct Dog:\n    age: i64\n\ntrait Named:\n    requires name(d: Self) -> str\n\nimpl Named for Dog:\n    name = dog_name\n\nfn dog_name(d: Dog) -> str:\n    return \"rex\"\n\nfn main() -> str effects [alloc]:\n    let d: Dog = Dog(age: 3)\n    return f\"[{Named::name(d):>5}] [{Named::name(d)}] [{d.age:03}]\"\n";
    let program = parse_human(source).expect("source should parse");
    assert!(crate::typecheck::check(&program).is_empty());
    let json = run_entry_json(&program, "main", "{}").unwrap();
    assert!(json.contains("\"[  rex] [rex] [003]\""), "{json}");
}

#[test]
fn a_hash_in_a_string_is_text_not_a_comment() {
    assert_eq!(
        text("    let tag: str = \"x#y\"  # a comment\n    return f\"{tag} #{tag} \\\"#\\\" {255:#>6x}\"\n"),
        "x#y #x#y \\\"#\\\" ####ff"
    );
}

#[test]
fn a_slice_range_may_leave_out_either_end() {
    assert_eq!(
        text("    let xs: Vec[i64] = [1, 2, 3, 4, 5]\n    let head: Vec[i64] = xs[.. 2].to_vec()\n    let tail: Vec[i64] = xs[3 ..].to_vec()\n    return f\"{head.sum()} {tail.sum()} {xs[1 ..].to_vec().len} {xs[..].to_vec().len}\"\n"),
        "3 9 4 5"
    );
    // The bounds are part of the program: the formatter writes them out.
    let program =
        parse_human("fn f(xs: &[i64]) -> i64:\n    return xs[2 ..].sum() + xs[.. 1].sum()\n")
            .unwrap();
    assert!(
        format_human(&program).contains("xs[2 .. xs.len].sum() + xs[0 .. 1].sum()"),
        "{}",
        format_human(&program)
    );
    // An open end reads its base twice, so the base must be a place.
    let twice = parse_human("fn make() -> Vec[i64] effects [alloc]:\n    return [1]\n\nfn f() -> usize effects [alloc]:\n    return make()[1 ..].to_vec().len\n").unwrap_err();
    assert!(
        twice.contains("an open range end is `make().len`, which would evaluate `make()` again"),
        "{twice}"
    );
    for base in ["[1, 2][1 ..]", "xs[i + 1][1 ..]", "xs[at(xs)][1 ..]"] {
        let source = format!("fn at(xs: &[Vec[i64]]) -> usize:\n    return 0\n\nfn f(xs: &[Vec[i64]], i: usize) -> usize:\n    return {base}.len\n");
        let refused = parse_human(&source).unwrap_err();
        assert!(
            refused.contains("bind it with `let` first"),
            "{base}: {refused}"
        );
    }
    for base in ["xs[0][1 ..]", "xs[i][1 ..]", "grid.rows[i][..]"] {
        let source = format!("fn f(xs: &[Vec[i64]], i: usize) -> usize:\n    return {base}.len\n");
        assert!(parse_human(&source).is_ok(), "{base}");
    }
}
