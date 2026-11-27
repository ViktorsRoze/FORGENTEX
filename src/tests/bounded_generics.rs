// A program's own generic functions bound by `Show`, `Ord`, and `Num`.
//
// The built-ins were typed with these closed bounds, while a program could not
// name them: `fn largest[T: Ord](xs: Vec[T]) -> T` was `unknown_trait`. A
// bound now says what a `T` can do: `Num` computes and orders, `Ord` orders,
// and each shows in a format string.

use std::fs;

use crate::interp::run_entry_json;
use crate::parser::parse_human;

const PROGRAM: &str = "\
fn largest[T: Ord](xs: Vec[T]) -> T:
    let best: T = xs[0]
    for x in xs:
        if x > best:
            best = x
    return best


fn total[T: Num](xs: Vec[T]) -> T:
    let sum: T = xs[0]
    for i in 1 .. xs.len:
        sum = sum + xs[i]
    return sum


fn show_all[T: Show](xs: Vec[T]) -> str effects [alloc]:
    let out: str = \"\"
    for x in xs:
        out = out + f\"<{x}>\"
    return out


fn report() -> str effects [alloc]:
    return f\"{largest([3, 9, 2])} {largest([\"b\", \"c\", \"a\"])} {total([1, 2, 3])} {total([0.5, 0.25])} {show_all([true, false])} {show_all([total([2, 2])])}\"
";

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn a_bound_says_what_a_type_parameter_can_do() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let report = run_entry_json(&program, "report", "{\"args\": {}}").unwrap();
    assert!(
        report.contains("\"return\": \"9 c 6 0.75 <true><false> <4>\""),
        "{report}"
    );
}

#[test]
fn what_a_bound_does_not_give_is_refused_with_the_bound_that_would() {
    assert_eq!(
        lines("fn add[T: Show](a: T, b: T) -> T:\n    return a + b\n\n\nfn less[T: Show](a: T, b: T) -> bool:\n    return a < b\n\n\nfn next[T: Num](a: T) -> T:\n    return a + 1\n"),
        vec![
            "arithmetic_type_mismatch @function.add: arithmetic on a type parameter takes two values of it, bound by `Num`, and gives one: `fn f[T: Num](a: T, b: T) -> T`; a literal is not a `T`",
            "comparison_type_mismatch @function.less: an ordered comparison of a type parameter takes two values of it, bound by `Ord` or `Num`: `fn f[T: Ord](a: T, b: T)`",
            "arithmetic_type_mismatch @function.next: arithmetic on a type parameter takes two values of it, bound by `Num`, and gives one: `fn f[T: Num](a: T, b: T) -> T`; a literal is not a `T` (found $int)",
        ]
    );
    // A type the bound does not admit is refused where the function is called.
    assert_eq!(
        lines("fn total[T: Num](xs: Vec[T]) -> T:\n    return xs[0]\n\n\nfn f() -> str effects [alloc]:\n    return total([\"a\"])\n"),
        vec!["trait_bound_not_satisfied @function.f: 'total' takes an integer or a float, not str (expected Num)"]
    );
}

#[test]
fn native_code_gets_one_copy_per_type() {
    let root =
        std::env::temp_dir().join(format!("forgentex_{}_bounded_native", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Forgentex.toml"),
        "[package]\nname = \"bounded-native\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    fs::write(
        root.join("src/bigger.fgx"),
        "module bounded.native\nfn bigger[T: Ord](a: T, b: T) -> T:\n    if a > b:\n        return a\n    return b\n\n\nexport fn pick(a: i64, b: i64) -> i64:\n    return bigger(a, b)\n",
    )
    .unwrap();
    let (_header, c) = crate::c_backend::generate_c_for_project(&root).unwrap();
    assert!(c.contains("int64_t bigger"), "{c}");
    let _ = fs::remove_dir_all(root);
}
