// Running a program: `main`, and the console built-ins `print`, `println`,
// `eprint`, `eprintln`, `read_line`, and `read_input`.
//
// The console built-ins are declared in `builtins.rs` as function headers, so
// the checker, the effects pass, and the backends read them as they read a
// program's own functions. A program's own name is always found first.

use crate::interp::notebook::run_notebook;
use crate::interp::run_entry_json;
use crate::parser::parse_human;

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

#[test]
fn printing_is_an_effect_a_function_declares() {
    assert_eq!(
        lines("fn quiet() -> void:\n    println(\"hi\")\n\nfn asks() -> Option[str]:\n    return read_line()\n"),
        vec![
            "undeclared_effect @function.quiet: effect 'io.write' is inferred but not declared",
            "undeclared_effect @function.asks: effect 'io.read' is inferred but not declared",
        ]
    );
    assert_eq!(
        lines("fn loud() -> void effects [io.write]:\n    print(1)\n    println(2.5)\n    eprint(true)\n    eprintln(\"x\")\n\nfn asks() -> str effects [io.read]:\n    return read_input()\n"),
        Vec::<String>::new()
    );
}

#[test]
fn a_console_built_in_is_checked_like_any_function() {
    assert_eq!(
        lines("struct Point:\n    x: i64\n\nfn show_all(p: Point) -> void effects [io.write]:\n    println(p)\n    println(1, 2)\n    let line: i64 = read_line()\n"),
        vec![
            // What it takes is said in the built-in's own terms.
            "trait_bound_not_satisfied @function.show_all: 'println' takes an integer, a float, a bool, or a string, not Point (expected Show)",
            "call_arity @function.show_all: 'println' takes 1 argument(s), not 2",
            "type_mismatch @function.show_all: let binding 'line' has incompatible type (expected i64, found Option[str])",
            "undeclared_effect @function.show_all: effect 'io.read' is inferred but not declared",
        ]
    );
}

#[test]
fn a_programs_own_name_is_found_before_a_built_in() {
    // Its own function named `print`: no effect, its own type.
    let own = "struct Point:\n    x: i64\n\nfn print(p: Point) -> i64:\n    return p.x\n\nfn main() -> i64:\n    return print(Point(x: 7))\n";
    assert!(run(own, "main").contains("\"return\": 7"));

    // A trait that requires `print`: in method form the trait's method
    // answers, and no `io.write` is asked of the caller. Called by its bare
    // name, `print` is still the built-in.
    let traits = "struct Tag:\n    name: str\n\ntrait Printable:\n    requires print(tag: Self) -> str\n\nimpl Printable for Tag:\n    print = tag_text\n\nfn tag_text(tag: Tag) -> str:\n    return tag.name\n\nfn describe() -> str:\n    let tag: Tag = Tag(name: \"blue\")\n    return tag.print()\n\nfn shout() -> void effects [io.write]:\n    print(\"loud\")\n";
    let described = run(traits, "describe");
    assert!(described.contains("\"return\": \"blue\""), "{described}");
    assert!(!described.contains("stdout"), "{described}");
    let shouted = run(traits, "shout");
    assert!(shouted.contains("\"stdout\": \"loud\""), "{shouted}");
}

#[test]
fn a_captured_run_reports_what_it_printed() {
    let source = "fn greet(n: i64) -> i64 effects [io.write, io.read]:\n    print(\"a\")\n    println(n)\n    println(2.0)\n    println(true)\n    eprintln(\"careful\")\n    let line: Option[str] = read_line()\n    println(f\"input: {unwrap_or(line, \"<none>\")}{read_input()}\")\n    return n\n";
    let program = parse_human(source).unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let json = run_entry_json(&program, "greet", "{\"args\": {\"n\": 7}}").unwrap();
    // Values print as a format string renders them; a captured run has no
    // input, so reading meets the end at once.
    assert!(
        json.contains("\"stdout\": \"a7\\n2.0\\ntrue\\ninput: <none>\\n\""),
        "{json}"
    );
    assert!(json.contains("\"stderr\": \"careful\\n\""), "{json}");

    // A run that prints nothing reports exactly what it always did.
    let silent = run("fn two() -> i64:\n    return 2\n", "two");
    assert!(
        !silent.contains("stdout") && !silent.contains("stderr"),
        "{silent}"
    );
}

#[test]
fn a_notebook_cell_shows_what_it_prints_among_its_displays() {
    let program = parse_human(
        "cell a effects [io.write, alloc]:\n    println(\"one\")\n    print(\"two \")\n    println(\"three\")\n    show([1, 2])\n    println(\"after\")\n\ncell b effects [io.write]:\n    println(\"next cell\")\n",
    )
    .unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let run = run_notebook(&program);
    let outputs = run.cells[0]
        .outputs
        .iter()
        .map(|display| (display.mime.as_str(), display.data.as_str()))
        .collect::<Vec<_>>();
    // Text printed in a row is one display; a table in between starts another.
    assert_eq!(
        outputs,
        vec![
            ("text/plain", "\"one\\ntwo three\\n\""),
            (
                "application/vnd.forgentex.table+json",
                "{\"columns\": [\"value\"], \"rows\": [[1], [2]]}"
            ),
            ("text/plain", "\"after\\n\""),
        ]
    );
    // A cell's text does not run on into the next cell's.
    assert_eq!(run.cells[1].outputs[0].data, "\"next cell\\n\"");
}

#[test]
fn native_backends_refuse_console_built_ins_by_name() {
    let dir = std::env::temp_dir().join(format!("forgentex_{}_programs_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"hello\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.fgx"),
        "export fn hello() -> void effects [io.write]:\n    println(\"hello\")\n",
    )
    .unwrap();
    let error = crate::c_backend::build_c_project(&dir, &dir.join("out-c")).unwrap_err();
    assert!(error.contains("intrinsic:println"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_built_in_table_is_what_the_reference_documents() {
    let table = crate::builtins::all();
    assert!(table.iter().any(|builtin| builtin.decl.name == "println"));
    // Every header parsed (or `all` would have panicked), every built-in says
    // what it does, and no name is declared twice.
    let mut names = std::collections::BTreeSet::new();
    for builtin in table {
        assert!(!builtin.doc.is_empty(), "{}", builtin.header);
        assert!(
            names.insert(&builtin.decl.name),
            "{} twice",
            builtin.decl.name
        );
        for bound in &builtin.decl.type_bounds {
            for name in &bound.traits {
                assert!(
                    name == "Eq" || crate::builtins::is_bound(name),
                    "{}: unknown bound {name}",
                    builtin.header
                );
            }
        }
    }
    // The reference carries the table as generated, so it cannot drift.
    let reference = include_str!("../../docs/builtins.md").replace("\r\n", "\n");
    let generated = crate::builtins::to_markdown();
    assert!(
        reference.contains(&generated),
        "docs/builtins.md is out of date; its generated section should be:\n{generated}"
    );
}
