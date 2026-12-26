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
    allowed(source, folder, compiler, &[])
}

/// The same, given what `--allow` names.
fn allowed(source: &Path, folder: &Path, compiler: &str, allow: &[&str]) -> PathBuf {
    let name = source.file_stem().unwrap().to_str().unwrap();
    let program = executable(folder, name);
    let mut args = vec!["build", source.to_str().unwrap(), "--exe", "--emit", "c"];
    args.extend(["--out", program.to_str().unwrap()]);
    args.extend(allow.iter().flat_map(|word| ["--allow", word]));
    let wrote = fgx(&args);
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
        .filter(|path| path.extension().is_some() && !path.ends_with("stops.fgx"))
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
        "struct Fixed:\n    at: [f64; 3]\n\n\nfn load(path: str, pattern: str) -> Result[Fixed, str] effects [fs.read, io.write]:\n    let text: str = read_file(path)?\n    println(text.matches(pattern))\n    return from_json[Fixed](text)\n\n\nfn main() -> Result[void, str] effects [fs.read, network.http, env.read, io.write, alloc]:\n    println(load(\"a.json\", \"[a-z]\")?.at.len)\n    println(http_exchange(\"GET\", \"http://x/\", {}, \"\")?.len)\n    println(env_get(\"HOME\").is_none())\n    return Ok()\n",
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
        "the built-in `from_json[Fixed]`, which reads a list of a fixed length (in load)",
        "the built-in `str_matches` with a pattern that is not written in the call or a const (in load)",
        "what it may reach is said when it is built",
        "--allow fs.read:FOLDER   for `read_file` in load",
        "--allow net:HOST         for `http_exchange` in main",
        "--allow env:NAME         for `env_get` in main",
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

/// Run a program both ways, each in an empty folder of its own, and compare.
/// Gives what was printed.
fn compare_in(
    folder: &Path,
    source: &Path,
    program: &Path,
    allow: &[&str],
    args: &[&str],
) -> String {
    let name = source.file_stem().unwrap().to_str().unwrap();
    let source = std::fs::canonicalize(source).unwrap();
    let mut all = vec!["run", source.to_str().unwrap()];
    all.extend(allow.iter().flat_map(|word| ["--allow", word]));
    all.push("--");
    all.extend(args);
    let in_own = |way: &str, command: &mut Command| {
        let place = folder.join(format!("{name}_{way}"));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).unwrap();
        let done = command.current_dir(place).env("FGX_TEST_WORD", "žē word");
        said(&done.output().expect("it starts"))
    };
    let run = in_own("run", Command::new(env!("CARGO_BIN_EXE_fgx")).args(&all));
    let mut built = in_own("built", Command::new(program).args(args));
    let (before, left) = built.1.rsplit_once("memory: ").expect("a memory check");
    // Each says what would have allowed it.
    let before = before.replace(
        "this program was built with; build it with",
        "this run was given; add",
    );
    if !run.1.contains("trap: ") {
        assert_eq!(left.trim(), "0 left", "{name}");
    }
    built.1 = before;
    assert_eq!(built, run, "{name}");
    run.0
}

#[test]
fn a_built_program_reaches_what_a_run_does() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("world");
    let world = Path::new("tests/built/world");
    std::thread::scope(|scope| {
        for (name, allow) in [
            ("json", &[][..]),
            ("dates", &[][..]),
            ("patterns", &[][..]),
            ("files", &["fs.read:.", "fs.write:work"][..]),
        ] {
            let folder = &folder;
            scope.spawn(move || {
                let source = world.join(name).with_extension("fgx");
                let program = allowed(&source, folder, compiler, allow);
                let printed = compare_in(folder, &source, &program, allow, &[]);
                assert!(printed.lines().count() > 20, "{name}: {printed}");
            });
        }
        scope.spawn(|| {
            let child = checked(&world.join("child.fgx"), &folder, compiler);
            let child = child.to_str().unwrap();
            let start = format!("run:{child}");
            let allow = [
                start.as_str(),
                "run:no-such-program-here,env:FGX_TEST_WORD,env:FGX_TEST_NONE",
            ];
            let source = world.join("programs.fgx");
            let program = allowed(&source, &folder, compiler, &allow);
            let printed = compare_in(&folder, &source, &program, &allow, &[child]);
            assert!(printed.contains("0123") || printed.contains("1100000 100000"));
            assert!(printed.contains("žē word"), "{printed}");
        });
    });
    let _ = std::fs::remove_dir_all(folder);
}

/// A server that answers by the path it is asked for, on a port of its own.
fn serve() -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut asked = Vec::new();
            let mut bytes = [0; 4096];
            let (head, body) = loop {
                let got = stream.read(&mut bytes).unwrap_or(0);
                asked.extend_from_slice(&bytes[..got]);
                let text = String::from_utf8_lossy(&asked).into_owned();
                let whole = text.split_once("\r\n\r\n").and_then(|(head, body)| {
                    let length = head.lines().find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|length| length.parse::<usize>().ok())
                    });
                    (body.len() >= length.unwrap_or(0))
                        .then(|| (head.to_string(), body.to_string()))
                });
                match whole {
                    Some(whole) => break whole,
                    None if got == 0 => break (text, String::new()),
                    None => {}
                }
            };
            let first = head.lines().next().unwrap_or_default().to_string();
            let path = first.split(' ').nth(1).unwrap_or("/").to_string();
            let moved = |code: u16, to: String| (code, format!("Location: {to}\r\n"), Vec::new());
            let other = format!("http://localhost:{port}/headers");
            let (code, more, answer) = match path.as_str() {
                "/moved" => moved(302, "/plain?moved".to_string()),
                "/away" => moved(301, other),
                "/hop" => moved(307, other),
                "/loop" => moved(302, "/loop".to_string()),
                "/again" => moved(308, "/post".to_string()),
                "/up/down/relative" => moved(303, "other?x#y".to_string()),
                "/gone" => (404, String::new(), b"not here".to_vec()),
                "/bytes" => (200, String::new(), vec![0xff, 0xfe, 0]),
                "/empty" => (204, String::new(), Vec::new()),
                _ => {
                    // The headers that matter here, whatever order they come in.
                    let mut seen = head
                        .lines()
                        .filter(|line| {
                            let line = line.to_ascii_lowercase();
                            ["authorization", "content-type", "x-note", "user-agent"]
                                .iter()
                                .any(|name| line.starts_with(name))
                        })
                        .collect::<Vec<_>>();
                    seen.sort_unstable();
                    let answer = format!("{first} {} [{body}]", seen.join(" "));
                    (200, "X-Seen:  padded \r\n".to_string(), answer.into_bytes())
                }
            };
            let answer = if first.starts_with("HEAD") {
                Vec::new()
            } else {
                answer
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {code} Said\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n",
                answer.len()
            );
            let _ = stream.write_all(&answer);
        }
    });
    port
}

#[test]
fn a_built_program_asks_the_web_as_a_run_does() {
    let Some(compiler) = compiler() else { return };
    if Command::new("curl").arg("--version").output().is_err() {
        eprintln!("no curl: the web is not tested here");
        return;
    }
    let folder = folder("web");
    let source = Path::new("tests/built/world/web.fgx");
    let allow = ["net:127.0.0.1", "net:localhost", "net:host"];
    let program = allowed(source, &folder, compiler, &allow);
    let at = format!("http://127.0.0.1:{}", serve());
    let printed = compare_in(&folder, source, &program, &allow, &[&at]);
    assert!(
        printed.contains("200 padded GET /plain?q=1&r=[a]"),
        "{printed}"
    );
    assert!(printed.contains("more than 5 redirects"), "{printed}");
    // The secret went to the first host, and not on to the other.
    assert_eq!(printed.matches("secret").count(), 2, "{printed}");
    // A host it was not built to reach stops it.
    let program = allowed(source, &folder, compiler, &["net:example.com"]);
    let stopped = said(&Command::new(program).arg(&at).output().unwrap());
    assert!(
        stopped.1.contains("net_denied: this program was not built to reach 127.0.0.1; build it with `--allow net:127.0.0.1`"),
        "{}",
        stopped.1
    );
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_built_program_stays_in_its_folders() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("limits");
    let source = folder.join("tries.fgx");
    std::fs::write(
        &source,
        "fn main(what: str, path: str) -> void effects [fs.read, fs.write, io.write, alloc]:\n    match what:\n        case \"read\":\n            println(read_file(path).to_json())\n        case \"list\":\n            println(list_dir(path).to_json())\n        case \"write\":\n            println(write_file(path, \"new\").to_json())\n        case _:\n            println(remove_file(path).to_json())\n",
    )
    .unwrap();
    let allow = ["fs.read:in/data", "fs.write:in/data/sub"];
    let program = allowed(&source, &folder, compiler, &allow);
    for name in ["in/data/sub", "in/data2", "secret"] {
        std::fs::create_dir_all(folder.join(name)).unwrap();
    }
    for name in [
        "in/data/a.txt",
        "in/data2/b.txt",
        "secret/s.txt",
        "in/data/sub/c.txt",
    ] {
        std::fs::write(folder.join(name), name).unwrap();
    }
    let outside = folder.join("secret").join("s.txt");
    let outside = outside.to_str().unwrap();
    let inside = std::fs::canonicalize(folder.join("in/data/a.txt")).unwrap();
    let mut tries = vec![
        ("read", "in/data/a.txt", true),
        ("read", "in/data/sub/../a.txt", true),
        ("read", inside.to_str().unwrap(), true),
        ("read", "in/data/missing", true),
        ("list", "in/data", true),
        ("write", "in/data/sub/d.txt", true),
        ("remove", "in/data/sub/d.txt", true),
        ("read", "secret/s.txt", false),
        ("read", outside, false),
        ("read", "in/data/../../secret/s.txt", false),
        ("read", "in/data2/b.txt", false),
        ("list", ".", false),
        ("list", "in/data/..", false),
        ("write", "in/data/a.txt", false),
        ("write", "in/data/sub/../x", false),
        ("write", "in/data/sub2", false),
        ("remove", "in/data/a.txt", false),
        ("read", "", false),
    ];
    if cfg!(windows) {
        // The folder this runs in, on that disk; and never the disk's own.
        tries.extend([("list", "C:", false), ("read", "C:secret/s.txt", false)]);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(folder.join("secret"), folder.join("in/data/out")).unwrap();
        tries.extend([
            ("read", "in/data/out/s.txt", false),
            ("list", "in/data/out", false),
        ]);
    }
    for (what, path, may) in tries {
        let done = Command::new(&program)
            .args([what, path])
            .current_dir(&folder)
            .output();
        let done = said(&done.unwrap());
        assert_eq!(
            done.1.contains("trap: io_denied"),
            !may,
            "{what} {path}: {done:?}"
        );
    }
    let _ = std::fs::remove_dir_all(folder);
}

/// Windows starts a `.bat` by its shell, where an argument can be a command.
#[cfg(windows)]
#[test]
fn a_built_program_starts_no_shell_script() {
    let Some(compiler) = compiler() else { return };
    let folder = folder("script");
    let script = folder.join("greet.bat");
    std::fs::write(&script, "@echo started\r\n").unwrap();
    let source = folder.join("starts.fgx");
    std::fs::write(
        &source,
        "import std.process\n\nfn main(program: str) -> void effects [process.run, io.write, alloc]:\n    match run_program(program, [\"\\\" & echo and more\"]):\n        case Ok(done):\n            println(done.out)\n        case Err(why):\n            println(\"! \" + why)\n",
    )
    .unwrap();
    for name in ["greet.bat", "greet.BAT", "greet.bat."] {
        let path = folder.join(name);
        let path = path.to_str().unwrap();
        let program = allowed(&source, &folder, compiler, &[&format!("run:{path}")]);
        let done = said(&Command::new(program).arg(path).output().unwrap());
        assert!(done.0.starts_with("! "), "{name}: {done:?}");
        assert!(!done.0.contains("started"), "{name}: {done:?}");
    }
    let _ = std::fs::remove_dir_all(folder);
}
