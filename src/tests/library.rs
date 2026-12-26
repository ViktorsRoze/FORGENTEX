// The everyday library: numbers, text, lists, maps, `Option` and `Result`,
// `assert` and `panic`, each declared in `builtins.rs` and callable as a
// method on the value it works on.
//
// The values here were worked out by hand, not copied from a run.

use crate::interp::run_entry_json;
use crate::parser::parse_human;

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

/// Run `main`, which returns a string, and give back that string.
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

fn trap(body: &str) -> String {
    let source = format!("fn main() -> str effects [alloc]:\n{body}");
    let program = parse_human(&source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}\n{source}");
    run_entry_json(&program, "main", "{}").expect_err("main should trap")
}

#[test]
fn numbers() {
    assert_eq!(
        text("    return f\"{abs(-5)} {abs(-2.5)} {min(3, 7)} {max(3, 7)} {min(\"b\", \"a\")} {clamp(50, 0, 10)} {clamp(-3, 0, 10)} {clamp(4, 0, 10)}\"\n"),
        "5 2.5 3 7 a 10 0 4"
    );
    assert_eq!(
        text("    return f\"{sqrt(16.0)} {pow(2.0, 10.0)} {floor(2.7)} {ceil(2.1)} {round(2.5)} {round(-2.5)} {trunc(-2.7)}\"\n"),
        "4.0 1024.0 2.0 3.0 3.0 -3.0 -2.0"
    );
    // A method on a number: its type chooses the built-in.
    assert_eq!(
        text("    let n: i64 = 2\n    let x: f64 = 3.5\n    let t: bool = true\n    return f\"{n.pow(10)} {n.to_str()} {x.to_str()} {t.to_str()} {(7).to_str()}\"\n"),
        "1024 2 3.5 true 7"
    );
    assert!(trap("    return f\"{sqrt(-1.0)}\"\n").contains("math_domain"));
    assert!(trap("    let n: i64 = 3\n    return f\"{n.pow(-1)}\"\n").contains("invalid_exponent"));
    assert!(trap("    let n: i64 = 10\n    return f\"{n.pow(40)}\"\n").contains("integer_overflow"));
    assert!(trap("    return f\"{clamp(1, 5, 2)}\"\n").contains("invalid_range"));
}

#[test]
fn trigonometry_and_logarithms() {
    assert_eq!(
        text("    return f\"{sin(pi() / 6.0):.6} {cos(pi() / 3.0):.6} {tan(pi() / 4.0):.6} {sin(0.0)} {cos(0.0)}\"\n"),
        "0.500000 0.500000 1.000000 0.0 1.0"
    );
    assert_eq!(
        text("    return f\"{to_degrees(asin(1.0)):.4} {to_degrees(acos(0.5)):.4} {to_degrees(atan(1.0)):.4} {to_radians(180.0):.6}\"\n"),
        "90.0000 60.0000 45.0000 3.141593"
    );
    // The quadrant is the point's, and `y` comes first.
    assert_eq!(
        text("    return f\"{to_degrees(atan2(1.0, -1.0)):.2} {to_degrees(atan2(-1.0, -1.0)):.2}\"\n"),
        "135.00 -135.00"
    );
    assert_eq!(
        text("    return f\"{sinh(0.0)} {cosh(0.0)} {tanh(0.0)} {exp(0.0)} {exp(1.0):.5} {log(exp(2.0)):.5}\"\n"),
        "0.0 1.0 0.0 1.0 2.71828 2.00000"
    );
    assert_eq!(
        text("    return f\"{log2(8.0)} {log10(1000.0):.5} {cbrt(-27.0):.5} {hypot(3.0, 4.0)}\"\n"),
        "3.0 3.00000 -3.00000 5.0"
    );
    for (call, says) in [
        ("asin(1.5)", "asin of 1.5"),
        ("acos(-2.0)", "acos of -2"),
        ("log(0.0)", "log of 0"),
        ("log10(-1.0)", "log10 of -1"),
        ("log2(0.0)", "log2 of 0"),
    ] {
        let found = trap(&format!("    return f\"{{{call}}}\"\n"));
        assert!(
            found.contains("math_domain") && found.contains(says),
            "{found}"
        );
    }
    let hint = lines("fn main() -> f64:\n    return tg(1.0)\n");
    assert!(
        hint.iter().any(|line| line.contains("did you mean `tan`?")),
        "{hint:?}"
    );
    // A program's own function of the name is the program's.
    assert!(lines(
        "fn exp(a: i64) -> i64:\n    return a\n\nfn main() -> i64:\n    return exp(2)\n"
    )
    .is_empty());
}

#[test]
fn text_built_ins() {
    assert_eq!(
        text("    let s: str = \"Hello\"\n    return f\"{s.chars().len} {s.bytes().len} {s.reverse()} {\"ab\".repeat(3)}|{\"\".repeat(5)}|{\"7\".pad_left(3, \"0\")}|{\"7\".pad_right(3, \".\")}|{\"long\".pad_left(2, \" \")}\"\n"),
        "5 5 olleH ababab||007|7..|long"
    );
    // Lines end at `\n` or `\r\n`; a final line break adds no empty line.
    assert_eq!(
        text("    let lines: Vec[str] = \"a\\nb\\r\\nc\\n\".lines()\n    return f\"{lines.len} {lines.join(\"+\")} {\"\".lines().len}\"\n"),
        "3 a+b+c 0"
    );
    assert_eq!(
        text("    return f\"{\"  x \".trim_start()}|{\"  x \".trim_end()}|{\"\".is_empty()} {\"x\".is_empty()} {\"banana\".count(\"an\")} {\"aaaa\".count(\"aa\")}\"\n"),
        "x |  x|true false 2 2"
    );
    // Characters are not bytes.
    assert_eq!(
        text("    let s: str = \"héllo\"\n    return f\"{s.char_count()} {s.len} {s.chars()[1]} {s.reverse()}\"\n"),
        "5 6 é olléh"
    );
    assert_eq!(
        text("    return f\"{unwrap_or(\"A\".code_point(), 0)} {is_none(\"\".code_point())} {unwrap_or(str_from_code_point(233), \"?\")} {is_none(str_from_code_point(55296))} {unwrap_or(str_from_bytes(\"hi\".bytes()), \"?\")} {is_none(str_from_bytes([255]))}\"\n"),
        "65 true é true hi true"
    );
    assert!(trap("    return \"x\".pad_left(3, \"ab\")\n").contains("pads with one character"));
    assert!(trap("    return f\"{\"x\".count(\"\")}\"\n").contains("empty_pattern"));
}

#[test]
fn lists_change_in_place() {
    assert_eq!(
        text("    let xs: Vec[i64] = [5, 3, 9, 1]\n    xs.sort()\n    let sorted: str = f\"{xs[0]}{xs[1]}{xs[2]}{xs[3]}\"\n    xs.reverse()\n    xs.insert(0, 42)\n    xs.insert(xs.len, 7)\n    let removed: i64 = xs.remove(1)\n    xs.swap(0, 1)\n    xs.extend([8])\n    return f\"{sorted} {removed} {xs[0]} {xs[1]} {xs[xs.len - 1]} {xs.len}\"\n"),
        // sorted 1359; reversed 9 5 3 1; insert → 42 9 5 3 1 7; remove(1) → 9;
        // swap → 5 42 3 1 7; extend → 5 42 3 1 7 8.
        "1359 9 5 42 8 6"
    );
    // `sort_by` takes whether `a` goes before `b`, and keeps the order of
    // elements neither before the other.
    assert_eq!(
        text("    let words: Vec[str] = [\"pear\", \"fig\", \"apple\", \"kiwi\", \"plum\"]\n    words.sort_by(|a: str, b: str| a.len < b.len)\n    let by_length: str = words.join(\",\")\n    words.sort()\n    words.clear()\n    return f\"{by_length} {words.len}\"\n"),
        "fig,pear,kiwi,plum,apple 0"
    );
    assert!(
        trap("    let xs: Vec[i64] = [1]\n    xs.insert(3, 0)\n    return \"\"\n")
            .contains("index 3 out of bounds for 'xs' length 1")
    );
    assert!(
        trap("    let xs: Vec[i64] = [1]\n    return f\"{xs.remove(1)}\"\n")
            .contains("index_out_of_bounds")
    );
    assert!(
        trap("    let xs: Vec[i64] = [1, 2]\n    xs.swap(0, 2)\n    return \"\"\n")
            .contains("index_out_of_bounds")
    );
}

#[test]
fn a_change_lands_in_the_field_or_element_it_was_called_on() {
    let source = "struct Bag:\n    items: Vec[i64]\n    counts: Map[str, i64]\n\nfn main() -> str effects [alloc]:\n    let bag: Bag = Bag(items: [3, 1, 2], counts: map_new())\n    bag.items.sort()\n    bag.items.insert(0, 9)\n    bag.counts.set(\"a\", 1)\n    bag.counts.set(\"a\", 2)\n    let grid: Vec[Vec[i64]] = [[2, 1], [4, 3]]\n    grid[1].sort()\n    grid[0].reverse()\n    let picks: Vec[usize] = [1, 0]\n    grid[unwrap_or(pop(picks), 0)].push(7)\n    return f\"{bag.items[0]}{bag.items[1]}{bag.items[3]} {unwrap_or(bag.counts.get(\"a\"), 0)} {bag.counts.len} {grid[1][0]}{grid[0][0]} {grid[0].len} {picks.len}\"\n";
    let program = parse_human(source).unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let json = run_entry_json(&program, "main", "{}").unwrap();
    // The index in a receiver is evaluated once: one `pop`, and the push
    // lands in `grid[0]`.
    assert!(json.contains("\"return\": \"913 2 1 31 3 1\""), "{json}");
}

#[test]
fn lists_read() {
    assert_eq!(
        text("    let xs: Vec[i64] = [5, 42, 3, 1, 7, 8]\n    let ys: Vec[i64] = xs.concat([100]).sorted().reversed()\n    let part: Vec[i64] = ys[1 .. 3].to_vec()\n    return f\"{ys[0]} {part.len} {part[0]} {xs.len} {xs[0]} {xs.sum()} {unwrap_or(xs.max(), 0)} {unwrap_or(xs.min(), 0)} {xs.count(|x: i64| x > 5)}\"\n"),
        // The source list is untouched by `concat`, `sorted`, `reversed`.
        "100 2 42 6 5 66 42 1 3"
    );
    assert_eq!(
        text("    let xs: Vec[i64] = [5, 42, 3]\n    let none: Vec[i64] = []\n    return f\"{unwrap_or(xs.index_of(42), 99)} {is_none(xs.index_of(7))} {unwrap_or(xs.first(), 0)} {unwrap_or(xs.last(), 0)} {unwrap_or(xs.get(1), -1)} {unwrap_or(xs.get(9), -1)} {is_none(none.first())} {is_none(none.max())} {none.sum()} {none.is_empty()} {xs.is_empty()}\"\n"),
        "1 true 5 3 42 -1 true true 0 true false"
    );
    assert_eq!(
        text("    let arr: [i64; 3] = [3, 1, 2]\n    let names: Vec[str] = [\"b\", \"a\"]\n    return f\"{range(2, 6).sum()} {range(3, 3).len} {vec_of(7, 3).sum()} {vec_of(\"ab\", 2).join(\"\")} {arr.sum()} {unwrap_or(arr.max(), 0)} {unwrap_or(names.min(), \"\")} {[1.5, 2.5].sum()}\"\n"),
        "14 0 21 abab 6 3 a 4.0"
    );
    assert!(trap("    return f\"{range(0, 100000000).len}\"\n").contains("allocation_too_large"));
}

#[test]
fn maps() {
    assert_eq!(
        text("    let m: Map[str, i64] = map_new()\n    m.set(\"b\", 2)\n    m.set(\"a\", 1)\n    m.set(\"b\", 5)\n    let before: str = f\"{m.keys().join(\",\")} {m.values().sum()} {m.is_empty()} {m.get_or(\"z\", 9)} {m.get_or(\"a\", 9)}\"\n    m.clear()\n    return f\"{before} {m.len} {m.is_empty()} {m.keys().len}\"\n"),
        // Keys keep the order they were first set in.
        "b,a 6 false 9 1 0 true 0"
    );
}

#[test]
fn options_and_results() {
    let prelude = "    let some: Option[i64] = Some(3)\n    let none: Option[i64] = None\n    let ok: Result[i64, str] = Ok(4)\n    let bad: Result[i64, str] = Err(\"no\")\n";
    assert_eq!(
        text(&format!("{prelude}    return f\"{{some.unwrap()}} {{some.expect(\"has one\")}} {{unwrap_or(some.map(|x: i64| x * 2), 0)}} {{is_none(none.map(|x: i64| x * 2))}} {{ok.unwrap()}} {{ok.expect(\"is ok\")}} {{unwrap_or(ok.map(|x: i64| x + 1), 0)}} {{is_err(bad.map(|x: i64| x + 1))}} {{is_ok(ok.map_err(|e: str| e + \"!\"))}} {{unwrap_or(ok.ok(), 0)}} {{is_none(bad.ok())}}\"\n")),
        "3 3 6 true 4 4 5 true true 4 true"
    );
    // A local named like a method does not take the method's place.
    assert_eq!(
        text("    let xs: Vec[i64] = [4, 5]\n    let first: Option[i64] = xs.first()\n    let ok: Result[i64, str] = Ok(1)\n    return f\"{unwrap_or(first, 0)} {unwrap_or(xs.first(), 0)} {unwrap_or(ok.ok(), 0)}\"\n"),
        "4 4 1"
    );
    let unwrap_none = trap(&format!("{prelude}    return f\"{{none.unwrap()}}\"\n"));
    assert!(
        unwrap_none.contains("unwrap_failed: unwrap on None"),
        "{unwrap_none}"
    );
    let unwrap_err = trap(&format!("{prelude}    return f\"{{bad.unwrap()}}\"\n"));
    assert!(unwrap_err.contains("unwrap on Err(\"no\")"), "{unwrap_err}");
    let expected = trap(&format!(
        "{prelude}    return f\"{{none.expect(\"a number was required\")}}\"\n"
    ));
    assert!(
        expected.contains("expect_failed: a number was required"),
        "{expected}"
    );
    let mapped = text(&format!("{prelude}    let again: Result[i64, str] = bad.map_err(|e: str| e + \"!\")\n    return unwrap_or(again.map(|x: i64| \"ok\"), \"failed\")\n"));
    assert_eq!(mapped, "failed");
}

#[test]
fn assert_and_panic_stop_the_program_with_their_message() {
    assert_eq!(
        text("    assert(1 < 2, \"order\")\n    return \"went on\"\n"),
        "went on"
    );
    let failed = trap("    assert(2 < 1, \"two is not below one\")\n    return \"\"\n");
    assert!(
        failed.contains("assertion_failed: two is not below one"),
        "{failed}"
    );
    let stopped = trap("    panic(f\"cannot go on: {42}\")\n    return \"\"\n");
    assert!(stopped.contains("panic: cannot go on: 42"), "{stopped}");
}

#[test]
fn a_built_in_that_changes_its_receiver_needs_a_place_it_may_change() {
    assert_eq!(
        lines("struct Row:\n    tags: Vec[str]\n\nfn make() -> Vec[i64] effects [alloc]:\n    return [1]\n\nfn bad(shared: &[i64], rows: &[Row], n: i32) -> void effects [alloc]:\n    shared.sort()\n    shared.insert(0, 1)\n    make().sort()\n    rows[0].tags.sort()\n    push(shared, 1)\n    push(rows[0].tags, \"x\")\n    push(n, 1)\n    n.clear()\n"),
        vec![
            "immutable_write @function.bad: 'sort' changes `shared`, which is &[i64], lent for reading",
            "immutable_write @function.bad: 'insert' changes `shared`, which is &[i64], lent for reading",
            "changed_argument_not_a_place @function.bad: 'sort' changes `make()` in place, so it needs a variable, a field, or an element; bind the value with `let` first",
            "immutable_write @function.bad: cannot store into `rows[0].tags`: `rows` is &[Row], which this code may not change; indexed writes require a Vec, mutable slice, or mutable pointer target",
            "immutable_write @function.bad: 'push' changes `shared`, which is &[i64], lent for reading",
            "immutable_write @function.bad: cannot store into `rows[0].tags`: `rows` is &[Row], which this code may not change; indexed writes require a Vec, mutable slice, or mutable pointer target",
            "argument_type_mismatch @function.bad: 'push' changes a Vec in place, and `n` is i32",
            "unknown_function @function.bad: unknown function 'clear', called as a method",
        ]
    );
    // An owned list, a mutable slice, and a fixed array may each be sorted in
    // place; reading built-ins take any of them and a shared slice.
    assert_eq!(
        lines("fn fine(owned: Vec[i64], slice: &mut [i64], shared: &[i64]) -> i64 effects [alloc]:\n    let arr: [i64; 3] = [3, 1, 2]\n    owned.sort()\n    slice.sort()\n    slice.reverse()\n    arr.sort()\n    owned.extend(shared)\n    owned.extend(arr)\n    return owned.sum() + slice.sum() + shared.sum() + arr.sum()\n"),
        Vec::<String>::new()
    );
}

#[test]
fn a_built_in_is_checked_and_named_as_it_was_written() {
    assert_eq!(
        lines("struct P:\n    x: i64\n\nfn bad(names: Vec[str], ps: Vec[P]) -> void effects [alloc]:\n    let a: str = names.sum()\n    let b: i64 = names.max()\n    names.insert(0)\n    names.sort_by(|a: i64, b: i64| a < b)\n    ps.sort()\n    let c: i64 = abs(\"x\")\n    let d: str = str(5)\n"),
        vec![
            "trait_bound_not_satisfied @function.bad: 'sum' takes an integer or a float, not str (expected Num)",
            "type_mismatch @function.bad: let binding 'b' has incompatible type (expected i64, found Option[str])",
            "call_arity @function.bad: 'insert' takes 2 argument(s) after its receiver, not 1",
            "argument_type_mismatch @function.bad: 'sort_by' argument 'before' has wrong type (expected Fn[str,str,bool], found Fn[i64,i64,bool])",
            "trait_bound_not_satisfied @function.bad: 'sort' takes an integer, a float, or a string, not P (expected Ord)",
            "trait_bound_not_satisfied @function.bad: 'abs' takes an integer or a float, not str (expected Num)",
            "type_mismatch @function.bad: let binding 'c' has incompatible type (expected i64, found str)",
            "invalid_cast @function.bad: a cast does not make text; write the value's `.to_str()` or a format string, f\"{value}\" (expected str, found $int)",
        ]
    );
}

#[test]
fn an_unknown_name_says_what_was_meant() {
    assert_eq!(
        lines("struct Point:\n    x: i64\n    label: str\n\nfn total(xs: &[i64]) -> i64:\n    return 0\n\nfn bad(names: Vec[str], m: Map[str, i64], p: Point) -> void effects [alloc]:\n    let a: usize = names.length()\n    names.append(\"x\")\n    let b: str = \"abc\".upper()\n    let c: bool = names.includes(\"x\")\n    let d: f64 = sqroot(4.0)\n    let e: usize = names.size\n    m.put(\"k\", 1)\n    let f: i64 = p.lable\n    let g: i64 = totl([1])\n    let h: usize = len(names)\n    let i: Vec[str] = names.revrsed()\n    let j: str = names.frobnicate()\n    let k: usize = names.count\n"),
        vec![
            "unknown_function @function.bad: unknown function 'length', called as a method; did you mean `.len`, a property read without parentheses?",
            "unknown_function @function.bad: unknown function 'append', called as a method; did you mean `push`?",
            "unknown_function @function.bad: unknown function 'upper', called as a method; did you mean `to_upper`?",
            "unknown_function @function.bad: unknown function 'includes', called as a method; did you mean `contains`?",
            "unknown_function @function.bad: unknown function 'sqroot'; did you mean `sqrt`?",
            "field_access_type @function.bad: type 'Vec[str]' has no field 'size'; did you mean `.len`, a property read without parentheses?",
            "unknown_function @function.bad: unknown function 'put', called as a method; did you mean `set`?",
            "unknown_field @function.bad: struct 'Point' has no field 'lable'; did you mean `label`?",
            "unknown_function @function.bad: unknown function 'totl'; did you mean `total`?",
            "unknown_function @function.bad: unknown function 'len'; did you mean `.len`, a property read without parentheses?",
            "unknown_function @function.bad: unknown function 'revrsed', called as a method; did you mean `reversed`?",
            // Nothing is near: nothing is suggested.
            "unknown_function @function.bad: unknown function 'frobnicate', called as a method",
            // A method read as a field.
            "field_access_type @function.bad: type 'Vec[str]' has no field 'count'; `count` is a method, called as `.count(...)`",
        ]
    );
}

#[test]
fn a_built_in_carries_its_effects_through_a_method_chain() {
    assert_eq!(
        lines("fn parts(line: str) -> usize:\n    return line.split(\",\").sorted().len\n\nfn letters(line: str) -> usize:\n    return line.trim().chars().len\n\nfn fine(line: str) -> usize effects [alloc]:\n    return line.split(\",\").sorted().reversed().len\n"),
        vec![
            "undeclared_effect @function.parts: effect 'alloc' is inferred but not declared",
            "undeclared_effect @function.letters: effect 'alloc' is inferred but not declared",
        ]
    );
}

#[test]
fn every_everyday_built_in_typed_by_hand_is_one_the_checker_knows() {
    for name in crate::builtins::HAND_TYPED {
        assert!(
            crate::typecheck::is_builtin_call(name),
            "{name} is listed as typed by hand, but the checker does not know it"
        );
        assert!(
            crate::builtins::lookup(name).is_none(),
            "{name} is both typed by hand and declared in the table"
        );
    }
}

#[test]
fn what_a_map_or_list_gives_back_can_be_matched_where_it_is_asked_for() {
    assert_eq!(
        text("    let m: Map[str, Vec[i64]] = {\"a\": [1, 2]}\n    let out: str = \"\"\n    if let Some(xs) = m.get(\"a\"):\n        out = f\"{xs.len}\"\n    match m.remove(\"a\"):\n        case Some(xs):\n            out = f\"{out} {xs[1]}\"\n        case None:\n            out = \"none\"\n    match m.get(\"a\"):\n        case Some(xs):\n            out = \"still\"\n        case None:\n            out = f\"{out} {m.has(\"a\")}\"\n    return out\n"),
        "2 2 false"
    );
    // The key is checked too, as any argument is.
    let wrong =
        lines("fn main() -> bool:\n    let m: Map[str, i64] = {\"a\": 1}\n    return m.has(1)\n");
    assert!(
        wrong
            .iter()
            .any(|line| line.starts_with("argument_type_mismatch")),
        "{wrong:?}"
    );
}

#[test]
fn a_call_to_nothing_is_refused_whatever_it_is_called() {
    // Names like these once passed the checker and trapped in the run.
    for name in [
        "net_recv",
        "network_read",
        "tcp_read",
        "io_read",
        "file_read",
        "crypto_sign",
        "crypto_anything",
        "alloc_buffer",
        "alloc_x",
        "realloc",
        "free",
        "network_z",
    ] {
        let found = lines(&format!("fn main() -> void:\n    {name}(1)\n"));
        assert!(
            found
                .iter()
                .any(|line| line.starts_with("unknown_function")),
            "{name}: {found:?}"
        );
    }
    let found = lines("fn main() -> void:\n    simd_nope(1)\n");
    assert!(!found.is_empty());
}
