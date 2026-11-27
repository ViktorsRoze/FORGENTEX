// Method calls that reach a trait: `model.generate(prompt)`.
//
// A method call whose name reaches nothing else — no local, built-in,
// constructor, capsule, or function — calls the trait method it names, so one
// call site serves every type that implements the trait. When two traits
// require the same name, the call says which by its qualified form.

use crate::backend::lower_program_to_run_ir;
use crate::interp::{run_entry_json, run_entry_json_with_ir};
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
struct Echo:
    prefix: str


struct Shout:
    times: i64


trait Model:
    requires generate(model: Self, prompt: str) -> str


impl Model for Echo:
    generate = echo_generate


impl Model for Shout:
    generate = shout_generate


fn echo_generate(model: Echo, prompt: str) -> str:
    return f\"{model.prefix}{prompt}\"


fn shout_generate(model: Shout, prompt: str) -> str:
    return f\"{prompt}!\" if model.times == 1 else f\"{prompt}!!\"


fn ask_echo() -> str:
    let model: Echo = Echo(prefix: \"> \")
    return model.generate(prompt: \"hi\")


fn ask_shout() -> str:
    return Shout(2).generate(\"hi\")
";

const EXPECTED: [(&str, &str); 2] = [
    ("ask_echo", r#""return": "> hi""#),
    ("ask_shout", r#""return": "hi!!""#),
];

fn diagnostics(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn a_method_call_dispatches_to_the_receivers_implementation() {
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
fn a_trait_method_call_prints_back_as_written() {
    let program = parse_human(PROGRAM).unwrap();
    assert_eq!(crate::format::format_human(&program), PROGRAM);
    let reparsed = parse_agent(&crate::format::format_agent(&program)).unwrap();
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
}

#[test]
fn a_trait_method_call_is_checked_like_its_qualified_form() {
    let base = "struct Echo:\n    prefix: str\n\n\ntrait Model:\n    requires generate(model: Self, prompt: str) -> str\n\n\nimpl Model for Echo:\n    generate = echo_generate\n\n\nfn echo_generate(model: Echo, prompt: str) -> str:\n    return prompt\n\n\n";
    // The same labels and argument types the qualified call takes.
    let label = diagnostics(&format!(
        "{base}fn f(m: Echo) -> str:\n    return m.generate(text: \"x\")\n"
    ));
    assert_eq!(label.len(), 1, "{label:?}");
    assert_eq!(label[0].0, "argument_label_mismatch");
    let arity = diagnostics(&format!(
        "{base}fn f(m: Echo) -> str:\n    return m.generate()\n"
    ));
    assert_eq!(arity.len(), 1, "{arity:?}");
    assert_eq!(arity[0].0, "trait_method_arity");

    // Two traits requiring one name: the call must say which.
    let both = format!("{base}trait Other:\n    requires generate(value: Self, prompt: str) -> str\n\n\nfn f(m: Echo) -> str:\n    return m.generate(\"x\")\n");
    let found = diagnostics(&both);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "ambiguous_method");
    assert!(
        found[0]
            .1
            .ends_with("call Model::generate(...) or Other::generate(...) to choose"),
        "{found:?}"
    );

    // A function of the same name would answer some receivers and the trait
    // others, so that is ambiguous too — and reported once, not as the
    // mismatches either reading would produce.
    let shadowed = format!(
        "{base}fn generate(text: str) -> str:\n    return text\n\n\nfn f(m: Echo) -> str:\n    return m.generate(\"x\")\n"
    );
    let found = diagnostics(&shadowed);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "ambiguous_method");
    assert!(
        found[0]
            .1
            .ends_with("call generate(...) or Model::generate(...) to choose"),
        "{found:?}"
    );
}

#[test]
fn a_trait_method_call_lowers_to_the_implementation_in_c() {
    if crate::native_build::detect_toolchain().is_none() {
        eprintln!("skipping: no host C toolchain");
        return;
    }
    let dir =
        std::env::temp_dir().join(format!("forgentex_{}_method_traits_c", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Forgentex.toml"),
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nroot = \"src\"\n",
    )
    .unwrap();
    let source = "struct Square:\n    side: i64\n\n\ntrait Area:\n    requires area(shape: Self) -> i64\n\n\nimpl Area for Square:\n    area = square_area\n\n\nfn square_area(shape: Square) -> i64:\n    return shape.side * shape.side\n\n\nexport fn run(side: i64) -> i64:\n    return Square(side).area()\n";
    std::fs::write(dir.join("src/main.fgx"), source).unwrap();
    let (header, generated) = crate::c_backend::generate_c_for_project(&dir).unwrap();
    // Resolved to the implementation before lowering, not dispatched at runtime.
    assert!(generated.contains("square_area("), "{generated}");
    let program = parse_human(source).unwrap();
    let function = program.find_function("run").unwrap();
    for side in [0, 3, -7] {
        let input = format!("{{\"args\": {{\"side\": {side}}}}}");
        let (args, return_value, bindings) =
            crate::interp::run_entry_values(&program, "run", &input).unwrap();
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
            "run({side}): {}",
            outcome.note()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
