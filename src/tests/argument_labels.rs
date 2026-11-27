// Argument labels: `Size(width: 4, height: 3)`.
//
// A label names the parameter, field, or capsule input at its position. It is
// checked, never used to reorder, so a swapped or misspelled label is an error
// rather than a silently different call, and every pass reads arguments
// positionally as before.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
struct Size:
    width: i64
    height: i64


trait Measure:
    requires measure(value: Self) -> i64


impl Measure for i64:
    measure = measure_i64


fn measure_i64(value: i64) -> i64:
    return value * 2


fn resize(size: Size, width: i64, height: i64) -> Size:
    return Size(width: width, height: height)


fn area() -> i64:
    let start: Size = Size(width: 4, height: 3)
    let bigger: Size = start.resize(width: 10, height: 20)
    return bigger.width * bigger.height


fn partly_labelled() -> i64:
    let size: Size = resize(Size(1, 2), 3, height: 5)
    return size.height + Measure::measure(value: 1)
";

const EXPECTED: [(&str, &str); 2] = [
    ("area", "\"return\": 200"),
    ("partly_labelled", "\"return\": 7"),
];

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

fn with_program(body: &str) -> String {
    format!("{PROGRAM}\n\nfn probe() -> i64 effects [alloc]:\n{body}")
}

#[test]
fn labelled_arguments_run_by_position() {
    let program = parse_human(PROGRAM).expect("program should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let ir = lower_program_to_run_ir(&program);
    for (entry, expected) in EXPECTED {
        let report = run_entry_json(&program, entry, "{\"args\": {}}").expect("run should report");
        assert!(report.contains(expected), "{entry}: {report}");
        let report = run_entry_json_with_ir(&program, &ir, entry, "{\"args\": {}}")
            .expect("run should report");
        assert!(report.contains(expected), "{entry} from IR: {report}");
    }
}

#[test]
fn labels_round_trip_through_both_syntaxes() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);

    let agent = crate::format::format_agent(&program);
    assert!(agent.contains("Size(width: 4, height: 3)"), "{agent}");
    let reparsed = parse_agent(&agent).expect("the agent view should parse back");
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    assert_eq!(crate::format::format_human(&reparsed), PROGRAM);

    // One entry per argument when any is labelled; a method's receiver never is.
    let canonical = program.to_canonical_json();
    assert!(
        canonical.contains("\"labels\": [null, \"width\", \"height\"]"),
        "{canonical}"
    );
    let unlabelled = parse_human("fn f(a: i64) -> i64:\n    return f(a)\n").unwrap();
    assert!(!unlabelled.to_canonical_json().contains("\"labels\""));
}

#[test]
fn a_label_must_name_the_parameter_at_its_position() {
    let swapped = diagnostics(&with_program(
        "    let size: Size = Size(height: 3, width: 4)\n    return size.width\n",
    ));
    assert_eq!(swapped.len(), 2, "{swapped:?}");
    assert!(swapped
        .iter()
        .all(|(code, _)| code == "argument_label_mismatch"));
    assert!(
        swapped[0]
            .1
            .ends_with("'height' is argument 2, and labels do not reorder arguments"),
        "{swapped:?}"
    );

    let misspelled = diagnostics(&with_program(
        "    let size: Size = resize(Size(1, 2), widht: 3, height: 4)\n    return size.width\n",
    ));
    assert_eq!(misspelled.len(), 1, "{misspelled:?}");
    assert!(
        misspelled[0]
            .1
            .ends_with("is labelled 'widht', but that parameter is 'width'"),
        "{misspelled:?}"
    );
}

#[test]
fn a_callee_without_parameter_names_takes_no_labels() {
    for (body, what) in [
        (
            "    let xs: Vec[i64] = [1]\n    push(xs, value: 2)\n    return 0\n",
            "the built-in 'push'",
        ),
        (
            "    let double: Fn[i64, i64] = measure_i64\n    return double(value: 2)\n",
            "the function value 'double'",
        ),
    ] {
        let found = diagnostics(&with_program(body));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "argument_label_unsupported");
        assert_eq!(found[0].1, format!("{what} takes no argument labels"));
    }
}

#[test]
fn a_cast_takes_no_label() {
    let error = parse_human("fn f(x: i64) -> i32:\n    return i32(value: x)\n").unwrap_err();
    assert!(error.contains("a cast takes no argument label"), "{error}");
}

#[test]
fn labelled_arguments_lower_to_the_same_c_as_positional_ones() {
    let root = std::env::temp_dir().join(format!("forgentex_{}_labels_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut generated = Vec::new();
    for (form, call) in [
        ("labelled", "plus(value: seed, more: 3)"),
        ("positional", "plus(seed, 3)"),
    ] {
        let dir = root.join(form);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Forgentex.toml"),
            "[package]\nname = \"labels\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
        )
        .unwrap();
        let source = format!(
            "fn plus(value: i64, more: i64) -> i64:\n    return value + more\n\n\nfn run(seed: i64) -> i64:\n    return {call}\n"
        );
        std::fs::write(dir.join("src/main.fgx"), source).unwrap();
        generated.push(crate::c_backend::generate_c_for_project(&dir).unwrap().1);
    }
    let _ = std::fs::remove_dir_all(&root);
    let code = |text: &str| {
        text.lines()
            .filter(|line| !line.contains("source_hash") && !line.contains("sha256"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(code(&generated[0]), code(&generated[1]));
}
