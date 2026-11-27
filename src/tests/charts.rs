// Charts: `bar_chart(title, labels, values)` and `line_chart(title, labels,
// series)`.
//
// A chart is a display like any other: its data as JSON, with its SVG and its
// terminal text alongside, all drawn by one implementation so every place a
// notebook is shown agrees.

use crate::chart::{fitted_ticks, format_value, nice_ticks, Chart, ChartKind, Series};
use crate::interp::notebook::run_notebook;
use crate::parser::parse_human;

fn bar(title: &str, labels: &[&str], values: &[f64]) -> Chart {
    Chart {
        kind: ChartKind::Bar,
        title: title.to_string(),
        labels: labels.iter().map(|label| label.to_string()).collect(),
        series: vec![Series {
            name: title.to_string(),
            values: values.to_vec(),
        }],
    }
}

fn codes_and_messages(source: &str) -> Vec<(String, String)> {
    let program = parse_human(source).expect("source should parse");
    crate::typecheck::check(&program)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.message))
        .collect()
}

#[test]
fn scales_are_round_and_bars_include_zero() {
    assert_eq!(nice_ticks(0.0, 4.0), vec![0.0, 1.0, 2.0, 3.0, 4.0]);
    // A bar scale always reaches zero, from either side.
    let mixed = nice_ticks(-3.0, 7.0);
    assert!(
        mixed.contains(&0.0) && mixed[0] <= -3.0 && *mixed.last().unwrap() >= 7.0,
        "{mixed:?}"
    );
    // A line scale fits its values instead of reaching for zero.
    assert_eq!(
        fitted_ticks(190.5, 360.0),
        vec![150.0, 200.0, 250.0, 300.0, 350.0, 400.0]
    );
    // A flat line still gets a scale with room around it.
    let flat = fitted_ticks(5.0, 5.0);
    assert!(flat[0] < 5.0 && *flat.last().unwrap() > 5.0, "{flat:?}");
}

#[test]
fn values_read_compactly() {
    for (value, text) in [
        (4.0, "4"),
        (0.25, "0.25"),
        (1234.0, "1.2K"),
        (2_500_000.0, "2.5M"),
        (-1500.0, "-1.5K"),
        (-0.0, "0"),
        (12.5, "12.5"),
    ] {
        assert_eq!(format_value(value), text, "{value}");
    }
}

#[test]
fn a_bar_chart_draws_rounded_bars_from_a_baseline_with_their_values() {
    let svg = bar("Reports", &["auth", "billing"], &[4.0, -1.0]).to_svg();
    // Named for assistive technology, and described.
    assert!(
        svg.contains("role=\"img\"") && svg.contains("aria-label=\"Reports\""),
        "{svg}"
    );
    assert!(
        svg.contains("<title>Reports</title><desc>Bar chart of 2 values</desc>"),
        "{svg}"
    );
    // A 4px rounded data end on each bar, and each bar names its value.
    assert_eq!(svg.matches("A4,4").count(), 4, "{svg}");
    assert!(
        svg.contains("<title>auth: 4</title>") && svg.contains("<title>billing: -1</title>"),
        "{svg}"
    );
    // One series: no legend, since the title names it.
    assert!(!svg.contains("y1=\"44\""), "{svg}");
    // Light and dark from one file.
    assert!(
        svg.contains("prefers-color-scheme: dark") && svg.contains(".vscode-dark .fgx-chart"),
        "{svg}"
    );
}

#[test]
fn a_line_chart_has_a_legend_and_labels_its_line_ends() {
    let chart = Chart {
        kind: ChartKind::Line,
        title: "Latency".to_string(),
        labels: ["mon", "tue", "wed"]
            .iter()
            .map(|day| day.to_string())
            .collect(),
        series: vec![
            Series {
                name: "claude".to_string(),
                values: vec![210.0, 190.0, 230.0],
            },
            Series {
                name: "local".to_string(),
                values: vec![340.0, 360.0, 310.0],
            },
        ],
    };
    let svg = chart.to_svg();
    assert_eq!(svg.matches("<polyline").count(), 2, "{svg}");
    assert!(svg.contains("y1=\"44\""), "a legend for two series: {svg}");
    assert!(
        svg.contains(">claude</text>") && svg.contains(">local</text>"),
        "{svg}"
    );
    // Ringed end-dots, in the surface colour.
    assert_eq!(svg.matches("ring\"").count(), 2, "{svg}");
    let text = chart.to_text();
    assert!(text.starts_with("Latency\n"), "{text}");
    assert!(
        text.contains("claude  ") && text.contains("190–230"),
        "{text}"
    );
}

#[test]
fn chart_text_is_escaped_and_long_labels_are_shortened_not_clipped() {
    let long = "a-service-name-that-goes-on-for-a-very-long-time";
    let svg = bar(
        "<b>&</b>",
        &[long, "b", "c", "d", "e", "f", "g", "h"],
        &[1.0; 8],
    )
    .to_svg();
    assert!(
        svg.contains("&lt;b&gt;&amp;&lt;/b&gt;") && !svg.contains("<b>"),
        "{svg}"
    );
    assert!(
        svg.contains('…') && !svg.contains(&format!(">{long}<")),
        "{svg}"
    );
}

#[test]
fn a_chart_cell_displays_its_data_svg_and_text() {
    let program = parse_human(
        "cell c effects [alloc]:\n    bar_chart(\"Severity\", [\"auth\", \"db\"], [4, 2])\n    let series: Map[str, Vec[f64]] = map_new()\n    series.set(\"a\", [1.0, 2.0])\n    line_chart(\"Trend\", [\"x\", \"y\"], series)\n",
    )
    .unwrap();
    let found = crate::typecheck::check(&program);
    assert!(found.is_empty(), "{found:?}");
    let run = run_notebook(&program);
    assert_eq!(run.cells[0].status, "ok", "{run:?}");
    let outputs = &run.cells[0].outputs;
    assert_eq!(outputs.len(), 2);
    assert_eq!(outputs[0].mime, "application/vnd.forgentex.chart+json");
    assert!(
        outputs[0]
            .data
            .starts_with("{\"kind\": \"bar\", \"title\": \"Severity\""),
        "{}",
        outputs[0].data
    );
    let also = outputs[0]
        .also
        .iter()
        .map(|display| display.mime.as_str())
        .collect::<Vec<_>>();
    assert_eq!(also, vec!["image/svg+xml", "text/plain"]);
    assert!(run
        .to_json()
        .contains("\"also\": [{\"mime\": \"image/svg+xml\""));
    assert!(
        run.to_text()
            .contains("auth  ██████████████████████████████ 4"),
        "{}",
        run.to_text()
    );
}

#[test]
fn a_chart_is_checked_for_a_title_labels_and_numbers() {
    for (call, ending) in [
        (
            "bar_chart(1, [\"a\"], [1])",
            "title must be a str, not an integer literal",
        ),
        (
            "bar_chart(\"t\", [1, 2], [1, 2])",
            "labels must be a list of str, not a list of integer literals",
        ),
        (
            "bar_chart(\"t\", [\"a\"], [\"x\"])",
            "values must be a list of numbers, not Vec[str]",
        ),
    ] {
        let found = codes_and_messages(&format!("cell c effects [alloc]:\n    {call}\n"));
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert_eq!(found[0].0, "argument_type_mismatch", "{call}");
        assert!(found[0].1.ends_with(ending), "{call}: {found:?}");
    }
    // A map of series is a line chart's alone.
    let found = codes_and_messages(
        "cell c effects [alloc]:\n    let m: Map[str, Vec[f64]] = map_new()\n    bar_chart(\"t\", [\"a\"], m)\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_chart_whose_shape_does_not_fit_stops_the_cell() {
    let short = parse_human("cell c effects [alloc]:\n    bar_chart(\"t\", [\"a\", \"b\"], [1])\n")
        .unwrap();
    let run = run_notebook(&short);
    assert_eq!(run.cells[0].status, "error");
    assert!(
        run.cells[0]
            .error
            .as_deref()
            .unwrap()
            .contains("chart_shape"),
        "{run:?}"
    );

    let mut source =
        "cell c effects [alloc]:\n    let m: Map[str, Vec[f64]] = map_new()\n".to_string();
    for index in 0..9 {
        source.push_str(&format!("    m.set(\"s{index}\", [1.0])\n"));
    }
    source.push_str("    line_chart(\"t\", [\"x\"], m)\n");
    let run = run_notebook(&parse_human(&source).unwrap());
    assert_eq!(run.cells[0].status, "error");
    assert!(
        run.cells[0]
            .error
            .as_deref()
            .unwrap()
            .contains("at most 8 series"),
        "{run:?}"
    );
}
