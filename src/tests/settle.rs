//! What a body's types decide before it runs (`src/settle.rs`): literals that
//! are floats by their place, names of their own in inner blocks, and the
//! width of integer arithmetic. And what the checker asks of `push` and `set`.

use crate::interp::run_entry_json;
use crate::parser::parse_human;

const DECLS: &str = "struct Box:\n    w: f64\n    n: i32\n\nstruct Pair[A, B]:\n    a: A\n    b: B\n\nfn half(x: f64) -> f64:\n    return x / 2\n\nfn whole() -> f64:\n    return 7\n\nfn pick[T](a: T, b: T, first: bool) -> T:\n    return a if first else b\n\nfn eat(xs: Vec[str]) -> usize:\n    return xs.len\n\nfn touch(b: &mut Box, by: f64) -> f64:\n    b.w += by\n    return b.w\n\n";

fn problems(body: &str) -> Vec<String> {
    let source = format!("{DECLS}fn main() -> str effects [alloc]:\n{body}");
    let program = parse_human(&source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

/// What `main` returns, or the message it stops with.
fn returns(body: &str) -> String {
    let source = format!("{DECLS}fn main() -> str effects [alloc]:\n{body}");
    let program = parse_human(&source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}\n{source}");
    match run_entry_json(&program, "main", "{}") {
        Ok(json) => {
            let text = json.split("\"return\": \"").nth(1).unwrap();
            text.split('"').next().unwrap().to_string()
        }
        Err(error) => error,
    }
}

#[test]
fn a_whole_number_where_a_float_goes_is_one() {
    // Each of these was an integer, so each division lost its fraction.
    for (value, expected) in [
        ("half(7)", "3.5"),
        ("whole() / 2", "3.5"),
        ("Box(w: 5, n: 1).w / 2", "2.5"),
        ("[1, 2.5][0] / 2", "0.5"),
        ("clamp(0.5, 3, 4) / 2", "1.5"),
        ("(2.5 * 4) - 2 / 4", "9.5"),
        ("half(1 / 2)", "0.25"),
    ] {
        assert_eq!(
            returns(&format!(
                "    let x: f64 = {value}\n    return f\"{{x}}\"\n"
            )),
            expected,
            "{value}"
        );
    }
    for (ty, value, read, expected) in [
        ("f64", "9", "x / 2", "4.5"),
        ("f64", "-9", "x / 2", "-4.5"),
        ("f64", "1 / 2", "x", "0.5"),
        ("f64", "1 if true else 2", "x / 2", "0.5"),
        ("f64", "pick(3, 5, true)", "x / 2", "1.5"),
        ("Vec[f64]", "[1, 2, 3]", "x[0] / 2", "0.5"),
        ("Vec[f64]", "vec_of(1, 3)", "x[2] / 2", "0.5"),
        ("Vec[f64]", "[2.5].map(|y: f64| 1)", "x[0] / 2", "0.5"),
        ("Vec[f64]", "[]", "x.sum()", "0.0"),
        ("(f64, i64)", "(3, 3)", "x.0 / 2", "1.5"),
        ("Pair[f64, i64]", "Pair(1, 3)", "x.a / 2", "0.5"),
        ("Pair[f64, i64]", "Pair(1, 3)", "x.b / 2", "1"),
        ("Option[f64]", "Some(3)", "x.unwrap() / 2", "1.5"),
        (
            "Map[str, f64]",
            "{\"a\": 3}",
            "x.get_or(\"b\", 5) / 2",
            "2.5",
        ),
        (
            "Map[str, f64]",
            "{\"a\": 3}",
            "x.get(\"b\").unwrap_or(5) / 2",
            "2.5",
        ),
    ] {
        assert_eq!(
            returns(&format!(
                "    let x: {ty} = {value}\n    return f\"{{{read}}}\"\n"
            )),
            expected,
            "{ty} = {value}"
        );
    }
    assert_eq!(
        returns("    let xs: Vec[f64] = []\n    xs.push(3)\n    push(xs, 5)\n    xs[0] = 7\n    let t: f64 = xs.fold(0, |a: f64, x: f64| a + x)\n    return f\"{xs[0] / 2} {xs[1] / 2} {t / 8}\"\n"),
        "3.5 2.5 1.5"
    );
}

#[test]
fn a_name_in_an_inner_block_is_its_own() {
    assert_eq!(
        returns("    let x: str = \"out\"\n    let seen: str = \"\"\n    if x.len > 1:\n        let x: i64 = 5\n        let held: Fn[i64, i64] = |n: i64| n + x\n        seen += f\"{x + 1}{held(2)}\"\n        for x in [\"p\", \"q\"]:\n            seen += x\n        x += 1\n        seen += f\"{x}\"\n    for x in 0 .. 2:\n        seen += f\"{x}\"\n    match Some(2.5):\n        case Some(x):\n            seen += f\"{x}\"\n        case None:\n            seen += \"none\"\n    return seen + x\n"),
        "67pq6012.5out"
    );
    // Nor is the outer one taken away when the inner one is.
    let taken = "    let v: f64 = 2\n    if v > 1:\n        let v: Vec[str] = [\"x\"]\n        let n: usize = eat(v)\n    return f\"{v}\"\n";
    assert_eq!(returns(taken), "2.0");
    let twice = "    let v: f64 = 2\n    if v > 1:\n        let v: Vec[str] = [\"x\"]\n        let n: usize = eat(v) + eat(v)\n    return f\"{v}\"\n";
    let found = problems(twice);
    assert!(!found.is_empty());
    for line in found {
        assert!(
            line.contains("use_after_move") && !line.contains('′'),
            "{line}"
        );
    }
}

#[test]
fn whole_numbers_are_checked_at_the_width_they_have() {
    for (body, expected) in [
        (
            "    let b: Box = Box(1, 2147483647)\n    return f\"{b.n + 1}\"\n",
            "+ result 2147483648 does not fit i32",
        ),
        (
            "    let a: i8 = -128\n    return f\"{-a}\"\n",
            "- result 128 does not fit i8",
        ),
        (
            "    let xs: Vec[u8] = [200, 56]\n    return f\"{xs.sum()}\"\n",
            "256 does not fit u8",
        ),
        (
            "    let a: i16 = -32768\n    return f\"{abs(a)}\"\n",
            "32768 does not fit i16",
        ),
        (
            "    let a: usize = 3\n    return f\"{a - 5}\"\n",
            "- result -2 does not fit usize",
        ),
    ] {
        let stopped = returns(body);
        assert!(stopped.contains("integer_overflow"), "{stopped}");
        assert!(stopped.contains(expected), "{stopped}");
    }
    // The upper half of `u64` is there to be used.
    assert_eq!(
        returns("    let a: u64 = 9223372036854775807\n    let b: u64 = a + 5\n    return f\"{b} {b / 3} {b % 10} {b - a} {b >> 60}\"\n"),
        "9223372036854775812 3074457345618258604 2 5 8"
    );
}

#[test]
fn a_lent_place_is_read_when_the_call_starts() {
    assert_eq!(
        returns("    let b: Box = Box(1, 0)\n    let last: f64 = touch(b, touch(b, 10))\n    return f\"{last} {b.w}\"\n"),
        "22.0 22.0"
    );
}

#[test]
fn a_closure_calls_a_function_it_captured() {
    assert_eq!(
        returns("    let f: Fn[i64, i64] = |n: i64| n * 2\n    let g: Fn[i64, i64] = |n: i64| f(n) + 1\n    return f\"{g(4)}\"\n"),
        "9"
    );
}

#[test]
fn what_is_put_into_a_list_or_a_map_is_what_it_holds() {
    for (line, expected) in [
        (
            "push(xs, \"a\")",
            "'push' was given str as the item of a Vec[i64]",
        ),
        (
            "xs.push(2.5)",
            "'push' was given a float literal as the item of a Vec[i64]",
        ),
        (
            "m.set(3, 1)",
            "'set' was given an integer literal as the key of a Map[str, i64]",
        ),
        (
            "map_set(m, \"a\", \"b\")",
            "'set' was given str as the value of a Map[str, i64]",
        ),
        ("xs.push()", "'push' takes the list to change and one item"),
    ] {
        let found = problems(&format!(
            "    let xs: Vec[i64] = []\n    let m: Map[str, i64] = {{}}\n    {line}\n    return \"\"\n"
        ));
        assert!(
            found.iter().any(|problem| problem.contains(expected)),
            "{line}: {found:?}"
        );
    }
    assert_eq!(
        returns("    let at: usize = \"a=b\".find(\"=\").unwrap()\n    let more: Vec[i64] = [3].concat([1, 2].sorted())\n    return f\"{at}{more.len}\"\n"),
        "13"
    );
}

#[test]
fn a_function_cannot_have_a_name_that_never_reaches_it() {
    let source = "fn clone(a: i64) -> i64:\n    return a * 2\n\nfn sum(a: i64) -> i64:\n    return a\n\nfn main() -> i64:\n    return clone(4) + sum(1)\n";
    let found = crate::typecheck::check(&parse_human(source).unwrap());
    let lines = found
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("function_name_taken") && lines[0].contains("'clone' is a built-in"),
        "{lines:?}"
    );
}
