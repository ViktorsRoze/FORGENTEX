// `fgx read --session`: a file read again shows only what changed, exactly as
// it is on disk, so an agent can keep editing it by replacing text.

use std::path::Path;

use crate::read_session::ReadSession;
use crate::source_slices::{item_slices, ItemSlice};

const SOURCE: &str = "# Reports, and how bad they are.\n\nstruct Report:\n    severity: i64\n\n# A level a report can reach.\n@copy\nstruct Level:\n    n: i64\n\nfn bump(n: i64) -> i64:\n    # one more\n    return n + 1\n";

fn slices(source: &str) -> Vec<ItemSlice> {
    item_slices(Path::new("x.fgx"), source).expect("source should parse")
}

#[test]
fn slices_join_back_into_the_file_byte_for_byte() {
    for source in [SOURCE.to_string(), SOURCE.replace('\n', "\r\n")] {
        let joined = slices(&source)
            .iter()
            .map(|slice| slice.text.as_str())
            .collect::<String>();
        assert_eq!(joined, source);
    }
}

#[test]
fn a_comment_above_an_item_travels_with_it() {
    let cut = slices(SOURCE);
    let starts = cut
        .iter()
        .map(|slice| (slice.id.as_str(), slice.start_line))
        .collect::<Vec<_>>();
    // The file's opening comment belongs to the first item.
    assert_eq!(
        starts,
        vec![
            ("@struct.Report", 1),
            ("@struct.Level", 6),
            ("@function.bump", 11)
        ]
    );
    assert!(cut[1]
        .text
        .starts_with("# A level a report can reach.\n@copy\nstruct Level:\n"));
    // A comment inside a body stays in its body.
    assert!(cut[2].text.contains("    # one more\n"));
}

#[test]
fn the_first_read_is_the_file_and_a_second_says_nothing_changed() {
    let mut session = ReadSession::default();
    assert_eq!(session.read("x.fgx", &slices(SOURCE), false), SOURCE);
    assert_eq!(
        session.read("x.fgx", &slices(SOURCE), false),
        "no changes since the last read\n"
    );
    // Starting over shows everything again.
    assert_eq!(session.read("x.fgx", &slices(SOURCE), true), SOURCE);
}

#[test]
fn a_changed_item_is_shown_whole_and_the_rest_named_in_order() {
    let mut session = ReadSession::default();
    session.read("x.fgx", &slices(SOURCE), false);
    let edited = SOURCE.replace("    n: i64\n", "    n: u8\n");
    assert_eq!(
        session.read("x.fgx", &slices(&edited), false),
        "unchanged: @struct.Report\n# A level a report can reach.\n@copy\nstruct Level:\n    n: u8\n\nunchanged: @function.bump\n"
    );
    // What was shown is now what the reader has.
    assert_eq!(
        session.read("x.fgx", &slices(&edited), false),
        "no changes since the last read\n"
    );
}

#[test]
fn new_items_are_shown_and_removed_ones_named() {
    let mut session = ReadSession::default();
    session.read("x.fgx", &slices(SOURCE), false);
    let edited = SOURCE.replace(
        "fn bump(n: i64) -> i64:\n    # one more\n    return n + 1\n",
        "fn drop(n: i64) -> i64:\n    return n - 1\n",
    );
    assert_eq!(
        session.read("x.fgx", &slices(&edited), false),
        "unchanged: @struct.Report @struct.Level\nfn drop(n: i64) -> i64:\n    return n - 1\nremoved: @function.bump\n"
    );
}

#[test]
fn a_reordered_file_is_not_reported_unchanged() {
    let mut session = ReadSession::default();
    let a = "fn a() -> i64:\n    return 1\n\n";
    let b = "fn b() -> i64:\n    return 2\n\n";
    let c = "fn c() -> i64:\n    return 3\n";
    session.read("x.fgx", &slices(&format!("{a}{b}{c}")), false);
    // Every item's text is as it was; only the order moved, and the reader
    // is told the new order.
    assert_eq!(
        session.read("x.fgx", &slices(&format!("{b}{a}{c}")), false),
        "unchanged: @function.b @function.a @function.c\n"
    );
}

#[test]
fn files_are_tracked_apart_and_a_session_survives_a_save() {
    let path =
        std::env::temp_dir().join(format!("forgentex_read_session_{}.txt", std::process::id()));
    let mut session = ReadSession::default();
    session.read("a.fgx", &slices(SOURCE), false);
    session.save(&path).unwrap();
    let mut reloaded = ReadSession::load(&path).unwrap();
    assert_eq!(reloaded, session);
    assert_eq!(
        reloaded.read("a.fgx", &slices(SOURCE), false),
        "no changes since the last read\n"
    );
    // Another file has not been shown yet.
    assert_eq!(reloaded.read("b.fgx", &slices(SOURCE), false), SOURCE);
    let _ = std::fs::remove_file(&path);
    // A session that does not exist yet is empty, and a stranger's file is refused.
    assert_eq!(ReadSession::load(&path).unwrap(), ReadSession::default());
    std::fs::write(&path, "not a session\n").unwrap();
    assert!(ReadSession::load(&path).is_err());
    let _ = std::fs::remove_file(&path);
}
