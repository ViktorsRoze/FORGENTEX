// `show_media(title, mime, bytes)`: pictures, sound, video, 3D models, and
// pages in a notebook, checked against their type before they are shown.

use crate::interp::notebook::{run_notebook, NotebookRun};
use crate::interp::notebook_html::PageForm;
use crate::media::{Media, MAX_BYTES, TYPES};
use crate::parser::parse_human;

fn run(source: &str) -> NotebookRun {
    let program = parse_human(source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    run_notebook(&program)
}

const STAR: &str = "data star svg:\n    content:\n        <svg xmlns=\"http://www.w3.org/2000/svg\"><script>x</script></svg>\n\ncell c effects [alloc]:\n    show_media(\"A </script> star\", \"image/svg+xml\", section_bytes(\"@data.star\"))\n";

#[test]
fn a_display_carries_the_bytes_and_a_line_for_a_terminal() {
    let result = run(STAR);
    let shown = &result.cells[0].outputs[0];
    assert_eq!(shown.mime, "application/vnd.forgentex.media+json");
    assert!(
        shown.data.contains("\"mime\": \"image/svg+xml\""),
        "{}",
        shown.data
    );
    assert!(
        shown.data.contains("\"base64\": \"PHN2Zy"),
        "{}",
        shown.data
    );
    let text = result.to_text();
    assert!(text.contains("star: image/svg+xml, "), "{text}");
}

#[test]
fn a_page_carries_the_viewer_only_when_it_shows_media_and_no_markup_gets_in() {
    let program = parse_human(STAR).unwrap();
    let page = run_notebook(&program).to_html(&program, "s.fgx", PageForm::Document);
    assert!(page.contains("data-fgx-media") && page.contains("mountAll();"));
    assert!(page.contains("A \\u003c/script> star"));
    assert!(!page.contains("A </script>"));
    // The display's JSON and the viewer: what opens a script closes it.
    assert_eq!(page.matches("</script>").count(), 2);
    let plain = parse_human("cell c effects [alloc]:\n    show(1)\n").unwrap();
    let page = run_notebook(&plain).to_html(&plain, "p.fgx", PageForm::Document);
    assert!(!page.contains("<script"));
}

#[test]
fn bytes_must_be_what_they_are_called() {
    let wav = [b"RIFF".as_slice(), &[0; 4], b"WAVE"].concat();
    let mut stl = vec![0u8; 84 + 50];
    stl[80] = 1;
    for (mime, bytes) in [
        ("image/png", b"\x89PNG\r\n\x1a\n..".to_vec()),
        ("audio/wav", wav.clone()),
        ("model/stl", stl.clone()),
        ("model/stl", b"solid s\nendsolid s".to_vec()),
        ("model/obj", b"v 0 0 0\nf 1 1 1\n".to_vec()),
        ("text/html", b"<p>hi</p>".to_vec()),
        ("application/pdf", b"%PDF-1.7".to_vec()),
        ("application/json", b"{\"a\": [1]}".to_vec()),
        ("text/csv", b"a,b\n1,2\n".to_vec()),
        ("text/x-latex", b"x^2".to_vec()),
        (
            "application/vnd.forgentex.graph+json",
            b"{\"nodes\": [], \"edges\": []}".to_vec(),
        ),
        (
            "application/vnd.forgentex.chart+json",
            b"{\"labels\": [], \"series\": []}".to_vec(),
        ),
    ] {
        assert!(Media::new("t", mime, bytes).is_ok(), "{mime}");
    }
    assert_eq!(
        Media::new("t", "image/png", wav).unwrap_err().0,
        "media_format"
    );
    stl.pop();
    assert_eq!(
        Media::new("t", "model/stl", stl).unwrap_err().0,
        "media_format"
    );
    assert_eq!(
        Media::new("t", "model/obj", b"v 0 0 0".to_vec())
            .unwrap_err()
            .0,
        "media_format"
    );
    for mime in TYPES {
        assert_eq!(
            Media::new("t", mime, Vec::new()).unwrap_err().0,
            "media_format",
            "{mime}"
        );
    }
    // An Office file is a zip; which one shows in the part it holds.
    let word = b"PK\x03\x04..word/document.xml".to_vec();
    let office = "application/vnd.openxmlformats-officedocument";
    assert!(Media::new(
        "t",
        &format!("{office}.wordprocessingml.document"),
        word.clone()
    )
    .is_ok());
    assert!(Media::new("t", &format!("{office}.spreadsheetml.sheet"), word).is_err());
    assert!(Media::new("t", "application/json", b"{".to_vec()).is_err());
    let (code, message) = Media::new("t", "application/zip", vec![1]).unwrap_err();
    assert!(
        code == "media_type" && message.contains("image/png"),
        "{message}"
    );
    assert_eq!(
        Media::new("t", "image/bmp", vec![0; MAX_BYTES + 1])
            .unwrap_err()
            .0,
        "media_size"
    );
}

#[test]
fn a_cell_that_shows_the_wrong_bytes_fails_and_says_so() {
    let result = run(
        "cell c effects [alloc]:\n    show_media(\"Song\", \"audio/wav\", str_bytes(\"la la\"))\n",
    );
    let error = result.cells[0].error.clone().unwrap();
    assert!(
        error.contains("media_format") && error.contains("'Song' are not audio/wav"),
        "{error}"
    );
    let program =
        parse_human("cell c effects []:\n    show_media(\"Song\", \"audio/wav\", \"la\")\n")
            .unwrap();
    assert!(!crate::typecheck::check(&program).is_empty());
}
