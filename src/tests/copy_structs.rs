// `@copy` structs and `clone`.
//
// A struct moves when it is used, so a function taking one consumes it. A
// struct marked `@copy`, whose fields are all copied themselves, is copied
// instead, as a number is; the mark is opt-in, so no existing program changes
// meaning. `clone(value)` copies anything else explicitly, leaving the
// original usable.

use crate::interp::run_entry_json;
use crate::parser::parse_human;

const PROGRAM: &str = "\
@copy
struct Point:
    x: i64
    label: str


struct Bag:
    items: Vec[i64]


fn norm(p: Point) -> i64:
    return p.x * p.x


fn twice(p: Point) -> i64:
    return norm(p) + norm(p)


fn in_a_loop(p: Point) -> i64:
    let total: i64 = 0
    for i in 0 .. 3:
        total = total + norm(p)
    return total


fn size(bag: Bag) -> usize:
    return bag.items.len


fn independent() -> usize effects [alloc]:
    let first: Vec[i64] = [1, 2]
    let second: Vec[i64] = first.clone()
    push(second, 3)
    return first.len * 10 + second.len
";

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_copy_struct_is_copied_where_it_is_used() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    for (entry, args, expected) in [
        (
            "twice",
            r#"{"p": {"x": 3, "label": "a"}}"#,
            r#""return": 18"#,
        ),
        (
            "in_a_loop",
            r#"{"p": {"x": 2, "label": "a"}}"#,
            r#""return": 12"#,
        ),
        // The clone grew; the original did not.
        ("independent", "{}", r#""return": 23"#),
    ] {
        let report = run_entry_json(&program, entry, &format!("{{\"args\": {args}}}"))
            .expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
    }
    assert_eq!(crate::format::format_human(&program), PROGRAM);
}

#[test]
fn a_struct_without_the_mark_still_moves() {
    let base = "struct Bag:\n    items: Vec[i64]\n\n\nfn size(bag: Bag) -> usize:\n    return bag.items.len\n\n\n";
    let found = diagnostics(&format!(
        "{base}fn f(bag: Bag) -> usize:\n    return size(bag) + size(bag)\n"
    ));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "use_after_move");
    // A plain-data struct without the mark moves too: copying is opt-in.
    let plain = diagnostics(
        "struct Point:\n    x: i64\n\n\nfn norm(p: Point) -> i64:\n    return p.x\n\n\nfn f(p: Point) -> i64:\n    return norm(p) + norm(p)\n",
    );
    assert_eq!(plain.len(), 1, "{plain:?}");
    assert_eq!(plain[0].0, "use_after_move");
}

#[test]
fn a_copy_struct_holds_only_copied_fields() {
    for (field, accepted) in [
        ("count: i64", true),
        ("name: str", true),
        ("inner: Inner", true),
        ("items: Vec[i64]", false),
        ("bag: Bag", false),
    ] {
        let source = format!(
            "@copy\nstruct Inner:\n    v: i64\n\n\nstruct Bag:\n    items: Vec[i64]\n\n\n@copy\nstruct Outer:\n    {field}\n"
        );
        let found = diagnostics(&source);
        if accepted {
            assert!(found.is_empty(), "{field}: {found:?}");
        } else {
            assert_eq!(found.len(), 1, "{field}: {found:?}");
            assert_eq!(found[0].0, "copy_struct_field", "{field}");
            assert!(found[0].1.contains("is marked @copy"), "{field}: {found:?}");
        }
    }
}

#[test]
fn a_slice_in_a_copy_struct_is_one_mistake() {
    let found = diagnostics("@copy\nstruct View:\n    items: &[i64]\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "reference_not_a_parameter");
}

#[test]
fn a_clone_allocates_only_when_what_it_copies_owns_a_list() {
    let owned = diagnostics(
        "struct Bag:\n    items: Vec[i64]\n\n\nfn f(bag: Bag) -> Bag:\n    return bag.clone()\n",
    );
    assert_eq!(owned.len(), 1, "{owned:?}");
    assert!(owned[0].1.contains("'alloc'"), "{owned:?}");
    let plain =
        diagnostics("@copy\nstruct P:\n    x: i64\n\n\nfn f(p: P) -> P:\n    return p.clone()\n");
    assert!(plain.is_empty(), "{plain:?}");
}

#[test]
fn a_copy_struct_lowers_to_c_by_value() {
    if crate::native_build::detect_toolchain().is_none() {
        eprintln!("skipping: no host C toolchain");
        return;
    }
    let dir = std::env::temp_dir().join(format!("forgentex_{}_copy_structs_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"points\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    let source = "@copy\nstruct Point:\n    x: i64\n    y: i64\n\n\nfn norm(p: Point) -> i64:\n    return p.x * p.x + p.y * p.y\n\n\nexport fn twice(x: i64) -> i64:\n    let p: Point = Point(x, 1)\n    return norm(p) + norm(p)\n";
    std::fs::write(dir.join("src/main.fgx"), source).unwrap();
    let (header, generated) = crate::c_backend::generate_c_for_project(&dir).unwrap();
    let program = parse_human(source).unwrap();
    let function = program.find_function("twice").unwrap();
    for x in [0, 3, -4] {
        let input = format!("{{\"args\": {{\"x\": {x}}}}}");
        let (args, return_value, bindings) =
            crate::interp::run_entry_values(&program, "twice", &input).unwrap();
        let outcome = crate::backend_diff::compare_generated_c(
            function,
            &header,
            &generated,
            &args,
            &return_value,
            &bindings,
        );
        assert_eq!(
            outcome.status(),
            "matched",
            "twice({x}): {}",
            outcome.note()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_triage_example_checks_and_runs() {
    // An agent-shaped program using the language as a whole: parsing with
    // `?`, a trait with two implementations called in method form, closures
    // over list functions, format strings, and `@copy` records.
    let path = "examples/agent/triage.fgx";
    let source = std::fs::read_to_string(path).unwrap();
    let program = crate::parser::parse_file(std::path::Path::new(path), &source).unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    assert_eq!(
        crate::format::format_human(&program),
        source.replace("\r\n", "\n")
    );
    for (log, expected) in [
        (
            "1|billing|slow invoices\\n4|auth|login errors\\n\\n2|storage|possible DATA LOSS on node 7\\n",
            r#"{"Ok": "3 reports, worst sev 4, page: auth (sev 4), storage (sev 2)"}"#,
        ),
        ("1|billing|ok\\nx|auth|broken\\n", r#"{"Err": "bad severity in: x|auth|broken"}"#),
        ("1|billing\\n", r#"{"Err": "expected severity|service|message, got: 1|billing"}"#),
    ] {
        let input = format!("{{\"args\": {{\"log\": \"{log}\"}}}}");
        let report = run_entry_json(&program, "triage", &input).expect("run should report");
        assert!(report.contains(&format!("\"return\": {expected}")), "{log}: {report}");
    }
}
