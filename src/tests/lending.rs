// `order: &Order` and `order: &mut Order`: a parameter lent its argument, to
// read or to change where it is, which the caller keeps.

use crate::format::{format_agent, format_human};
use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const DECLS: &str = "struct Big:\n    items: Vec[i64]\n    n: i64\n\nstruct Two:\n    a: Big\n    b: Big\n\nfn big(n: i64) -> Big effects [alloc]:\n    return Big(items: [n], n: n)\n\nfn total(b: &Big) -> i64:\n    return b.items.sum() + b.n\n\nfn bump(b: &mut Big) -> void effects [alloc]:\n    b.n += 1\n    push(b.items, b.n)\n\nfn count(m: &mut Map[str, i64], key: str) -> void:\n    m.set(key, m.get_or(key, 0) + 1)\n\nfn copy_n(a: &mut Big, b: &Big) -> void:\n    a.n = b.n\n\nfn eat(b: Big) -> i64:\n    return b.n\n\n";

fn found(rest: &str) -> Vec<String> {
    let program = parse_human(&format!("{DECLS}{rest}")).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

fn returns(body: &str) -> String {
    let source = format!("{DECLS}fn main() -> str effects [alloc]:\n{body}");
    let program = parse_human(&source).expect("source should parse");
    let problems = crate::typecheck::check(&program);
    assert!(problems.is_empty(), "{problems:?}\n{source}");
    let json = run_entry_json(&program, "main", "{}").expect("main should run");
    json.split("\"return\": \"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_lent_value_is_read_or_changed_and_the_caller_keeps_it() {
    assert_eq!(
        returns("    let b: Big = big(1)\n    let before: i64 = total(b)\n    bump(b)\n    b.bump()\n    return f\"{before} {b.total()} {b.n} {b.items.len}\"\n"),
        "2 9 3 3"
    );
    // A field, an element, a map, and a whole new value.
    assert_eq!(
        returns("    let t: Two = Two(a: big(1), b: big(7))\n    let xs: Vec[Big] = [big(1), big(2)]\n    let i: usize = 0\n    let m: Map[str, i64] = map_new()\n    bump(t.a)\n    bump(xs[i + 1])\n    copy_n(t.a, t.b)\n    count(m, \"k\")\n    m.count(\"k\")\n    return f\"{t.a.n} {t.a.items.len} {xs[0].n} {xs[1].n} {m.get_or(\"k\", 0)}\"\n"),
        "7 2 1 3 2"
    );
}

#[test]
fn what_was_changed_stays_changed_when_the_function_returns_early() {
    let program = parse_human(&format!("{DECLS}fn step(b: &mut Big) -> Result[i64, str]:\n    b.n = 50\n    let x: i64 = \"no\".to_int().ok_or(\"stop\")?\n    b.n = 60\n    return Ok(x)\n\nfn through(b: &mut Big) -> void effects [alloc]:\n    let r: Result[i64, str] = step(b)\n    b = Big(items: [], n: b.n + 1)\n\nfn main() -> i64 effects [alloc]:\n    let b: Big = big(1)\n    through(b)\n    return b.n\n")).unwrap();
    assert!(crate::typecheck::check(&program).is_empty());
    assert!(run_entry_json(&program, "main", "{}")
        .unwrap()
        .contains("\"return\": 51"));
}

#[test]
fn what_is_lent_to_read_cannot_change() {
    for body in [
        "b.n = 2",
        "b.items[0] = 2",
        "push(b.items, 2)",
        "bump(b)",
        "b.bump()",
        "b = big(2)",
        "b.n += 1",
    ] {
        let lines = found(&format!(
            "fn f(b: &Big) -> void effects [alloc]:\n    {body}\n"
        ));
        assert!(
            lines.len() == 1
                && lines[0].starts_with("immutable_write")
                && lines[0].contains("take it as `b: &mut Big`"),
            "{body}: {lines:?}"
        );
    }
}

#[test]
fn what_is_lent_cannot_be_given_away() {
    for (ret, body) in [
        ("Big", "return b"),
        ("Vec[i64]", "return b.items"),
        ("i64", "return eat(b)"),
        ("Two", "return Two(a: b, b: big(1))"),
    ] {
        for lent in ["&Big", "&mut Big"] {
            let lines = found(&format!(
                "fn f(b: {lent}) -> {ret} effects [alloc]:\n    {body}\n"
            ));
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with("lent_value_given_away")
                        && line.contains(&format!("`b: {lent}`"))),
                "{lent} {body}: {lines:?}"
            );
        }
        let cloned = body
            .replace("b.items", "b.items.clone()")
            .replace("return b", "return b.clone()")
            .replace(".clone().items", ".items")
            .replace("eat(b)", "eat(b.clone())")
            .replace("a: b,", "a: b.clone(),");
        let lines = found(&format!(
            "fn f(b: &Big) -> {ret} effects [alloc]:\n    {cloned}\n"
        ));
        assert!(lines.is_empty(), "{cloned}: {lines:?}");
    }
}

#[test]
fn what_is_lent_to_change_is_lent_to_one_alone_and_is_a_place() {
    let main = |body: &str| {
        found(&format!("fn eats(a: &mut Big, xs: Vec[i64]) -> void:\n    a.n = 1\n\nfn main() -> void effects [alloc]:\n    let b: Big = big(1)\n    let t: Two = Two(a: big(1), b: big(2))\n    let xs: Vec[Big] = [big(1), big(2)]\n    {body}\n"))
    };
    for body in ["copy_n(b, b)", "copy_n(xs[0], xs[1])", "eats(b, b.items)"] {
        let lines = main(body);
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("mutable_borrow_alias")),
            "{body}: {lines:?}"
        );
    }
    assert!(
        main("copy_n(t.a, t.b)").is_empty(),
        "{:?}",
        main("copy_n(t.a, t.b)")
    );
    assert!(main("bump(big(1))")[0].starts_with("changed_argument_not_a_place"));
    let live = main("let s: &[i64] = b.items[0 .. 1]\n    bump(b)\n    let x: i64 = s[0]");
    assert!(
        live.iter()
            .any(|line| line.starts_with("mutable_borrow_alias")),
        "{live:?}"
    );
    let gone = main("let n: i64 = eat(b)\n    bump(b)");
    assert!(
        gone.iter().any(|line| line.starts_with("use_after_move")),
        "{gone:?}"
    );
}

#[test]
fn lending_is_a_parameters_alone() {
    let one = |rest: &str, code: &str| {
        let lines = found(rest);
        assert!(
            lines.iter().any(|line| line.starts_with(code)),
            "{rest}: {lines:?}"
        );
    };
    one(
        "struct Keep:\n    b: &Big\n",
        "reference_not_a_parameter @struct.Keep",
    );
    one("enum Keep:\n    One(&Big)\n", "reference_not_a_parameter");
    one(
        "fn f(b: &Big) -> &Big:\n    return b\n",
        "reference_not_a_parameter",
    );
    one(
        "fn f(b: &Big) -> void:\n    let xs: Vec[&Big] = []\n",
        "reference_not_a_parameter",
    );
    one(
        "fn f(b: &mut Big) -> void:\n    let b: i64 = 1\n",
        "lent_parameter_shadowed",
    );
    one(
        "fn g(f: Fn[Big, void]) -> void:\n    return\n\nfn h() -> void:\n    g(bump)\n",
        "lending_function_not_a_value",
    );
    one(
        "trait Bumps:\n    requires more(self: &mut Self) -> void\n",
        "trait_method_lends_to_change",
    );
}

#[test]
fn a_traits_method_may_be_lent_its_receiver() {
    let implementing = |own: &str| {
        format!("trait Sized:\n    requires size(self: &Self) -> i64\n\nfn big_size(b: {own}) -> i64:\n    return b.n\n\nimpl Sized for Big:\n    size = big_size\n\nfn twice[T: Sized](x: &T) -> i64:\n    return x.size() + x.size()\n\nfn main() -> i64 effects [alloc]:\n    let b: Big = big(4)\n    return twice(b) + b.size() + b.n\n")
    };
    assert!(
        found(&implementing("&Big")).is_empty(),
        "{:?}",
        found(&implementing("&Big"))
    );
    let program = parse_human(&format!("{DECLS}{}", implementing("&Big"))).unwrap();
    assert!(run_entry_json(&program, "main", "{}")
        .unwrap()
        .contains("\"return\": 16"));
    let taken = found(&implementing("Big"));
    assert!(
        taken
            .iter()
            .any(|line| line.starts_with("trait_method_signature_mismatch")),
        "{taken:?}"
    );
}

#[test]
fn lending_reads_back_the_same_in_both_syntaxes() {
    let program = parse_human(DECLS).unwrap();
    let agent = format_agent(&program);
    assert!(
        agent.contains("F bump(b &mut Big)") && agent.contains("F total(b &Big)"),
        "{agent}"
    );
    assert_eq!(parse_agent(&agent).unwrap(), program);
    assert_eq!(parse_human(&format_human(&program)).unwrap(), program);
}

#[test]
fn native_backends_refuse_it_by_name() {
    let program =
        parse_human("struct P:\n    a: i64\n\nfn f(p: &mut P) -> void:\n    p.a = 1\n").unwrap();
    let ir = crate::backend::lower_program_to_run_ir(&program);
    let text = format!("{ir:?}");
    assert!(text.contains("lent_parameter:p"), "{text}");
}

#[test]
fn a_traits_lent_receiver_is_still_lent_after_formatting() {
    let source = "trait Sized:\n    requires size(self: &Self) -> i64\n    requires grow(self: &mut Self, by: i64) -> void\n";
    let program = crate::parser::parse_human(source).unwrap();
    assert_eq!(crate::format::format_human(&program), source);
    let dense = crate::format::format_agent(&program);
    assert!(dense.contains("size(self &Self)"), "{dense}");
    let back = crate::parser::parse_agent(&dense).unwrap();
    assert_eq!(crate::format::format_human(&back), source);
}
