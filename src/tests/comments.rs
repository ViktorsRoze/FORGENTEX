//! `fgx fmt` keeps a file's comments, in either syntax.

use crate::comments::{render, Syntax};
use crate::parser::{parse_agent, parse_human};

fn human(source: &str) -> String {
    let program = parse_human(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    render(source, Syntax::Human, &program, Syntax::Human)
        .unwrap_or_else(|err| panic!("{err}\n{source}"))
}

fn human_to_agent(source: &str) -> String {
    let program = parse_human(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    render(source, Syntax::Human, &program, Syntax::Agent)
        .unwrap_or_else(|err| panic!("{err}\n{source}"))
}

fn agent(source: &str) -> String {
    let program = parse_agent(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    render(source, Syntax::Agent, &program, Syntax::Agent)
        .unwrap_or_else(|err| panic!("{err}\n{source}"))
}

fn agent_to_human(source: &str) -> String {
    let program = parse_agent(source).unwrap_or_else(|err| panic!("{err}\n{source}"));
    render(source, Syntax::Agent, &program, Syntax::Human)
        .unwrap_or_else(|err| panic!("{err}\n{source}"))
}

/// The human text comes back unchanged, and so does the agent text made from
/// it, and the way back.
fn stays(source: &str) -> String {
    same(&human(source), source);
    let dense = human_to_agent(source);
    same(&agent(&dense), &dense);
    same(&agent_to_human(&dense), source);
    dense
}

/// Two texts are equal, or the panic shows the first lines that are not.
fn same(left: &str, right: &str) {
    if left == right {
        return;
    }
    let (left, right) = (left.lines(), right.lines());
    let at = left
        .clone()
        .zip(right.clone())
        .take_while(|(left, right)| left == right)
        .count();
    let near = |lines: std::str::Lines| {
        let from = at.saturating_sub(2);
        lines.skip(from).take(6).collect::<Vec<_>>().join("\n")
    };
    panic!(
        "line {}:\n{}\n--- wanted\n{}",
        at + 1,
        near(left),
        near(right)
    );
}

#[test]
fn comments_stay_where_they_are_in_a_function() {
    let dense = stays(
        "\
# What this file is for.

# Counts.
fn count(n: i64) -> i64:  # by one
    # start
    let total: i64 = 0

    # the loop
    for i in 0 .. n:
        total += 1  # one more
        # end of the loop
    # which way
    if total > 1:
        return total
        # end of then
    # about else
    else:
        return 0
    # end of count
",
    );
    assert_eq!(
        dense,
        "\
# What this file is for.

# Counts.
F count(n i64) -> i64 {  # by one
  # start
  LET total: i64 = 0

  # the loop
  FOR i 0 n {
    SET total += 1  # one more
    # end of the loop
  }
  # which way
  IF total > 1 {
    R total
    # end of then
  }
  # about else
  EL {
    R 0
  }
  # end of count
}
"
    );
}

#[test]
fn a_struct_opens_up_in_the_agent_view_when_a_field_has_a_comment() {
    let dense = stays(
        "\
# A place.
struct Place:  # on earth
    name: str
    @deprecated
    height: i64  # metres
    # nothing else


struct Plain:
    a: i64
    b: i64


enum Shape:
    # no size
    Dot
    Circle(i64)  # radius
",
    );
    assert_eq!(
        dense,
        "\
# A place.
S Place {  # on earth
  name str
  height i64 @deprecated  # metres
  # nothing else
}


S Plain { a i64; b i64 }


EN Shape {
  # no size
  Dot
  Circle(i64)  # radius
}
"
    );
}

#[test]
fn the_agent_view_reads_fields_written_one_per_line() {
    let one = "S P { a i64; b [u8;4] }\n\n\nEN E { A; B(i64) }\n";
    for many in [
        "S P {\n  a i64\n  b [u8; 4]\n}\nEN E {\n  A\n  B(i64)\n}\n",
        "S P { a i64;\n  b [u8; 4] }\nEN E { # c\n  A; B(i64) # d\n}\n",
    ] {
        let program = parse_agent(many).unwrap();
        assert_eq!(crate::format::format_agent(&program), one);
    }
}

#[test]
fn comments_around_foreign_code_and_sections_are_ours_and_those_inside_are_not() {
    stays(
        "\
# before
foreign f python version \"3.13\" effects [alloc]:
    input x: i64  # in
    # about the output
    output y: i64
    code:  # python
        def f(x):
            # theirs
            return x
    # after the code


# before the data
data rows csv:
    content:
        a,b # theirs

cell notes markdown:
    # theirs


cell sum:
    show(1)  # one
    # done

# The end.
",
    );
}

#[test]
fn traits_and_impls_may_have_comments_and_blank_lines() {
    let source = "\
trait Area:
    # the size

    requires area(self: &Self) -> i64
    # one more
    requires name(self: &Self) -> str
";
    let program = parse_human(source).unwrap();
    assert_eq!(program.items.len(), 1);
    stays(source);
}

#[test]
fn comments_inside_a_line_that_goes_on_move_above_it() {
    let source = "\
fn f() -> i64:
    let xs: Vec[i64] = [
        1,  # one
        # two is next
        2,
    ]  # both
    let s: str = \"\"\"
        a # text
        \"\"\"  # after the text
    return xs[0]
";
    assert_eq!(
        human(source),
        "\
fn f() -> i64:
    # one
    # two is next
    let xs: Vec[i64] = [1, 2]  # both
    let s: str = \"a # text\"  # after the text
    return xs[0]
"
    );
}

#[test]
fn a_quote_mark_or_a_hash_in_the_wrong_place_changes_nothing() {
    stays(
        "\
fn f() -> str:
    let a: str = \"x # y\"  # \"quoted # hash\"
    # ends with \"\"\"
    let b: str = f\"{a:#>6}\"  # say \"\"\"
    return b
",
    );
}

#[test]
fn a_file_of_comments_alone_is_kept() {
    let source = "# one\n\n#two\n";
    assert_eq!(human(source), source);
}

#[test]
fn a_changed_program_keeps_the_comments_of_what_is_left() {
    let source = "\
# about a
fn a() -> i64:
    return 1  # one


# about b
fn b() -> i64:
    let x: i64 = 1
    return x  # x
";
    let mut program = parse_human(source).unwrap();
    let added = parse_human("fn c() -> i64:\n    return 3\n").unwrap();
    program.items.insert(1, added.items[0].clone());
    let text = render(source, Syntax::Human, &program, Syntax::Human).unwrap();
    assert_eq!(
        text,
        "\
# about a
fn a() -> i64:
    return 1  # one


fn c() -> i64:
    return 3


# about b
fn b() -> i64:
    let x: i64 = 1
    return x  # x
"
    );
}

/// Every example, with a comment above, beside, and after every line of code.
#[test]
fn every_example_keeps_a_comment_at_every_line() {
    let mut pending = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples")];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "fgx") {
                files.push(path);
            }
        }
    }
    assert!(files.len() > 150, "{} examples", files.len());
    let mut failures = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let Ok(program) = parse_human(&source) else {
            continue;
        };
        let plain = crate::format::format_human(&program);
        let source = crate::comments::commented_everywhere(&plain, Syntax::Human);
        let result = std::panic::catch_unwind(|| {
            stays(&source);
            let dense = crate::comments::commented_everywhere(
                &crate::format::format_agent(&program),
                Syntax::Agent,
            );
            same(&agent(&dense), &dense);
            agent_to_human(&dense);
        });
        if result.is_err() {
            failures.push(path.display().to_string());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
