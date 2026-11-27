// Text blocks: a string of several lines, written as its lines.
//
// A prompt, a template, or a message of several lines used to be one string
// of `\n` escapes. A text block opens with a `"""` that ends its line and
// closes at a line that starts with `"""`; the closing one's indentation is
// taken from every line, so the block is indented with its code.

use crate::interp::run_entry_json;
use crate::parser::{parse_agent, parse_human};

const PROGRAM: &str = "\
fn letter(name: str) -> str:
    let body: str = \"\"\"
        Dear \"friend\",
          indented line
        a \\ backslash

        last
        \"\"\"
    return body + \"|\" + name


fn pair() -> str:
    return join_two(
        \"\"\"
        first
        \"\"\",
        \"second\",
    )


fn join_two(a: str, b: str) -> str:
    return a + \"+\" + b
";

#[test]
fn a_text_block_is_its_lines_without_the_closing_indentation() {
    let program = parse_human(PROGRAM).expect("program should parse");
    assert!(crate::typecheck::check(&program).is_empty());
    let report = run_entry_json(&program, "letter", "{\"args\": {\"name\": \"ada\"}}").unwrap();
    // Quotes and backslashes are the text's own; the closing `\"\"\"`'s eight
    // spaces are taken from each line, and a line indented deeper keeps the
    // rest.
    assert!(
        report.contains(
            r#""return": "Dear \"friend\",\n  indented line\na \\ backslash\n\nlast|ada""#
        ),
        "{report}"
    );
    // Inside a call written over lines, a block is one argument.
    let report = run_entry_json(&program, "pair", "{\"args\": {}}").unwrap();
    assert!(report.contains("\"return\": \"first+second\""), "{report}");
}

#[test]
fn a_text_block_is_written_back_as_one_and_is_a_string_underneath() {
    let program = parse_human(PROGRAM).unwrap();
    let human = crate::format::format_human(&program);
    assert!(
        human.contains("    let body: str = \"\"\"\n        Dear \"friend\",\n          indented line\n        a \\ backslash\n\n        last\n        \"\"\"\n"),
        "{human}"
    );
    // A block nested in a call is written as the string it is.
    assert!(
        human.contains("return join_two(\"first\", \"second\")"),
        "{human}"
    );
    assert_eq!(
        crate::format::format_human(&parse_human(&human).unwrap()),
        human,
        "formatting is stable"
    );
    let agent = crate::format::format_agent(&program);
    assert!(
        agent.contains(
            r#"LET body: str = "Dear \"friend\",\n  indented line\na \\ backslash\n\nlast""#
        ),
        "{agent}"
    );
    let reparsed = parse_agent(&agent).unwrap();
    assert_eq!(program.to_canonical_json(), reparsed.to_canonical_json());
    // A string of one line stays a literal, and so does text a block cannot
    // hold exactly.
    let tabbed = parse_human("fn f() -> str:\n    return \"a\\tb\\nc\"\n").unwrap();
    assert!(crate::format::format_human(&tabbed).contains("return \"a\\tb\\nc\""));
}

#[test]
fn a_text_block_left_open_is_reported() {
    let error = parse_human(
        "fn f() -> str:\n    let s: str = \"\"\"\n        never closed\n    return s\n",
    )
    .unwrap_err();
    assert!(
        error.contains("a text block opens with a `\"\"\"` that ends its line, and closes at a line that starts with `\"\"\"`"),
        "{error}"
    );
}

#[test]
fn a_call_of_one_text_argument_keeps_its_block() {
    let source = "fn f() -> void effects [io.write]:\n    println(\"\"\"\n        one\n        two\n        \"\"\")\n";
    let program = parse_human(source).unwrap();
    assert_eq!(crate::format::format_human(&program), source);
    let report = run_entry_json(&program, "f", "{\"args\": {}}").unwrap();
    assert!(report.contains("\"stdout\": \"one\\ntwo\\n\""), "{report}");
}

#[test]
fn a_text_blocks_lines_are_not_lexed_as_code() {
    let lexed = crate::lexer::lex("letter.fgx", PROGRAM);
    assert!(lexed.diagnostics.is_empty(), "{:?}", lexed.diagnostics);
}
