// Map literals, `{"ada": 36}`, and brackets that go on over lines.
//
// A map used to be built with `map_new()` and a `set` per entry, and a list,
// a map, or a call had to fit one line. A map literal is shorthand for
// `map_of([keys], [values])`, which is its canonical form; any bracket left
// open goes on in the lines indented deeper, up to the one that closes it.

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn total(a: i64, b: i64, c: i64) -> i64:
    return a + b + c


fn ages() -> str effects [alloc]:
    let ages: Map[str, i64] = {\"bob\": 41, \"ada\": 36, \"bob\": 42}
    let empty: Map[str, i64] = {}
    let out: str = \"\"
    for name, age in ages:
        out = out + f\"{name}={age} \"
    return out + f\"{empty.len}\"


fn spread() -> i64 effects [alloc]:
    let codes: Map[i64, str] = {
        1: \"one\",  # the first
        2: \"two (2)\",
    }
    let xs: Vec[i64] = [
        10,
        20,
    ]
    return total(
        xs[0],
        xs[1],
        i64(codes.get_or(2, \"\").len),
    )
";

fn lines(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[test]
fn a_map_literal_builds_a_map_in_the_order_its_keys_first_appear() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let diagnostics = crate::typecheck::check(&program);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    // A key given again keeps its place and takes the later value.
    let report = run_entry_json(&program, "ages", "{\"args\": {}}").unwrap();
    assert!(
        report.contains("\"return\": \"bob=42 ada=36 0\""),
        "{report}"
    );
    let report = run_entry_json(&program, "spread", "{\"args\": {}}").unwrap();
    assert!(report.contains("\"return\": 37"), "{report}");
}

#[test]
fn a_map_literal_is_written_back_and_is_a_call_underneath() {
    let program = parse_human(PROGRAM).unwrap();
    let human = crate::format::format_human(&program);
    assert!(
        human.contains("let ages: Map[str, i64] = {\"bob\": 41, \"ada\": 36, \"bob\": 42}"),
        "{human}"
    );
    assert!(human.contains("let empty: Map[str, i64] = {}"), "{human}");
    // Brackets written over lines are printed on one.
    assert!(
        human.contains("let codes: Map[i64, str] = {1: \"one\", 2: \"two (2)\"}"),
        "{human}"
    );
    assert!(
        human.contains("return total(xs[0], xs[1], i64(codes.get_or(2, \"\").len))"),
        "{human}"
    );
    let agent = crate::format::format_agent(&program);
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    let canonical = program.to_canonical_json();
    assert!(canonical.contains("\"name\": \"map_of\""), "{canonical}");
    // The call written out is the same program.
    let spelled = parse_human("fn f() -> usize effects [alloc]:\n    let m: Map[str, i64] = map_of([\"a\"], [1])\n    return m.len\n").unwrap();
    assert!(crate::format::format_human(&spelled).contains("= {\"a\": 1}"));
}

#[test]
fn a_map_literals_keys_agree_and_its_values_agree() {
    assert_eq!(
        lines("fn f() -> i64 effects [alloc]:\n    let m: Map[str, i64] = {\"a\": 1, 2: 3}\n    let n: Map[str, i64] = {\"a\": 1, \"b\": \"x\"}\n    let o: Map[str, i64] = {\"a\": 1.5}\n    return 0\n"),
        vec![
            "array_element_type_mismatch @function.f: key 1 has type integer literals, but the keys before it are str (found $int)",
            "array_element_type_mismatch @function.f: value 1 has type str, but the values before it are integer literals (expected $int)",
            "type_mismatch @function.f: let binding 'o' has incompatible type (expected Map[str,i64], found Map[str,$float])",
        ]
    );
    // It allocates, as a list literal does.
    assert_eq!(
        lines("fn g() -> usize:\n    let q: Map[str, i64] = {\"a\": 1}\n    return q.len\n"),
        vec!["undeclared_effect @function.g: effect 'alloc' is inferred but not declared"]
    );
    let missing = parse_human(
        "fn f() -> i64 effects [alloc]:\n    let n: Map[str, i64] = {\"a\" 1}\n    return 0\n",
    )
    .unwrap_err();
    assert!(
        missing.contains("a map literal pairs each key with its value, `{key: value, ...}`"),
        "{missing}"
    );
}

#[test]
fn map_of_pairs_lists_of_one_length() {
    let program = parse_human("fn f() -> usize effects [alloc]:\n    let keys: Vec[str] = [\"a\", \"b\"]\n    let values: Vec[i64] = [1]\n    return map_of(keys, values).len\n").unwrap();
    assert!(crate::typecheck::check(&program).is_empty());
    let error = run_entry_json(&program, "f", "{\"args\": {}}").unwrap_err();
    assert!(
        error.contains("map_of pairs each key with a value, and has 2 keys and 1 values"),
        "{error}"
    );
}

#[test]
fn a_bracket_left_open_is_reported_on_its_line() {
    let error = parse_human(
        "fn f() -> i64 effects [alloc]:\n    let xs: Vec[i64] = [\n        1,\n    return 0\n",
    )
    .unwrap_err();
    assert!(
        error.contains(
            "a bracket is left open in '[ 1,'; close it, or go on in lines indented deeper"
        ),
        "{error}"
    );
}

#[test]
fn foreign_code_keeps_its_own_brackets() {
    // A capsule's code is carried verbatim: its brackets are C's, and never
    // join the lines after them.
    let source = "foreign add c version \"c11\":\n    input a: i32\n    output total: i32\n    sandbox \"fs.none\"\n    code:\n        int32_t add(int32_t a) {\n            return a + (1;\n        }\n\nfn g() -> i32:\n    return add(1)\n";
    let program = parse_human(source).expect("the capsule should parse");
    let capsule = program.capsules().next().unwrap();
    assert!(
        capsule
            .code
            .iter()
            .any(|line| line.contains("return a + (1;")),
        "{:?}",
        capsule.code
    );
    assert!(program.find_function("g").is_some());
}
