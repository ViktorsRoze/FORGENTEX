//! Tuples, generic structs, and enum variants that hold several values.

use std::path::Path;

use crate::format::{format_agent, format_human};
use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_file_detailed, parse_human};
use crate::typecheck::check;

fn codes(source: &str) -> Vec<String> {
    let program = parse_human(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    check(&program)
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect()
}

fn messages(source: &str) -> String {
    let program = parse_human(source).unwrap();
    check(&program)
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The program checks, prints back as written through both views, and
/// returns this from `main`.
fn runs(source: &str) -> i64 {
    let program = parse_human(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    let found = check(&program);
    assert!(found.is_empty(), "{found:?}\n{source}");
    assert_eq!(format_human(&program), source);
    let dense = format_agent(&program);
    let back = parse_agent(&dense).unwrap_or_else(|err| panic!("{err}\n{dense}"));
    assert_eq!(format_human(&back), source, "through\n{dense}");
    let json = run_entry_json(&back, "main", "{}").unwrap_or_else(|err| panic!("{err}\n{source}"));
    let result = json.split("\"return\": ").nth(1).expect("a result");
    let digits = result.find(|ch: char| !ch.is_ascii_digit() && ch != '-');
    result[..digits.unwrap_or(result.len())].parse().unwrap()
}

#[test]
fn a_tuple_is_made_read_and_taken_apart() {
    let source = "\
fn low_high(xs: &[i64]) -> (i64, i64):
    return (xs.min().unwrap(), xs.max().unwrap())


fn main() -> i64 effects [alloc]:
    let (low, high): (i64, i64) = low_high([3, 1, 2])
    let nested: ((i64, bool), str) = ((10, true), \"x\")
    let (_, name): ((i64, bool), str) = nested
    return low + high + nested.0.0 + i64(name.len)
";
    assert_eq!(runs(source), 15);
}

#[test]
fn loops_and_patterns_take_tuples_apart() {
    let source = "\
fn main() -> i64 effects [alloc]:
    let total: i64 = 0
    let pairs: Vec[(str, i64)] = [\"a\", \"b\"].zip([1, 2])
    for (name, count) in pairs:
        total += count + i64(name.len)
    for i, (_, count) in {\"x\": 10, \"y\": 20}.entries():
        total += count * i64(i)
    let found: Option[(i64, i64)] = Some((100, 200))
    if let Some((left, right)) = found:
        total += left + right
    return total
";
    assert_eq!(runs(source), 325);
}

#[test]
fn a_variant_holds_several_values() {
    let source = "\
enum Shape:
    Dot
    Circle(i64)
    Rect(i64, i64)


fn area(shape: Shape) -> i64:
    match shape:
        case Shape::Dot:
            return 0
        case Shape::Circle(r):
            return 3 * r * r
        case Shape::Rect(w, h):
            return w * h
    return 0


fn main() -> i64 effects [alloc]:
    let both: (i64, i64) = (4, 5)
    return area(Shape::Rect(2, 3)) + area(Shape::Rect(both)) + area(Shape::Circle(1))
";
    assert_eq!(runs(source), 29);
    let wrong = |call: &str| {
        messages(&format!(
            "enum Shape:\n    Rect(i64, i64)\n\nfn f() -> Shape:\n    return {call}\n"
        ))
    };
    assert_eq!(
        wrong("Shape::Rect(1, 2, 3)"),
        "variant 'Rect' holds 2 values, (i64, i64), not 3"
    );
    assert_eq!(
        wrong("Shape::Rect(1, \"a\")"),
        "variant 'Rect' value 2 has wrong type"
    );
}

#[test]
fn a_generic_struct_is_filled_in_where_it_is_used() {
    let source = "\
struct Pair[A, B]:
    first: A
    second: B


struct Stack[T]:
    items: Vec[T]


fn swap[A, B](pair: Pair[A, B]) -> Pair[B, A]:
    return Pair(pair.second, pair.first)


fn put[T](stack: &mut Stack[T], item: T) -> void effects [alloc]:
    stack.items.push(item)


fn main() -> i64 effects [alloc]:
    let swapped: Pair[str, i64] = swap(Pair(7, \"seven\"))
    let stack: Stack[Pair[i64, i64]] = Stack([])
    stack.put(Pair(1, 2))
    put(stack, Pair(3, 4))
    return swapped.second + stack.items[1].second + i64(swapped.first.len)
";
    assert_eq!(runs(source), 16);
}

#[test]
fn a_struct_is_given_the_types_it_takes() {
    let head = "struct Pair[A, B]:\n    first: A\n    second: B\n\nstruct One:\n    n: i64\n\n";
    for (written, says) in [
        ("Pair", "'p' needs the types 'Pair[A, B]' is filled in with"),
        (
            "Vec[Pair[i64]]",
            "'p' gives 'Pair[A, B]' 1 type(s), and it takes 2",
        ),
        ("One[i64]", "'p' fills in 'One', which takes no types"),
    ] {
        let source = format!("{head}fn f(p: {written}) -> i64:\n    return 1\n");
        assert_eq!(messages(&source), says);
        assert_eq!(codes(&source), ["struct_type_arguments"]);
    }
    let bounded = parse_human("struct Box2[T: Ord]:\n    value: T\n").unwrap_err();
    assert!(
        bounded.contains("a struct takes any type, and the functions that need `Ord` ask for it"),
        "{bounded}"
    );
}

#[test]
fn a_part_has_the_type_its_place_gives_it() {
    let in_f = |line: &str| {
        codes(&format!(
            "struct Pair[A, B]:\n    first: A\n    second: B\n\nfn f() -> void:\n    {line}\n"
        ))
    };
    let out_of_range = ["integer_literal_out_of_range"];
    assert_eq!(in_f("let a: (i8, i64) = (200, 1)"), out_of_range);
    assert_eq!(in_f("let a: Pair[i8, i64] = Pair(1, 2)"), [""; 0]);
    assert_eq!(in_f("let a: Pair[i8, i64] = Pair(200, 1)"), out_of_range);
    assert_eq!(in_f("let a: Option[i8] = Some(200)"), out_of_range);
    assert_eq!(
        in_f("let a: Option[(i64, i8)] = Some((1, 200))"),
        out_of_range
    );
    assert_eq!(in_f("let a: (i64, str) = (1, 2)"), ["type_mismatch"]);
    // A part's arithmetic is checked at its width.
    let program = parse_human(
        "fn main() -> i64:\n    let big: i8 = 127\n    let t: (i8, i8) = (big, 1)\n    let sum: i8 = t.0 + t.1\n    return i64(sum)\n",
    )
    .unwrap();
    let error = run_entry_json(&program, "main", "{}").unwrap_err();
    assert!(error.contains("integer_overflow"), "{error}");
}

#[test]
fn a_tuple_moves_when_a_part_does_and_is_copied_otherwise() {
    let twice = |ty: &str| {
        codes(&format!(
            "@copy\nstruct Point:\n    x: i64\n\n@copy\nstruct Pair[A]:\n    a: A\n\nfn f(p: {ty}) -> void:\n    let first: {ty} = p\n    let second: {ty} = p\n"
        ))
    };
    for copied in ["(i64, str)", "(Point, (bool, i8))", "Pair[Point]"] {
        assert_eq!(twice(copied), [""; 0], "{copied}");
    }
    for moved in [
        "(Vec[i64], i64)",
        "Pair[Vec[i64]]",
        "(i64, (str, Vec[i64]))",
    ] {
        assert_eq!(twice(moved), ["use_after_move"], "{moved}");
    }
    let taken = "fn f(p: (Vec[i64], i64)) -> i64:\n    let (xs, n): (Vec[i64], i64) = p\n    return n + p.1 + i64(p.0.len)\n";
    let said = messages(taken);
    assert!(said.contains("used after it was moved"), "{said}");
    assert!(!said.contains('$'), "{said}");
}

#[test]
fn a_tuple_binding_names_every_part() {
    let refused = |line: &str| {
        parse_human(&format!(
            "fn f(p: (i64, i64)) -> i64:\n    {line}\n    return 1\n"
        ))
        .unwrap_err()
    };
    assert!(refused("let (a, a): (i64, i64) = p").contains("binds `a` twice"));
    assert!(refused("let (a): (i64, i64) = p").contains("two names or more"));
    assert!(refused("let (a, (b, c)): (i64, i64) = p").contains("two names or more"));
    assert!(refused("let x: i64 = (1,)").contains("a tuple has two parts or more"));
    assert!(refused("for (a, b) in 0 .. 3:\n        return 1").contains("binds one name"));
    let short = "fn f(p: (i64, i64)) -> i64:\n    let (a, b, c): (i64, i64) = p\n    return a\n";
    assert_eq!(codes(short), ["tuple_binding_arity"]);
    assert_eq!(
        messages(short),
        "`(a, b, c)` binds 3 parts, and (i64, i64) has 2"
    );
    let read = "fn f(p: (i64, i64)) -> i64:\n    return p.2\n";
    assert_eq!(
        messages(read),
        "(i64, i64) has the parts `.0` to `.1`, not `.2`"
    );
}

#[test]
fn a_tuple_holds_values_and_not_references() {
    let lent = "fn f(xs: &[i64]) -> i64:\n    let p: i64 = (xs, 1).1\n    return p\n";
    assert_eq!(codes(lent), ["reference_not_a_parameter"]);
}

#[test]
fn tuples_and_generic_structs_are_json() {
    let source = "\
struct Page[T]:
    items: Vec[T]
    next: Option[i64]


fn main() -> i64 effects [alloc]:
    let page: Page[(str, i64)] = from_json[Page[(str, i64)]](\"{\\\"items\\\": [[\\\"a\\\", 5]]}\").unwrap()
    require to_json(page) == \"{\\\"items\\\":[[\\\"a\\\",5]],\\\"next\\\":null}\"
    match from_json[(i64, i64)](\"[1]\"):
        case Ok:
            return 0
        case Err(why):
            require why.contains(\"expected 2 items, found 1\")
    return page.items[0].1
";
    assert_eq!(runs(source), 5);
}

#[test]
fn an_elided_file_leaves_out_a_tuples_types_too() {
    let source = "\
@elide(let_types)

fn two() -> (i64, str):
    return (1, \"a\")


fn main() -> i64:
    let (n, name) = two()
    return n + i64(name.len)
";
    assert_eq!(runs(source), 2);
    let explicit = crate::elide::explicit(&parse_human(source).unwrap());
    assert!(format_human(&explicit).contains("let (n, name): (i64, str) = two()"));
}

#[test]
fn a_part_of_a_binding_is_on_the_bindings_line() {
    let human = "\
fn f(p: (i64, i64)) -> i64:
    let (a, b): (i64, i64) = p
    if a > b:
        return 1
    else:
        return 2
    match a:
        case 0:
            return 3
        case _:
            return 4
    return b
";
    let dense = format_agent(&parse_human(human).unwrap());
    let line = |path: &str, source: &str, node: &str| {
        let parsed = parse_file_detailed(Path::new(path), source);
        let found = parsed.source_map.nodes.iter().find(|n| n.node == node);
        let line = found.unwrap_or_else(|| panic!("{node}")).span.start_line;
        source.lines().nth(line - 1).unwrap().trim().to_string()
    };
    for (node, says, dense_says) in [
        (
            "stmt.0",
            "let (a, b): (i64, i64) = p",
            "LET (a, b): (i64,i64) = p",
        ),
        (
            "stmt.2",
            "let (a, b): (i64, i64) = p",
            "LET (a, b): (i64,i64) = p",
        ),
        ("stmt.3", "if a > b:", "IF a > b {"),
        ("stmt.3.then.0", "return 1", "R 1"),
        ("stmt.3.else.0", "return 2", "R 2"),
        ("stmt.4", "match a:", "MT a {"),
        ("stmt.4.arm.1.0", "return 4", "R 4"),
        ("stmt.5", "return b", "R b"),
    ] {
        let node = format!("@function.f.{node}");
        assert_eq!(line("f.fgx", human, &node), says, "{node}");
        assert_eq!(line("f.fgai", &dense, &node), dense_says, "{node}");
    }
}

#[test]
fn what_a_case_binds_is_fresh_each_time_round_a_loop() {
    let head =
        "struct Item:\n    names: Vec[str]\n\nenum Held:\n    One(Item)\n    Two(Item, i64)\n\n";
    let fresh = "fn keep(items: Vec[Held]) -> i64 effects [alloc]:\n    let found: Vec[Item] = []\n    for item in items:\n        match item:\n            case Held::One(one):\n                found.push(one)\n            case Held::Two(one, _):\n                found.push(one)\n    let total: i64 = 0\n    for one in found:\n        total += i64(one.names.len)\n    return total\n";
    assert_eq!(codes(&format!("{head}{fresh}")), [""; 0]);
    let twice = "fn twice(item: Option[Item]) -> i64 effects [alloc]:\n    let found: Vec[Item] = []\n    if let Some(one) = item:\n        found.push(one)\n        found.push(one)\n    return i64(found.len)\n";
    assert_eq!(codes(&format!("{head}{twice}")), ["use_after_move"]);
}

#[test]
fn a_list_named_as_a_typed_call_is_still_a_list() {
    assert_eq!(
        codes("fn best(ask: Vec[i64], i: usize) -> i64:\n    return ask[i] + ask[0]\n"),
        [""; 0]
    );
}
