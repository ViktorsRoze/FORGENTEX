// `fgx notebook render`: a notebook run as one self-contained HTML page, and
// the markdown that renders its prose.
//
// The page is read by people reviewing what a notebook did, so the tests hold
// it to what a reviewer relies on: the outcome first, every status named in
// words and not only colour, nothing from a cell able to inject markup, and
// the same page from the same run.

use crate::interp::notebook::run_notebook;
use crate::interp::notebook_html::PageForm;
use crate::markdown::to_html;
use crate::parser::parse_human;

fn page(source: &str, form: PageForm) -> String {
    let program = parse_human(source).expect("source should parse");
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    run_notebook(&program).to_html(&program, "notes/review.fgx", form)
}

#[test]
fn markdown_renders_the_blocks_a_notebook_uses() {
    let html = to_html(
        "# Title\n\nOne line\nand its continuation.\n\n- first\n- second\n  continued\n\n1. one\n2. two\n\n> quoted\n\n```fgx\nlet x: i64 = 1\n```\n\n---\n",
    );
    assert_eq!(
        html,
        "<h1>Title</h1>\n<p>One line and its continuation.</p>\n<ul>\n<li>first</li>\n<li>second continued</li>\n</ul>\n<ol>\n<li>one</li>\n<li>two</li>\n</ol>\n<blockquote>\n<p>quoted</p>\n</blockquote>\n<pre><code class=\"language-fgx\">let x: i64 = 1</code></pre>\n<hr>\n"
    );
}

#[test]
fn markdown_inline_marks_hug_their_text_and_code_is_literal() {
    assert_eq!(
        to_html("**bold**, *em*, _em_, `a *b* <c>`, snake_case_name, 2 * 3 * 4"),
        "<p><strong>bold</strong>, <em>em</em>, <em>em</em>, <code>a *b* &lt;c&gt;</code>, snake_case_name, 2 * 3 * 4</p>\n"
    );
}

#[test]
fn markdown_escapes_markup_and_keeps_only_safe_links() {
    let html = to_html(
        "<script>alert(1)</script> [docs](https://example.com/a_(b)) [up](../readme.md) [top](#intro) [x](javascript:alert(1)) [y](JavaScript:void(0)) [z](//evil.example) [q](a \"b)",
    );
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"https://example.com/a_(b)\">docs</a>"),
        "{html}"
    );
    assert!(html.contains("<a href=\"../readme.md\">up</a>"), "{html}");
    assert!(html.contains("<a href=\"#intro\">top</a>"), "{html}");
    // A refused link keeps its words and loses its target, whole.
    assert!(html.contains(" x y z "), "{html}");
    assert!(!html.contains("javascript"), "{html}");
    assert!(!html.contains("JavaScript"), "{html}");
    assert!(!html.contains("evil"), "{html}");
    assert!(html.contains("<a href=\"a &quot;b\">q</a>"), "{html}");
    assert!(!html.contains("<script"), "{html}");
}

#[test]
fn a_rendered_run_leads_with_its_outcome_and_shows_each_cell() {
    let html = page(
        "cell intro markdown:\n    # Model review\n    Two *models*, one gate.\n\ncell numbers effects [alloc]:\n    bar_chart(\"Severity\", [\"auth\", \"db\"], [4, 2])\n    show(\"done\")\n",
        PageForm::Document,
    );
    assert!(
        html.starts_with("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">"),
        "{html}"
    );
    assert!(html.contains("<title>Model review</title>"), "{html}");
    assert!(
        html.contains("<meta name=\"claude:viewport-fit-sides\" content=\"cover\">"),
        "{html}"
    );
    // Dark is a token swap under the reader's setting or an explicit theme,
    // and an explicit light theme wins over a dark system.
    assert!(html.contains(":root:not([data-theme=\"light\"])"), "{html}");
    assert!(html.contains(":root[data-theme=\"dark\"]"), "{html}");
    assert!(
        html.contains("padding-left: max(16px, env(safe-area-inset-left, 0px))"),
        "{html}"
    );

    let header = html.find("<header class=\"head\">").unwrap();
    let first_cell = html.find("<section").unwrap();
    assert!(header < first_cell, "the outcome comes first");
    assert!(
        html.contains("Forgentex notebook · <code>review.fgx</code>"),
        "{html}"
    );
    assert!(html.contains("<span>1 ran</span>"), "{html}");
    assert!(!html.contains("failed</span>"), "{html}");
    assert!(html.contains("Every code cell ran to its end."), "{html}");

    assert!(html.contains("<section class=\"prose\" id=\"cell-intro\">\n<h1>Model review</h1>\n<p>Two <em>models</em>, one gate.</p>\n</section>"), "{html}");
    assert!(
        html.contains("<section class=\"cell ok\" id=\"cell-numbers\">"),
        "{html}"
    );
    assert!(
        html.contains("<span>Ran</span></span><code class=\"cell-id\">@cell.numbers</code>"),
        "{html}"
    );
    assert!(html.contains("<span class=\"chip\">alloc</span>"), "{html}");
    assert!(html.contains("<summary>Source</summary><div class=\"scroll\"><pre><code>cell numbers effects [alloc]:\n    bar_chart(&quot;Severity&quot;"), "{html}");

    // A chart is its SVG, with its data as a table a reader can open.
    assert!(
        html.contains("<figure class=\"chart\"><div class=\"scroll\"><svg"),
        "{html}"
    );
    assert!(
        html.contains(
            "<details class=\"data\"><summary>Data</summary><div class=\"scroll\"><table>"
        ),
        "{html}"
    );
    assert!(
        html.contains("<th scope=\"col\"></th><th scope=\"col\" class=\"num\">Severity</th>"),
        "{html}"
    );
    assert!(
        html.contains("<tr><td>auth</td><td class=\"num\">4</td></tr>"),
        "{html}"
    );
    assert!(html.contains("<pre class=\"text\">done</pre>"), "{html}");
    assert!(html.ends_with("</main>\n</body>\n</html>\n"), "{html}");
}

#[test]
fn a_failed_run_names_where_it_stopped_and_what_did_not_run() {
    let html = page(
        "cell parse:\n    show(\"<b>raw</b>\")\n    let n: i64 = \"x\".to_int().ok_or(\"not <a> number\")?\n\ncell divide:\n    show(\"never\")\n",
        PageForm::Document,
    );
    // No heading in the notebook: the page is named for its file.
    assert!(html.contains("<title>review</title>"), "{html}");
    assert!(html.contains("<span>0 ran</span>"), "{html}");
    assert!(html.contains("<span>1 stopped</span>"), "{html}");
    assert!(html.contains("<span>1 skipped</span>"), "{html}");
    assert!(
        html.contains("The run stopped at a cell; the cells after it did not run."),
        "{html}"
    );
    assert!(
        html.contains("<section class=\"cell stopped\" id=\"cell-parse\">"),
        "{html}"
    );
    assert!(
        html.contains("<div class=\"callout stopped\" role=\"note\">"),
        "{html}"
    );
    assert!(html.contains("<strong>The cell stopped</strong>"), "{html}");
    assert!(html.contains("not &lt;a&gt; number"), "{html}");
    // What the cell showed before it stopped is still shown, as text.
    assert!(
        html.contains("<pre class=\"text\">&lt;b&gt;raw&lt;/b&gt;</pre>"),
        "{html}"
    );
    assert!(!html.contains("<b>raw"), "{html}");
    assert!(
        html.contains("<section class=\"cell skipped\" id=\"cell-divide\">"),
        "{html}"
    );
    assert!(
        html.contains("<span class=\"chip quiet\">no effects</span>"),
        "{html}"
    );
    assert!(
        html.contains("Not run: an earlier cell stopped the notebook."),
        "{html}"
    );
    assert!(!html.contains("<pre class=\"text\">never</pre>"), "{html}");

    let failed = page(
        "cell divide:\n    let zero: i64 = 0\n    show(10 / zero)\n",
        PageForm::Document,
    );
    assert!(failed.contains("<span>1 failed</span>"), "{failed}");
    assert!(
        failed.contains("<div class=\"callout error\" role=\"note\">"),
        "{failed}"
    );
    assert!(
        failed.contains("<strong>The cell failed</strong><pre>trap: division_by_zero"),
        "{failed}"
    );
}

#[test]
fn a_fragment_is_the_page_without_its_document_wrapper_and_renders_the_same_each_time() {
    let source = "cell intro markdown:\n    # Same page\n\ncell rows effects [alloc]:\n    show([1, 2, 3])\n";
    let fragment = page(source, PageForm::Fragment);
    assert!(
        fragment.starts_with("<title>Same page</title>\n"),
        "{fragment}"
    );
    for wrapper in ["<!doctype", "<html", "<head>", "<body", "</body>"] {
        assert!(!fragment.contains(wrapper), "{wrapper} in {fragment}");
    }
    assert!(fragment.contains("<main class=\"page\">"), "{fragment}");
    assert_eq!(fragment, page(source, PageForm::Fragment));
    let document = page(source, PageForm::Document);
    let body = &document[document.find("<main").unwrap()..document.find("</body>").unwrap()];
    assert!(
        fragment.ends_with(body),
        "the fragment's content is the document's"
    );
}
