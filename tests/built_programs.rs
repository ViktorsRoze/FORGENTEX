//! `fgx build --exe`: a built program prints what `fgx run` prints, stops as
//! it stops, and lets go of all the memory it took.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use forgentex::native_build::detect_toolchain;

fn fgx(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fgx"))
        .args(args)
        .output()
        .expect("fgx starts")
}

fn said(output: &Output) -> (String, String, Option<i32>) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace('\r', "");
    (
        text(&output.stdout),
        text(&output.stderr),
        output.status.code(),
    )
}

/// A folder of this test's own.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("fgx_built_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// The C compiler's name, or `None`, said once, on a machine without one.
fn compiler() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let found = detect_toolchain().map(|found| found.name);
        if found.is_none() {
            eprintln!("no C compiler: built programs are not tested here");
        }
        found
    });
    found.as_deref()
}

fn executable(folder: &Path, name: &str) -> PathBuf {
    folder
        .join(name)
        .with_extension(std::env::consts::EXE_EXTENSION)
}

/// Build a program with the runtime's memory check in it.
fn checked(source: &Path, folder: &Path, compiler: &str) -> PathBuf {
    let name = source.file_stem().unwrap().to_str().unwrap();
    let program = executable(folder, name);
    let wrote = fgx(&[
        "build",
        source.to_str().unwrap(),
        "--exe",
        "--emit",
        "c",
        "--out",
        program.to_str().unwrap(),
    ]);
    assert!(wrote.status.success(), "{name}: {}", said(&wrote).1);
    let mut command = Command::new(compiler);
    command
        .args(["-std=gnu11", "-O1", "-Wall", "-Wextra", "-Werror"])
        .args([
            "-Wno-unused",
            "-Wno-unused-parameter",
            "-Wno-type-limits",
            // Only the variant a tag names is filled in.
            "-Wno-maybe-uninitialized",
            "-Wno-unknown-warning-option",
            "-Wno-tautological-compare",
            "-ffp-contract=off",
        ])
        .arg("-DFGX_CHECK_MEMORY")
        .arg(program.with_extension("c"))
        .arg("-o")
        .arg(&program)
        .arg("-lm");
    if cfg!(windows) {
        command.args(["-lshell32", "-Wl,--stack,67108864"]);
    }
    let compiled = command.output().expect("the compiler starts");
    assert!(compiled.status.success(), "{name}: {}", said(&compiled).1);
    program
}

/// Run a program both ways and compare; gives the status they ended with.
fn compare(source: &Path, program: &Path, args: &[&str]) -> Option<i32> {
    let name = source.display();
    let mut all = vec!["run", source.to_str().unwrap(), "--"];
    all.extend(args);
    let run = said(&fgx(&all));
    let built = Command::new(program).args(args).output();
    let mut built = said(&built.expect("the program starts"));
    // The memory check has the last line. Only a program that was stopped has
    // anything left.
    let (before, left) = built.1.rsplit_once("memory: ").expect("a memory check");
    if !run.1.contains("trap: ") {
        assert_eq!(left.trim(), "0 left", "{name} {args:?}");
    }
    built.1 = before.to_string();
    assert_eq!(built, run, "{name} {args:?}");
    run.2
}

#[test]
fn a_built_program_prints_what_a_run_prints() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("same");
    let mut sources = std::fs::read_dir("tests/built")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_stem().is_some_and(|name| name != "stops"))
        .collect::<Vec<_>>();
    sources.push("examples/programs/leaderboard.fgx".into());
    sources.push("examples/programs/stock_report.fgx".into());
    sources.push("examples/tour/tour.fgx".into());
    assert!(sources.len() > 10, "{sources:?}");
    std::thread::scope(|scope| {
        for part in sources.chunks(sources.len().div_ceil(4)) {
            let folder = &folder;
            scope.spawn(move || {
                for source in part {
                    let program = checked(source, folder, compiler);
                    compare(source, &program, &[]);
                }
            });
        }
    });
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_built_program_stops_as_a_run_stops() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("stops");
    let source = Path::new("tests/built/stops.fgx");
    let program = checked(source, &folder, compiler);
    let mut ways = 0;
    while compare(source, &program, &[&ways.to_string()]) != Some(9) {
        ways += 1;
    }
    assert!(ways > 40, "only {ways} ways to stop");
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_built_program_reads_its_arguments_as_a_run_does() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("arguments");
    let source = folder.join("args.fgx");
    std::fs::write(
        &source,
        "fn main(name: str, n: u8, x: f64, on: bool) -> i64 effects [io.write]:\n    println(f\"{name} {n} {x} {on}\")\n    return i64(n)\n",
    )
    .unwrap();
    let program = checked(&source, &folder, compiler);
    let given: [&[&str]; 9] = [
        &["a b", "5", "2.5", "true"],
        &["é\"ß", "255", "1e3", "false"],
        &["a", "256", "1", "true"],
        &["a", "x", "1", "true"],
        &["a", "-1", "1", "true"],
        &["a", "1", "inf", "true"],
        &["a", "1", "1", "True"],
        &[
            "a",
            "99999999999999999999999999999999999999999999",
            "1",
            "true",
        ],
        &["a", "1"],
    ];
    for args in given {
        // One that is refused has let go of nothing yet.
        let run = fgx(&[&["run", source.to_str().unwrap(), "--"], args].concat());
        let built = Command::new(&program).args(args).output().unwrap();
        let (run, mut built) = (said(&run), said(&built));
        built.1 = built.1.rsplit_once("memory: ").unwrap().0.to_string();
        assert_eq!(built, run, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_built_program_reads_its_input() {
    let Some(_) = compiler() else { return };
    let folder = folder("input");
    let source = "examples/programs/word_count.fgx";
    let program = executable(&folder, "words");
    let built = fgx(&["build", source, "--exe", "--out", program.to_str().unwrap()]);
    assert!(built.status.success(), "{}", said(&built).1);
    assert!(said(&built).0.starts_with("built "), "{}", said(&built).0);
    assert!(!program.with_extension("c").exists(), "the C is not kept");
    let feed = |mut command: Command| {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input
            .write_all("The cat, the dog\r\nthe Ž ž\n\ncat".as_bytes())
            .unwrap();
        drop(input);
        said(&child.wait_with_output().unwrap())
    };
    let mut run = Command::new(env!("CARGO_BIN_EXE_fgx"));
    run.args(["run", source, "--", "4"]);
    let mut own = Command::new(&program);
    own.arg("4");
    let (run, own) = (feed(run), feed(own));
    assert_eq!(own, run);
    assert!(run.0.starts_with("3 the\n"), "{}", run.0);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn what_cannot_be_built_is_refused_by_name() {
    let folder = folder("refused");
    let source = folder.join("reads.fgx");
    std::fs::write(
        &source,
        "struct User:\n    name: str\n\n\nfn load(path: str) -> Result[User, str] effects [fs.read]:\n    return from_json[User](read_file(path)?)\n\n\nfn main() -> Result[void, str] effects [fs.read, io.write]:\n    println(load(\"a.json\")?.name)\n    println(\"Ab\".matches(\"[a-z]\"))\n    return Ok()\n",
    )
    .unwrap();
    let out = folder.join("reads");
    let source = source.to_str().unwrap();
    let refused = said(&fgx(&[
        "build",
        source,
        "--exe",
        "--out",
        out.to_str().unwrap(),
    ]));
    assert_eq!(refused.2, Some(1));
    for line in [
        "`fgx run` runs it",
        "the built-in `from_json[User]` (in load)",
        "the built-in `str_matches` (in main)",
    ] {
        assert!(refused.1.contains(line), "{line}: {}", refused.1);
    }
    // A C file of the user's own is not written over.
    let kept = out.with_extension("c");
    std::fs::write(&kept, "int mine;\n").unwrap();
    let hello = folder.join("hello.fgx");
    std::fs::write(&hello, "fn main() -> i64:\n    return 0\n").unwrap();
    let hello = hello.to_str().unwrap();
    let refused = said(&fgx(&[
        "build",
        hello,
        "--exe",
        "--emit",
        "c",
        "--out",
        out.to_str().unwrap(),
    ]));
    assert!(
        refused.1.contains("was not made by `fgx build`"),
        "{}",
        refused.1
    );
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "int mine;\n");
    let _ = std::fs::remove_dir_all(folder);
}
