// Places and operators: assignment to any field or element, compound
// assignment, `&&` and `||` that stop early, text joined and ordered with
// operators, `^`, number literals in other bases, and `\u{…}` escapes.
//
// These are the pieces an everyday program reaches for first. Before them,
// `counter.count = counter.count + 1` checked and then trapped, and the guard
// `i < xs.len && xs[i] > 0` indexed out of bounds.

use crate::format::{format_agent, format_human};
use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

fn run(source: &str, entry: &str) -> String {
    let program = parse_human(source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    run_entry_json(&program, entry, "{}").expect("entry should run")
}

fn returns(source: &str, entry: &str, value: &str) {
    let json = run(source, entry);
    assert!(json.contains(&format!("\"return\": {value}")), "{json}");
}

const PLACES: &str = "\
struct Counter:
    count: i64
    name: str

struct Bag:
    items: Vec[i64]
    owner: Counter

fn fields() -> str:
    let c: Counter = Counter(count: 0, name: \"x\")
    c.count = c.count + 1
    c.count += 10
    c.name += \"!\"
    return f\"{c.count} {c.name}\"

fn nested() -> i64 effects [alloc]:
    let bag: Bag = Bag(items: [], owner: Counter(count: 5, name: \"o\"))
    bag.items.push(3)
    push(bag.items, 4)
    bag.items[0] = 30
    bag.items[1] *= 5
    bag.owner.count -= 1
    let grid: Vec[Vec[i64]] = [[1, 2], [3, 4]]
    grid[0][1] = 9
    grid[1][0] += 100
    grid[1].push(7)
    let last: i64 = unwrap_or(pop(grid[1]), 0)
    return bag.items[0] + bag.items[1] + bag.owner.count + grid[0][1] + grid[1][0] + last + i64(grid[1].len)

fn once() -> i64 effects [alloc]:
    let hist: Vec[i64] = [0, 0, 0]
    let order: Vec[i64] = [2, 0, 2]
    hist[usize(unwrap_or(pop(order), 0))] += 5
    hist[usize(unwrap_or(pop(order), 0))] += 7
    return hist[0] * 100 + hist[2] * 10 + i64(order.len)

fn bits() -> i64:
    let flags: i64 = 0xF0
    flags |= 0b1111
    flags ^= 0x0F
    flags <<= 1
    flags >>= 2
    flags %= 100
    flags /= 2
    return flags ^ 3
";

#[test]
fn a_value_is_stored_in_any_field_or_element() {
    returns(PLACES, "fields", "\"11 x!\"");
    // 30 + 20 + 4 + 9 + 103 + 7 + 2
    returns(PLACES, "nested", "175");
}

#[test]
fn a_compound_assignment_evaluates_its_target_once() {
    // Each `pop` in a target runs once: two pops leave one element, and each
    // bucket was added to once.
    returns(PLACES, "once", "751");
    // 0xF0 | 0b1111 = 255; ^ 15 = 240; << 1 = 480; >> 2 = 120; % 100 = 20;
    // / 2 = 10; ^ 3 = 9.
    returns(PLACES, "bits", "9");
    // The arithmetic is checked at the target's width, as `x = x + 1` is.
    let program =
        parse_human("fn narrow() -> i32:\n    let x: i32 = 2147483647\n    x += 1\n    return x\n")
            .unwrap();
    let error = run_entry_json(&program, "narrow", "{}").unwrap_err();
    assert!(error.contains("does not fit i32"), "{error}");
}

#[test]
fn a_compound_assignment_is_written_back_as_it_was_written() {
    let program = parse_human(PLACES).unwrap();
    let human = format_human(&program);
    assert!(
        human.contains("    c.count = c.count + 1\n    c.count += 10\n"),
        "{human}"
    );
    assert!(
        human.contains("    flags <<= 1\n    flags >>= 2\n"),
        "{human}"
    );
    let agent = format_agent(&program);
    assert!(
        agent.contains("  SET c.count = c.count + 1\n  SET c.count += 10\n"),
        "{agent}"
    );
    // Both views carry the same program, and it is not the plain assignment.
    assert!(parse_human(&human).unwrap().canonical_eq(&program));
    assert!(parse_agent(&agent).unwrap().canonical_eq(&program));
    let plain =
        parse_human("fn f() -> i64:\n    let x: i64 = 1\n    x = x + 1\n    return x\n").unwrap();
    let compound =
        parse_human("fn f() -> i64:\n    let x: i64 = 1\n    x += 1\n    return x\n").unwrap();
    assert!(!plain.canonical_eq(&compound));
    // A program without one has the canonical form it always had.
    assert!(!plain.to_canonical_json().contains("compound"));
    assert!(compound.to_canonical_json().contains("\"compound\": true"));
}

#[test]
fn nothing_is_stored_through_a_shared_borrow_however_deep() {
    assert_eq!(
        lines("struct Report:\n    severity: i64\n    tags: Vec[str]\n\nfn shared(rs: &[Report], xs: &[i64]) -> void:\n    rs[0].severity = 5\n    rs[0].tags[0] = \"x\"\n    xs[0] += 1\n    xs.len = 3\n"),
        vec![
            "immutable_write @function.shared: cannot store into `rs[0].severity`: `rs` is &[Report], which this code may not change; indexed writes require a Vec, mutable slice, or mutable pointer target",
            "immutable_write @function.shared: cannot store into `rs[0].tags[0]`: `rs` is &[Report], which this code may not change; indexed writes require a Vec, mutable slice, or mutable pointer target",
            "immutable_write @function.shared: indexed writes require a Vec, mutable slice, or mutable pointer target",
            "invalid_lvalue @function.shared: `xs.len` is the length of &[i64], which changes only as elements are added or removed",
        ]
    );
    // An owned list and a mutable slice may be changed, at any depth.
    assert_eq!(
        lines("struct Report:\n    severity: i64\n    tags: Vec[str]\n\nfn owned(rs: Vec[Report], ms: &mut [Report]) -> i64:\n    rs[0].severity = 5\n    rs[0].tags[0] = \"x\"\n    ms[1].severity += 2\n    return rs[0].severity\n"),
        Vec::<String>::new()
    );
}

#[test]
fn logical_operators_stop_as_soon_as_the_answer_is_known() {
    let source = "fn guarded(i: usize) -> bool effects [alloc]:\n    let xs: Vec[i64] = [1, 2]\n    return i < xs.len && xs[i] > 0\n\nfn either(n: i64) -> bool:\n    return n == 0 || 10 / n > 1\n\nfn both(n: i64) -> bool:\n    return n != 0 && 10 / n > 1\n";
    let program = parse_human(source).unwrap();
    assert!(crate::typecheck::check(&program).is_empty());
    let call = |entry: &str, args: &str| run_entry_json(&program, entry, args).unwrap();
    // The index is only reached in range; the division only with a divisor.
    assert!(call("guarded", "{\"args\": {\"i\": 5}}").contains("\"return\": false"));
    assert!(call("guarded", "{\"args\": {\"i\": 1}}").contains("\"return\": true"));
    assert!(call("either", "{\"args\": {\"n\": 0}}").contains("\"return\": true"));
    assert!(call("both", "{\"args\": {\"n\": 0}}").contains("\"return\": false"));
    assert!(call("both", "{\"args\": {\"n\": 4}}").contains("\"return\": true"));
}

#[test]
fn text_joins_with_plus_and_orders_by_code_point() {
    returns(
        "fn join(a: str, b: str) -> str:\n    let out: str = a + \", \" + b\n    out += \"!\"\n    return out\n\nfn main() -> str:\n    return join(\"hi\", \"there\")\n",
        "main",
        "\"hi, there!\"",
    );
    returns(
        "fn main() -> bool:\n    return \"b\" < \"c\" && \"abc\" <= \"abd\" && \"b\" >= \"b\" && !(\"B\" > \"a\") && \"é\" > \"z\"\n",
        "main",
        "true",
    );
    // `+` does not convert: the message says what to write instead.
    assert_eq!(
        lines("fn label(n: i64) -> str:\n    return \"count: \" + n\n"),
        vec![
            "arithmetic_type_mismatch @function.label: `+` joins two strings or adds two numbers, and does not convert; put a number in text with a format string, f\"{a}{b}\" (expected str, found i64)",
        ]
    );
    assert_eq!(
        lines("fn odd(a: str) -> bool:\n    return a < 1\n"),
        vec![
            "comparison_type_mismatch @function.odd: an ordered comparison takes two numbers of compatible types, or two strings (expected str, found $int)",
        ]
    );
}

#[test]
fn numbers_are_written_in_other_bases_with_separators_and_exponents() {
    returns(
        "fn main() -> i64:\n    return 0xFF + 0b1010 + 0o17 + 1_000_000 + 0xff_ff\n",
        "main",
        // 255 + 10 + 15 + 1000000 + 65535
        "1065815",
    );
    returns(
        "fn main() -> f64:\n    return 1.5e3 + 2e-1 + 1_0.2_5\n",
        "main",
        "1510.45",
    );
    // A range written without spaces is still a range, and a `.` before a
    // name is a method call or a field, not a fraction.
    returns(
        "fn main() -> i64:\n    let total: i64 = 0\n    for i in 0..4:\n        total += i64(i)\n    return total + i64(\"abc\".len)\n",
        "main",
        "9",
    );
    for bad in ["0x", "0b12", "0xFFFFFFFFFFFFFFFFF", "99999999999999999999"] {
        let source = format!("fn main() -> i64:\n    return {bad}\n");
        assert!(parse_human(&source).is_err(), "{bad} should not parse");
    }
}

#[test]
fn a_string_escapes_any_character_by_its_code_point() {
    let source = "fn main() -> str:\n    return \"\\u{48}\\u{49} \\u{1F600} tab\\there nul\\0 esc\\u{1b}\" + f\"\\u{41}{1}\\u{7b}\"\n";
    let program = parse_human(source).unwrap();
    let json = run_entry_json(&program, "main", "{}").unwrap();
    assert!(
        json.contains("HI 😀 tab\\there nul\\u0000 esc\\u001bA1{"),
        "{json}"
    );
    // Printable characters are written as themselves; control characters stay
    // escaped, so a literal never holds an invisible character.
    let human = format_human(&program);
    assert!(
        human.contains("\"HI 😀 tab\\there nul\\0 esc\\u{1b}\" + f\"A{1}{{\""),
        "{human}"
    );
    assert!(parse_human(&human).unwrap().canonical_eq(&program));
    let bad = parse_human("fn main() -> str:\n    return \"\\q\"\n").unwrap_err();
    assert!(bad.contains("the escapes are"), "{bad}");
    let surrogate = parse_human("fn main() -> str:\n    return \"\\u{D800}\"\n").unwrap_err();
    assert!(surrogate.contains("invalid unicode escape"), "{surrogate}");
}

#[test]
fn an_option_or_result_is_typed_by_what_it_holds() {
    assert_eq!(
        lines("fn wrong(flag: bool) -> Result[i64, str]:\n    if flag:\n        return Ok(\"text\")\n    return Err(5)\n\nfn maybe() -> Option[i64]:\n    return Some(\"x\")\n\nfn extra() -> Option[i64]:\n    return None(1)\n"),
        vec![
            "return_type_mismatch @function.wrong: return expression does not match function return type (expected Result[i64,str], found Result[str,unknown])",
            "return_type_mismatch @function.wrong: return expression does not match function return type (expected Result[i64,str], found Result[unknown,$int])",
            "return_type_mismatch @function.maybe: return expression does not match function return type (expected Option[i64], found Option[str])",
            "call_arity @function.extra: 'None' takes no arguments",
        ]
    );
    // What a constructor leaves unsaid comes from its context: a `None`
    // beside a `Some`, an untyped payload beside a typed fallback, `Ok()` for
    // a void success.
    assert_eq!(
        lines("fn pick(flag: bool, fallback: u8) -> u8 effects [alloc]:\n    let a: Option[u8] = Some(1) if flag else None\n    let both: Vec[Option[i64]] = [Some(1), None]\n    let r: Result[void, str] = Ok()\n    let e: Result[i64, str] = Err(\"no\")\n    return unwrap_or(Some(7), fallback) + unwrap_or(a, 0)\n"),
        Vec::<String>::new()
    );
}

#[test]
fn native_code_gets_a_compound_assignment_and_refuses_text_operators() {
    let build = |name: &str, body: &str| {
        let dir =
            std::env::temp_dir().join(format!("forgentex_{}_places_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Forgentex.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nroot = \"src\"\n"),
        )
        .unwrap();
        std::fs::write(dir.join("src/main.fgx"), body).unwrap();
        let out = dir.join("out-c");
        let result = crate::c_backend::build_c_project(&dir, &out)
            .map(|_| std::fs::read_to_string(out.join(format!("{name}.c"))).unwrap_or_default());
        let _ = std::fs::remove_dir_all(&dir);
        result
    };
    // The same checked arithmetic `sum = sum + x` gets.
    let c = build(
        "compound",
        "export fn total(xs: &[i64]) -> i64:\n    let sum: i64 = 0\n    for i in 0 .. xs.len:\n        sum += xs[i]\n        sum ^= 1\n    return sum\n",
    )
    .unwrap();
    assert!(c.contains("sum = fgx_checked_i64_add(sum, "), "{c}");
    assert!(c.contains("sum = (sum ^ 1);"), "{c}");
    // Lowered as arithmetic, these would mean something else.
    let ordered = build(
        "ordered",
        "export fn before(a: str, b: str) -> bool:\n    return a < b\n",
    )
    .unwrap_err();
    assert!(ordered.contains("op:text_operator"), "{ordered}");
    // `t op= v` is `t = t op v` natively, which evaluates `t` twice.
    let twice = build(
        "twice",
        "fn slot(n: i64) -> usize:\n    return usize(n)\n\nexport fn bump(xs: &mut [i64]) -> void:\n    xs[slot(0)] += 1\n",
    )
    .unwrap_err();
    assert!(twice.contains("op:compound_assign_call_target"), "{twice}");
}

#[test]
fn the_lexer_knows_every_character_the_language_uses() {
    // `fgx diagnose` and the editor report what the lexer rejects, so a valid
    // file must lex clean: attributes, `?`, `^`, and numbers in every form.
    let lexed = crate::lexer::lex(
        "probe.fgx",
        "@copy\nstruct P:\n    x: i64\n\nfn f(a: Option[i64]) -> Option[i64]:\n    let n: i64 = a? ^ 0xFF + 1_000 + i64(2.5e3)\n    n += 1\n    return Some(n)\n",
    );
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
    let numbers = lexed
        .tokens
        .iter()
        .filter(|token| token.kind == crate::lexer::TokenKind::Number)
        .map(|token| token.lexeme.as_str())
        .collect::<Vec<_>>();
    assert_eq!(numbers, vec!["0xFF", "1_000", "2.5e3", "1"]);
    // Every example in the repository lexes clean.
    let mut pending = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples")];
    let mut checked = 0;
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "fgx") {
                let source = std::fs::read_to_string(&path).unwrap();
                let parsed = crate::parser::parse_file_detailed(&path, &source);
                assert!(
                    parsed.diagnostics.is_empty(),
                    "{}: {:?}",
                    path.display(),
                    parsed.diagnostics
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 100, "only {checked} examples found");
}
