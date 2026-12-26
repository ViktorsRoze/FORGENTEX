// Files, HTTP, programs, and JSON read into a program's own types: what they
// give back, what they refuse, and that a run reaches only what it was given.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;

use crate::ast::Program;
use crate::interp::{run_entry_json_hosted_with_ir, CapsulePolicy};
use crate::parser::parse_human;

fn checked(source: &str) -> Program {
    let program = parse_human(source).expect("source should parse");
    let linked = crate::imports::link(std::path::Path::new("test.fgx"), program);
    let found = linked.check();
    assert!(found.is_empty(), "{found:?}\n{source}");
    linked.program
}

fn problems(source: &str) -> Vec<String> {
    let program = parse_human(source).expect("source should parse");
    crate::imports::link(std::path::Path::new("test.fgx"), program)
        .check()
        .iter()
        .map(crate::diag::diagnostic_line)
        .collect()
}

#[derive(Default)]
struct Grants {
    fs: Vec<String>,
    net: Vec<String>,
    env: Vec<String>,
    run: Vec<String>,
}

/// Run `main`, which returns text, and give back the text or the trap.
fn run(source: &str, grants: Grants) -> Result<String, String> {
    let program = checked(source);
    let ir = crate::backend::lower_program_to_run_ir(&program);
    let json = run_entry_json_hosted_with_ir(
        &program,
        &ir,
        "main",
        "{}",
        None,
        grants.fs,
        grants.net,
        grants.env,
        grants.run,
        CapsulePolicy::default(),
    )?;
    let text = json.split("\"return\": ").nth(1).expect("a result");
    let end = text.find("\",\n").expect("the result is text") + 1;
    Ok(crate::interp::json_string_value(&text[..end]))
}

fn all(capabilities: &[&str]) -> Vec<String> {
    capabilities.iter().map(|one| one.to_string()).collect()
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("forgentex_world_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    /// A path in the folder, as a Forgentex string holds it.
    fn at(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().replace('\\', "/")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn files_are_read_and_written_and_a_missing_one_is_an_err() {
    let folder = Folder::new("files");
    let source = format!(
        "fn work() -> Result[str, str] effects [fs.read, fs.write, alloc]:\n    make_dir(\"{0}/a/b\")?\n    make_dir(\"{0}/a/b\")?\n    write_file(\"{0}/a/b/t.txt\", \"one\")?\n    write_file(\"{0}/a/b/t.txt\", \"ā\")?\n    append_file(\"{0}/a/b/t.txt\", \"!\")?\n    write_bytes(\"{0}/a/z.bin\", [1, 255])?\n    let bytes: Vec[u8] = read_bytes(\"{0}/a/z.bin\")?\n    let names: Vec[str] = list_dir(\"{0}/a\")?\n    let said: str = f\"{{read_file(\"{0}/a/b/t.txt\")?}} {{bytes[1]}} {{names.join(\"+\")}} {{file_exists(\"{0}/a\")}} {{dir_exists(\"{0}/a\")}}\"\n    remove_file(\"{0}/a/z.bin\")?\n    return Ok(f\"{{said}} {{file_exists(\"{0}/a/z.bin\")}}\")\n\nfn main() -> str effects [fs.read, fs.write, alloc]:\n    match work():\n        case Ok(said):\n            match read_file(\"{0}/none.txt\"):\n                case Ok(text):\n                    return text\n                case Err(why):\n                    return f\"{{said}} | {{why}}\"\n        case Err(why):\n            return why\n",
        folder.at("")
            .trim_end_matches('/')
    );
    let both = Grants {
        fs: all(&["fs.read", "fs.write"]),
        ..Grants::default()
    };
    let said = run(&source, both).unwrap();
    assert!(
        said.starts_with("ā! 255 b+z.bin false true false | "),
        "{said}"
    );
    assert!(said.ends_with("none.txt: not found"), "{said}");
}

#[test]
fn a_run_reaches_only_the_folders_it_was_given() {
    let folder = Folder::new("scope");
    std::fs::create_dir_all(folder.0.join("in")).unwrap();
    std::fs::write(folder.0.join("in/a.txt"), "in").unwrap();
    std::fs::write(folder.0.join("out.txt"), "out").unwrap();
    let read = |path: &str, fs: Vec<String>| {
        run(
            &format!("fn main() -> str effects [fs.read]:\n    return result_expect(read_file(\"{path}\"), \"read\")\n"),
            Grants { fs, ..Grants::default() },
        )
    };
    let inside = vec![format!("fs.read:{}", folder.at("in"))];
    assert_eq!(read(&folder.at("in/a.txt"), inside.clone()).unwrap(), "in");
    for outside in ["out.txt", "in/../out.txt", "in/none/../../out.txt"] {
        let error = read(&folder.at(outside), inside.clone()).unwrap_err();
        assert!(
            error.contains("io_denied") && error.contains("--allow fs.read:"),
            "{error}"
        );
    }
    assert_eq!(
        read(&folder.at("out.txt"), all(&["fs.read"])).unwrap(),
        "out"
    );
    let error = read(&folder.at("out.txt"), all(&["fs.write"])).unwrap_err();
    assert!(error.contains("add `--allow fs.read`"), "{error}");
    // A folder that starts with the same letters is another folder.
    std::fs::create_dir_all(folder.0.join("inner")).unwrap();
    std::fs::write(folder.0.join("inner/b.txt"), "b").unwrap();
    assert!(read(&folder.at("inner/b.txt"), inside).is_err());
}

const TYPES: &str = "enum Kind:\n    Plain\n    Sized(i64)\n\nstruct Item:\n    name: str\n    price: f64\n    count: u8\n    kind: Kind\n    note: Option[str]\n    tags: Vec[str]\n    extra: Map[str, i64]\n    pair: [i64; 2]\n\n";

fn read_items(json: &str) -> String {
    let source = format!(
        "{TYPES}fn main() -> str effects [alloc]:\n    match from_json[Vec[Item]]({}):\n        case Ok(items):\n            return to_json(items)\n        case Err(why):\n            return why\n",
        crate::json::string(json)
    );
    run(&source, Grants::default()).unwrap()
}

#[test]
fn json_is_read_into_the_programs_own_types_and_written_back_the_same() {
    let text = r#"[{"name":"ā \"q\"","price":2.5,"count":255,"kind":{"Sized":3},"note":"n","tags":["x","y"],"extra":{"a":1},"pair":[1,2]}]"#;
    assert_eq!(read_items(text), text);
    // Unknown fields are passed over; a missing Option is None; an integer
    // reads as a float.
    let loose = r#"[{"new":[{}],"name":"a","price":2,"count":0,"kind":"Plain","tags":[],"extra":{},"pair":[1,2]}]"#;
    assert_eq!(
        read_items(loose),
        r#"[{"name":"a","price":2.0,"count":0,"kind":"Plain","note":null,"tags":[],"extra":{},"pair":[1,2]}]"#
    );
}

#[test]
fn json_that_does_not_fit_says_where_and_why() {
    let good = r#"{"name":"a","price":2,"count":1,"kind":"Plain","tags":["t"],"extra":{"k":1},"pair":[1,2]}"#;
    for (from, to, says) in [
        (
            r#""price":2"#,
            r#""price":"2""#,
            "[1].price: expected a number, found \"2\"",
        ),
        (
            r#""count":1"#,
            r#""count":256"#,
            "[1].count: expected a number u8 can hold, found 256",
        ),
        (
            r#""count":1"#,
            r#""count":1.5"#,
            "[1].count: expected a whole number (u8), found 1.5",
        ),
        (r#""name":"a","#, "", "[1].name: missing"),
        (
            r#""name":"a""#,
            r#""name":null"#,
            "[1].name: expected text, found null",
        ),
        (
            r#"["t"]"#,
            r#"["t",1]"#,
            "[1].tags[1]: expected text, found 1",
        ),
        (
            r#"{"k":1}"#,
            r#"{"k":true}"#,
            "[1].extra[\"k\"]: expected a whole number (i64), found true",
        ),
        (r#"[1,2]"#, "[1]", "[1].pair: expected 2 items, found 1"),
        (
            r#""Plain""#,
            r#""Sized""#,
            "[1].kind: expected \"Plain\" or {\"Sized\": …}, found \"Sized\"",
        ),
        (
            r#""Plain""#,
            r#"{"Other":1}"#,
            "[1].kind: expected \"Plain\"",
        ),
    ] {
        let bad = good.replace(from, to);
        assert_ne!(bad, good, "{from}");
        let said = read_items(&format!("[{good},{bad}]"));
        assert!(said.contains(says), "{said}\nnot: {says}");
    }
    assert_eq!(read_items("7"), "the value: expected a list, found 7");
    assert!(
        read_items("[\n  {,").contains("not JSON:")
            && read_items("[\n  {,").contains("line 2, column 4"),
        "{}",
        read_items("[\n  {,")
    );
    assert!(read_items("[] x").contains("more follows the value, at line 1, column 4"));
    // Nested past any real document: an Err, not a crash.
    assert!(read_items(&"[".repeat(100_000)).contains("not JSON"));
}

#[test]
fn one_thing_can_be_picked_out_of_json() {
    let source = "fn pick(path: str) -> str:\n    return unwrap_or(json_get(\"{\\\"a\\\": {\\\"b c\\\": [1, {\\\"d\\\": \\\"x\\\"}], \\\"n\\\": null}}\", path), \"-\")\n\nfn main() -> str effects [alloc]:\n    return [pick(\"a[\\\"b c\\\"][1].d\"), pick(\"a\"), pick(\"a.n\"), pick(\"a.zz\"), pick(\"a[0]\"), pick(\"\").slice(0, 5)].join(\" ; \")\n";
    assert_eq!(
        run(source, Grants::default()).unwrap(),
        "x ; {\"b c\":[1,{\"d\":\"x\"}],\"n\":null} ; null ; - ; - ; {\"a\":"
    );
}

#[test]
fn a_type_json_cannot_hold_and_a_wrong_pattern_are_found_before_the_run() {
    let one = |body: &str, code: &str| {
        let found = problems(&format!("struct Bad:\n    by: Map[i64, str]\n\nfn main() -> void effects [alloc, network.http]:\n    {body}\n"));
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(found[0].starts_with(code), "{body}: {found:?}");
    };
    one(
        "let a: Result[Bad, str] = from_json[Bad](\"{}\")",
        "type_not_readable",
    );
    one(
        "let a: Result[Fn[i64, i64], str] = from_json[Fn[i64, i64]](\"{}\")",
        "type_not_readable",
    );
    one(
        "let a: Result[Nope, str] = from_json[Nope](\"{}\")",
        "type_not_readable",
    );
    one(
        "let a: Result[i64, str] = from_json[i64](1)",
        "argument_type_mismatch",
    );
    one("let a: Result[i64, str] = from_json[i64]()", "call_arity");
    one("let a: i64 = from_json(\"1\")", "type_argument_needed");
    one("let a: bool = \"x\".matches(\"(\")", "invalid_pattern");
    one("let a: str = time_format(0, \"%q\")", "invalid_layout");
    one(
        "let a: Option[i64] = time_parse(\"\", \"%j\")",
        "invalid_layout",
    );
    let hint = problems("fn main() -> void:\n    http_get(\"x\")\n");
    assert!(hint[0].contains("add `import std.http`"), "{hint:?}");
}

#[test]
fn a_type_that_is_read_round_trips_through_both_syntaxes() {
    let source = "fn main(text: str) -> Result[Map[str, Vec[i64]], str] effects [alloc]:\n    return from_json[Map[str, Vec[i64]]](text)\n";
    let program = parse_human(source).unwrap();
    assert_eq!(crate::format::format_human(&program), source);
    let agent = crate::format::format_agent(&program);
    assert_eq!(
        crate::parser::parse_agent(&agent).unwrap(),
        program,
        "{agent}"
    );
}

#[test]
fn a_plain_runs_clock_moves_on_instead_of_sleeping() {
    let started = std::time::Instant::now();
    let program = checked("fn main() -> i64 effects [clock.read]:\n    let start: i64 = time_now_ms()\n    time_sleep_ms(3600000)\n    return time_now_ms() - start\n");
    let json = crate::interp::run_entry_json(&program, "main", "{}").unwrap();
    assert!(json.contains("\"return\": 3600001"), "{json}");
    assert!(started.elapsed().as_secs() < 60);
}

/// A web server on this machine that gives each request the next answer, and
/// passes on what it was asked.
fn server(answers: Vec<String>) -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tell, asked) = mpsc::channel();
    std::thread::spawn(move || {
        for answer in answers {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                if reader.read_line(&mut head).unwrap_or(0) == 0 {
                    break;
                }
            }
            let length = head
                .to_ascii_lowercase()
                .split("content-length: ")
                .nth(1)
                .and_then(|rest| rest.split("\r\n").next()?.parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let _ = tell.send(format!("{head}{}", String::from_utf8_lossy(&body)));
            let _ = reader
                .get_mut()
                .write_all(answer.replace("PORT", &port.to_string()).as_bytes());
        }
    });
    (port, asked)
}

fn page(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn has_curl() -> bool {
    std::process::Command::new("curl")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

const ASK: &str = "import std.http\n\nfn ask(method: str, url: str, body: str) -> Result[str, str] effects [network.http, alloc]:\n    let page: HttpResponse = http_request(method, url, {\"Authorization\": \"Bearer \\\"t\\\\\", \"X-Two\": \"2\"}, body)?\n    return Ok(f\"{page.status} {page.headers.get_or(\"x-kind\", \"-\")} {page.body}\")\n\n";

#[test]
fn a_request_carries_its_method_headers_and_body_and_the_response_all_of_its_parts() {
    if !has_curl() {
        eprintln!("skipped: no curl");
        return;
    }
    let (port, asked) = server(vec![page(
        "201 Created",
        "X-Kind: made\r\n",
        "ā: \"ok\"\r\n\r\nend",
    )]);
    let source = format!("{ASK}fn main() -> str effects [network.http, alloc]:\n    match ask(\"PUT\", \"http://127.0.0.1:{port}/a?b=[c]&d={{e}}\", \"line\\n\\\"two\\\" \\\\ @x\"):\n        case Ok(said):\n            return said\n        case Err(why):\n            return why\n");
    let granted = |net: String| Grants {
        net: vec![net],
        ..Grants::default()
    };
    let said = run(&source, granted(format!("127.0.0.1:{port}"))).unwrap();
    assert_eq!(said, "201 made ā: \"ok\"\r\n\r\nend");
    let request = asked.recv().unwrap();
    assert!(
        request.starts_with("PUT /a?b=[c]&d={e} HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(
        request.contains("Authorization: Bearer \"t\\\r\n") && request.contains("X-Two: 2\r\n"),
        "{request}"
    );
    assert!(
        request.ends_with("\r\n\r\nline\n\"two\" \\ @x"),
        "{request}"
    );
    // Not granted: the run stops, and nothing is asked.
    let error = run(&source, granted("example.com".to_string())).unwrap_err();
    assert!(
        error.contains("net_denied") && error.contains("--allow net:127.0.0.1"),
        "{error}"
    );
}

#[test]
fn a_redirect_is_followed_only_where_the_run_may_go_and_leaves_secrets_behind() {
    if !has_curl() {
        eprintln!("skipped: no curl");
        return;
    }
    let source = |port: u16| {
        format!("{ASK}fn main() -> str effects [network.http, alloc]:\n    match ask(\"POST\", \"http://127.0.0.1:{port}/start\", \"body\"):\n        case Ok(said):\n            return said\n        case Err(why):\n            return why\n")
    };
    let to = |location: &str| page("302 Found", &format!("Location: {location}\r\n"), "");
    // `localhost` is another host than `127.0.0.1`, on the same server.
    let (port, asked) = server(vec![
        to("/next"),
        to("http://localhost:PORT/last"),
        page("200 OK", "", "there"),
    ]);
    let both = Grants {
        net: vec!["127.0.0.1".into(), "localhost".into()],
        ..Grants::default()
    };
    assert_eq!(run(&source(port), both).unwrap(), "200 - there");
    let requests = asked.iter().take(3).collect::<Vec<_>>();
    assert!(
        requests[0].starts_with("POST /start ") && requests[0].ends_with("body"),
        "{requests:?}"
    );
    assert!(
        requests[1].starts_with("GET /next ") && requests[1].contains("Authorization"),
        "{requests:?}"
    );
    assert!(
        requests[2].starts_with("GET /last ")
            && !requests[2].contains("Authorization")
            && requests[2].contains("X-Two"),
        "{requests:?}"
    );

    let (port, _asked) = server(vec![to("http://localhost:PORT/last")]);
    let one = Grants {
        net: vec!["127.0.0.1".into()],
        ..Grants::default()
    };
    let error = run(&source(port), one).unwrap_err();
    assert!(error.contains("may not reach localhost"), "{error}");

    let (port, _asked) = server(vec![to("/start"); 6]);
    let one = Grants {
        net: vec!["127.0.0.1".into()],
        ..Grants::default()
    };
    assert!(run(&source(port), one)
        .unwrap()
        .contains("more than 5 redirects"));
}

#[test]
fn an_address_or_header_that_could_mislead_is_refused() {
    let ask = |url: &str, header: &str| {
        run(
            &format!("import std.http\n\nfn main() -> str effects [network.http, alloc]:\n    match http_request(\"GET\", {}, {{{}: \"v\"}}, \"\"):\n        case Ok(page):\n            return page.body\n        case Err(why):\n            return why\n", crate::json::string(url), crate::json::string(header)),
            Grants { net: vec!["good.example".into()], ..Grants::default() },
        )
    };
    for url in [
        "file:///etc/passwd",
        "good.example",
        "http://good.example\r\nHost: evil/",
        "http://good.example@evil.example/",
        "http://good.example:x/",
        "http:///path",
    ] {
        let said = ask(url, "X").unwrap();
        assert!(said.contains("is not a web address"), "{url}: {said}");
    }
    for url in [
        "http://evil.example/",
        "http://evil.example\\@good.example/",
        "http://good.example.evil.example/",
    ] {
        assert!(ask(url, "X").unwrap_err().contains("net_denied"), "{url}");
    }
    assert!(ask("http://good.example/", "X\r\nY")
        .unwrap()
        .contains("not a header"));
}

#[test]
fn a_program_is_run_with_its_arguments_as_they_are_and_without_the_runs_secrets() {
    // This test binary answers for the program: `--list` prints and ends.
    let program = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let source = |argument: &str| {
        format!("import std.process\n\nfn main() -> str effects [process.run, alloc]:\n    match run_program(\"{program}\", [\"{argument}\", \"--exact\", \"no such test; echo $HOME\"]):\n        case Ok(done):\n            return f\"{{done.status}} {{done.out.contains(\"0 tests\")}} {{done.err.is_empty()}}\"\n        case Err(why):\n            return why\n")
    };
    let may = |run: &str| Grants {
        run: vec![run.to_string()],
        ..Grants::default()
    };
    assert_eq!(
        run(&source("--list"), may(&program)).unwrap(),
        "0 true true"
    );
    let failed = run(&source("--no-such-option"), may(&program)).unwrap();
    assert!(
        !failed.starts_with("0 ") && failed.ends_with(" false false"),
        "{failed}"
    );
    let error = run(&source("--list"), may("git")).unwrap_err();
    assert!(
        error.contains("program_denied") && error.contains("--allow run:"),
        "{error}"
    );
    let missing = "import std.process\n\nfn main() -> str effects [process.run, alloc]:\n    match run_program(\"no-such-program-here\", []):\n        case Ok(done):\n            return done.out\n        case Err(why):\n            return why\n";
    assert_eq!(
        run(missing, may("no-such-program-here")).unwrap(),
        "no-such-program-here: not found"
    );
}

#[test]
fn patterns_and_dates_are_methods_and_built_ins() {
    let source = "fn main() -> str effects [alloc]:\n    let text: str = \"Ana <ana@x.lv>, Jo <jo@y.lv>\"\n    let groups: Vec[str] = option_unwrap(text.match_groups(\"(\\\\w+) <(\\\\w+)@\"))\n    let when: i64 = option_unwrap(time_parse(\"2026-12-26 17:03\", \"%Y-%m-%d %H:%M\"))\n    return [text.match_all(\"\\\\w+@\\\\w+\").join(\"+\"), groups.join(\"/\"), unwrap_or(text.match_first(\"z+\"), \"none\"), text.match_replace(\"<(.+?)@.+?>\", \"$1\"), f\"{text.matches(\"^Ana\")}\", time_format(when, \"%d.%m.%Y %a\")].join(\" | \")\n";
    assert_eq!(
        run(source, Grants::default()).unwrap(),
        "ana@x+jo@y | Ana <ana@/Ana/ana | none | Ana ana, Jo jo | true | 26.12.2026 Sat"
    );
}
