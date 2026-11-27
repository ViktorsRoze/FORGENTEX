//! Charts for notebook output: a chart's data, the SVG it draws, and the text
//! a terminal shows for it.
//!
//! One implementation draws every chart, so the editor, a terminal, and a
//! rendered report show the same picture. The look follows a fixed method:
//! thin marks — bars at most 24px wide with a 4px rounded data end and a
//! square base, 2px lines with round joins and end-dots ringed in the surface
//! colour — hairline solid gridlines, text in ink tokens and never in a series
//! colour, a legend whenever there are two or more series, and categorical
//! hues assigned in a fixed order validated for colour-vision deficiency in
//! both themes. Three of the light hues sit below 3:1 against the surface, so
//! a chart never relies on colour alone: series are named in a legend and at
//! line ends, and the chart's data travels with it as a table.

use std::fmt::Write;

/// The categorical hues, in the order they are assigned. The order is part of
/// the colour-vision safety: adjacent slots stay distinguishable under every
/// common deficiency. A ninth series has no colour; a chart refuses it.
const LIGHT_SERIES: [&str; 8] = [
    "#2a78d6", "#eb6834", "#1baf7a", "#eda100", "#e87ba4", "#008300", "#6250d6", "#e34948",
];
const DARK_SERIES: [&str; 8] = [
    "#3987e5", "#d95926", "#199e70", "#c98500", "#d55181", "#008300", "#9085e9", "#e66767",
];

pub const MAX_SERIES: usize = 8;

const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 320.0;
const LABEL_FONT: f64 = 11.0;
/// Average advance of the sans at 11px, for fitting labels without clipping.
const CHAR_WIDTH: f64 = 6.4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    Bar,
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub kind: ChartKind,
    pub title: String,
    pub labels: Vec<String>,
    pub series: Vec<Series>,
}

impl Chart {
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            ChartKind::Bar => "bar",
            ChartKind::Line => "line",
        }
    }

    /// `{"kind", "title", "labels", "series": [{"name", "values"}]}`: the
    /// chart as data, for anything that reads outputs.
    pub fn to_json(&self) -> String {
        let strings = |items: &[String]| {
            items
                .iter()
                .map(|item| crate::json::string(item))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let series = self
            .series
            .iter()
            .map(|series| {
                format!(
                    "{{\"name\": {}, \"values\": [{}]}}",
                    crate::json::string(&series.name),
                    series
                        .values
                        .iter()
                        .map(|value| json_number(*value))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{{\"kind\": \"{}\", \"title\": {}, \"labels\": [{}], \"series\": [{series}]}}",
            self.kind_name(),
            crate::json::string(&self.title),
            strings(&self.labels)
        )
    }

    /// The chart for a terminal: bars drawn in block characters with their
    /// values, or each line series as a sparkline with its range.
    pub fn to_text(&self) -> String {
        let mut out = format!("{}\n", self.title);
        match self.kind {
            ChartKind::Bar => {
                let values = self
                    .series
                    .first()
                    .map(|series| series.values.as_slice())
                    .unwrap_or(&[]);
                let widest = self
                    .labels
                    .iter()
                    .map(|label| label.chars().count())
                    .max()
                    .unwrap_or(0);
                let peak = values
                    .iter()
                    .fold(0.0_f64, |most, value| most.max(value.abs()));
                for (label, value) in self.labels.iter().zip(values) {
                    let bar = text_bar(value.abs(), peak, 30);
                    let sign = if *value < 0.0 { "-" } else { "" };
                    let _ = writeln!(
                        out,
                        "  {label:<widest$}  {sign}{bar} {}",
                        format_value(*value)
                    );
                }
            }
            ChartKind::Line => {
                let widest = self
                    .series
                    .iter()
                    .map(|series| series.name.chars().count())
                    .max()
                    .unwrap_or(0);
                for series in &self.series {
                    let (low, high) = range(&series.values);
                    let _ = writeln!(
                        out,
                        "  {:<widest$}  {}  {}–{}",
                        series.name,
                        sparkline(&series.values),
                        format_value(low),
                        format_value(high)
                    );
                }
                if let (Some(first), Some(last)) = (self.labels.first(), self.labels.last()) {
                    let _ = writeln!(out, "  {:<widest$}  {first} … {last}", "");
                }
            }
        }
        out.trim_end().to_string()
    }

    /// The chart as a self-contained SVG, light and dark.
    pub fn to_svg(&self) -> String {
        let legend = self.series.len() >= 2;
        // Room under the title, and over the tallest bar for its value.
        let top = match (legend, self.kind) {
            (true, _) => 68.0,
            (false, ChartKind::Bar) => 60.0,
            (false, ChartKind::Line) => 48.0,
        };
        let left = 52.0;
        let bottom = 36.0;
        // Room at the right for direct labels at line ends, when they are drawn.
        let end_labels = self.kind == ChartKind::Line && self.series.len() <= 4;
        let right = if end_labels {
            16.0 + self
                .series
                .iter()
                .map(|series| text_width(&series.name).min(110.0) + 10.0)
                .fold(0.0, f64::max)
        } else {
            20.0
        };
        let plot = Plot {
            left,
            top,
            width: WIDTH - left - right,
            height: HEIGHT - top - bottom,
        };
        let values = self
            .series
            .iter()
            .flat_map(|series| series.values.iter().copied());
        // Bars grow from zero, so their scale includes it; a line is read for
        // its shape, so its scale fits the values.
        let ticks = match self.kind {
            ChartKind::Bar => {
                let (low, high) = values.fold((0.0_f64, 0.0_f64), |(low, high), value| {
                    (low.min(value), high.max(value))
                });
                nice_ticks(low, high)
            }
            ChartKind::Line => {
                let (low, high) = range(&values.collect::<Vec<_>>());
                if low.is_finite() {
                    fitted_ticks(low, high)
                } else {
                    nice_ticks(0.0, 1.0)
                }
            }
        };
        let (domain_low, domain_high) = (ticks[0], *ticks.last().unwrap());
        let y = |value: f64| {
            plot.top + plot.height - (value - domain_low) / (domain_high - domain_low) * plot.height
        };

        let mut svg = String::new();
        let summary = match self.kind {
            ChartKind::Bar => format!("Bar chart of {} values", self.labels.len()),
            ChartKind::Line => format!(
                "Line chart of {} over {} points",
                self.series
                    .iter()
                    .map(|series| series.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                self.labels.len()
            ),
        };
        let _ = write!(
            svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" class=\"fgx-chart\" viewBox=\"0 0 {WIDTH} {HEIGHT}\" width=\"{WIDTH}\" height=\"{HEIGHT}\" role=\"img\" aria-label=\"{}\">",
            xml(&self.title)
        );
        let _ = write!(
            svg,
            "<title>{}</title><desc>{}</desc>",
            xml(&self.title),
            xml(&summary)
        );
        svg.push_str(&style());
        let _ = write!(
            svg,
            "<rect class=\"surface\" width=\"{WIDTH}\" height=\"{HEIGHT}\" rx=\"8\"/>"
        );
        let _ = write!(
            svg,
            "<text class=\"ink\" x=\"16\" y=\"26\" font-size=\"14\" font-weight=\"600\">{}</text>",
            xml(&truncate(&self.title, (WIDTH - 32.0) / 7.8))
        );
        if legend {
            let mut x = 16.0;
            for (index, series) in self.series.iter().enumerate() {
                let name = truncate(&series.name, 18.0);
                let _ = write!(
                    svg,
                    "<line class=\"stroke{index}\" x1=\"{x}\" y1=\"44\" x2=\"{}\" y2=\"44\" stroke-width=\"2\" stroke-linecap=\"round\"/><text class=\"ink2\" x=\"{}\" y=\"48\" font-size=\"{LABEL_FONT}\">{}</text>",
                    x + 12.0,
                    x + 18.0,
                    xml(&name)
                );
                x += 18.0 + text_width(&name) + 18.0;
            }
        }
        // Gridlines and tick labels: hairline, solid, recessive.
        for tick in &ticks {
            let at = y(*tick);
            let _ = write!(
                svg,
                "<line class=\"grid\" x1=\"{}\" y1=\"{at:.1}\" x2=\"{}\" y2=\"{at:.1}\" stroke-width=\"1\"/><text class=\"muted num\" x=\"{}\" y=\"{:.1}\" font-size=\"{LABEL_FONT}\" text-anchor=\"end\">{}</text>",
                plot.left,
                plot.left + plot.width,
                plot.left - 8.0,
                at + 4.0,
                format_value(*tick)
            );
        }
        let base = y(0.0_f64.clamp(domain_low, domain_high));
        let _ = write!(
            svg,
            "<line class=\"axis\" x1=\"{}\" y1=\"{base:.1}\" x2=\"{}\" y2=\"{base:.1}\" stroke-width=\"1\"/>",
            plot.left,
            plot.left + plot.width
        );

        let count = self.labels.len().max(1);
        let band = plot.width / count as f64;
        // A line's first and last points sit inside the frame, not on it.
        let inset = 12.0;
        let center = |index: usize| match self.kind {
            ChartKind::Bar => plot.left + band * (index as f64 + 0.5),
            ChartKind::Line if count == 1 => plot.left + plot.width / 2.0,
            ChartKind::Line => {
                plot.left + inset + (plot.width - 2.0 * inset) * index as f64 / (count - 1) as f64
            }
        };
        // Every label that fits is drawn; when they would collide, every k-th.
        let widest_label = self
            .labels
            .iter()
            .map(|label| text_width(label))
            .fold(0.0, f64::max);
        let spacing = match self.kind {
            ChartKind::Bar => band,
            ChartKind::Line if count > 1 => (plot.width - 2.0 * inset) / (count - 1) as f64,
            ChartKind::Line => plot.width,
        };
        let step = ((widest_label.min(120.0) + 8.0) / spacing).ceil().max(1.0) as usize;
        let label_room = (spacing * step as f64 - 8.0).max(CHAR_WIDTH * 3.0);
        for (index, label) in self.labels.iter().enumerate() {
            if index % step != 0 {
                continue;
            }
            let _ = write!(
                svg,
                "<text class=\"muted\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"{LABEL_FONT}\" text-anchor=\"middle\">{}</text>",
                center(index),
                plot.top + plot.height + 20.0,
                xml(&truncate(label, label_room / CHAR_WIDTH))
            );
        }

        match self.kind {
            ChartKind::Bar => {
                let width = (band * 0.6).min(24.0);
                if let Some(series) = self.series.first() {
                    for (index, value) in series.values.iter().enumerate() {
                        let x = center(index) - width / 2.0;
                        let end = y(*value);
                        let label = self.labels.get(index).map(String::as_str).unwrap_or("");
                        let _ = write!(
                            svg,
                            "<path class=\"fill0\" d=\"{}\"><title>{}: {}</title></path>",
                            bar_path(x, width, base, end),
                            xml(label),
                            format_value(*value)
                        );
                        // The value at the bar's end, outside it, so it never clips.
                        let (ty, baseline) = if *value >= 0.0 {
                            (end - 6.0, "auto")
                        } else {
                            (end + 14.0, "auto")
                        };
                        let _ = write!(
                            svg,
                            "<text class=\"ink2 num\" x=\"{:.1}\" y=\"{ty:.1}\" font-size=\"{LABEL_FONT}\" text-anchor=\"middle\" dominant-baseline=\"{baseline}\">{}</text>",
                            center(index),
                            format_value(*value)
                        );
                    }
                }
            }
            ChartKind::Line => {
                let mut ends = Vec::new();
                for (slot, series) in self.series.iter().enumerate() {
                    let points = series
                        .values
                        .iter()
                        .enumerate()
                        .map(|(index, value)| format!("{:.1},{:.1}", center(index), y(*value)))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let _ = write!(
                        svg,
                        "<polyline class=\"stroke{slot}\" points=\"{points}\" fill=\"none\" stroke-width=\"2\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>"
                    );
                    // Hover targets larger than the marks, one per point.
                    for (index, value) in series.values.iter().enumerate() {
                        let label = self.labels.get(index).map(String::as_str).unwrap_or("");
                        let _ = write!(
                            svg,
                            "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"12\" fill=\"transparent\"><title>{} · {}: {}</title></circle>",
                            center(index),
                            y(*value),
                            xml(&series.name),
                            xml(label),
                            format_value(*value)
                        );
                    }
                    if let Some(last) = series.values.last() {
                        let index = series.values.len() - 1;
                        let _ = write!(
                            svg,
                            "<circle class=\"fill{slot} ring\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" stroke-width=\"2\"/>",
                            center(index),
                            y(*last)
                        );
                        ends.push((center(index), y(*last), series.name.clone()));
                    }
                }
                // Direct labels at line ends supplement the legend, only when
                // they stand apart; converging ends leave it to the legend.
                let mut sorted = ends.iter().map(|(_, end_y, _)| *end_y).collect::<Vec<_>>();
                sorted.sort_by(f64::total_cmp);
                let apart = sorted.windows(2).all(|pair| pair[1] - pair[0] >= 14.0);
                if end_labels && apart {
                    for (end_x, end_y, name) in &ends {
                        let _ = write!(
                            svg,
                            "<text class=\"ink2\" x=\"{:.1}\" y=\"{:.1}\" font-size=\"{LABEL_FONT}\">{}</text>",
                            end_x + 10.0,
                            end_y + 4.0,
                            xml(&truncate(name, 110.0 / CHAR_WIDTH))
                        );
                    }
                }
            }
        }
        svg.push_str("</svg>");
        svg
    }
}

struct Plot {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// The palette as CSS custom properties, light by default and dark under the
/// system setting or a dark editor theme; a light editor theme wins over a
/// dark system. Marks and text take colours from classes, since a custom
/// property cannot sit in an SVG presentation attribute.
fn style() -> String {
    let light = palette(
        &LIGHT_SERIES,
        "#fcfcfb",
        "#0b0b0b",
        "#52514e",
        "#e1e0d9",
        "#c3c2b7",
    );
    let dark = palette(
        &DARK_SERIES,
        "#1a1a19",
        "#f0efec",
        "#c3c2b7",
        "#2c2c2a",
        "#383835",
    );
    let mut classes = String::new();
    for slot in 0..MAX_SERIES {
        let _ = write!(
            classes,
            ".fgx-chart .fill{slot}{{fill:var(--s{slot})}}.fgx-chart .stroke{slot}{{stroke:var(--s{slot})}}"
        );
    }
    format!(
        "<style>.fgx-chart{{{light}}}@media (prefers-color-scheme: dark){{.fgx-chart{{{dark}}}}}.vscode-dark .fgx-chart,[data-theme=\"dark\"] .fgx-chart{{{dark}}}.vscode-light .fgx-chart,[data-theme=\"light\"] .fgx-chart{{{light}}}.fgx-chart text{{font-family:system-ui,-apple-system,\"Segoe UI\",sans-serif}}.fgx-chart .num{{font-variant-numeric:tabular-nums}}.fgx-chart .surface{{fill:var(--surface)}}.fgx-chart .ink{{fill:var(--ink)}}.fgx-chart .ink2{{fill:var(--ink2)}}.fgx-chart .muted{{fill:#898781}}.fgx-chart .grid{{stroke:var(--grid)}}.fgx-chart .axis{{stroke:var(--axis)}}.fgx-chart .ring{{stroke:var(--surface)}}{classes}</style>"
    )
}

fn palette(
    series: &[&str; 8],
    surface: &str,
    ink: &str,
    ink2: &str,
    grid: &str,
    axis: &str,
) -> String {
    let mut out =
        format!("--surface:{surface};--ink:{ink};--ink2:{ink2};--grid:{grid};--axis:{axis};");
    for (slot, colour) in series.iter().enumerate() {
        let _ = write!(out, "--s{slot}:{colour};");
    }
    out
}

/// A bar from the baseline to its value: a 4px rounded data end, square at
/// the baseline, going down for a negative value.
fn bar_path(x: f64, width: f64, base: f64, end: f64) -> String {
    let height = (base - end).abs();
    if height < 0.5 {
        return format!("M{x:.1},{base:.1}h{width:.1}");
    }
    let r = 4.0_f64.min(width / 2.0).min(height);
    let right = x + width;
    if end <= base {
        format!(
            "M{x:.1},{base:.1}V{:.1}A{r},{r} 0 0 1 {:.1},{end:.1}H{:.1}A{r},{r} 0 0 1 {right:.1},{:.1}V{base:.1}Z",
            end + r,
            x + r,
            right - r,
            end + r
        )
    } else {
        format!(
            "M{x:.1},{base:.1}V{:.1}A{r},{r} 0 0 0 {:.1},{end:.1}H{:.1}A{r},{r} 0 0 0 {right:.1},{:.1}V{base:.1}Z",
            end - r,
            x + r,
            right - r,
            end - r
        )
    }
}

/// Round tick values covering `low..high` and zero, about five of them.
pub fn nice_ticks(low: f64, high: f64) -> Vec<f64> {
    let (low, high) = (low.min(0.0), high.max(0.0));
    let span = if high - low > 0.0 { high - low } else { 1.0 };
    let raw = span / 4.0;
    let magnitude = 10_f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step >= raw)
        .unwrap_or(10.0 * magnitude);
    let first = (low / step).floor() * step;
    let last = if high - low > 0.0 {
        (high / step).ceil() * step
    } else {
        first + step
    };
    let mut ticks = Vec::new();
    let mut tick = first;
    while tick <= last + step * 1e-9 {
        // Snap away floating error so 0.30000000000000004 prints as 0.3.
        ticks.push((tick / step).round() * step);
        tick += step;
    }
    ticks
}

/// Round ticks fitted to `low..high`, without forcing zero in: a line's
/// shape is the point, and a scale from zero flattens it.
pub fn fitted_ticks(low: f64, high: f64) -> Vec<f64> {
    if high - low <= 0.0 {
        let pad = if low == 0.0 { 1.0 } else { low.abs() * 0.1 };
        return fitted_ticks(low - pad, high + pad);
    }
    let raw = (high - low) / 4.0;
    let magnitude = 10_f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step >= raw)
        .unwrap_or(10.0 * magnitude);
    let first = (low / step).floor() * step;
    let last = (high / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut tick = first;
    while tick <= last + step * 1e-9 {
        ticks.push((tick / step).round() * step);
        tick += step;
    }
    ticks
}

/// A value as a label: compact from a thousand up, a few decimals below.
pub fn format_value(value: f64) -> String {
    let magnitude = value.abs();
    let (scaled, suffix) = if magnitude >= 1e9 {
        (value / 1e9, "B")
    } else if magnitude >= 1e6 {
        (value / 1e6, "M")
    } else if magnitude >= 1e3 {
        (value / 1e3, "K")
    } else {
        (value, "")
    };
    let digits = if scaled.fract() == 0.0 {
        0
    } else if suffix.is_empty() && magnitude < 10.0 {
        2
    } else {
        1
    };
    let mut text = format!("{scaled:.digits$}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    format!("{text}{suffix}")
}

fn json_number(value: f64) -> String {
    if value.is_finite() {
        crate::format::float_text(value)
    } else {
        "null".to_string()
    }
}

fn range(values: &[f64]) -> (f64, f64) {
    values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(*value), high.max(*value))
        })
}

fn sparkline(values: &[f64]) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let (low, high) = range(values);
    values
        .iter()
        .map(|value| {
            if high > low {
                LEVELS[(((value - low) / (high - low)) * 7.0).round() as usize]
            } else {
                LEVELS[3]
            }
        })
        .collect()
}

fn text_bar(value: f64, peak: f64, cells: usize) -> String {
    const PARTS: [char; 8] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
    if peak <= 0.0 {
        return String::new();
    }
    let eighths = ((value / peak) * cells as f64 * 8.0).round() as usize;
    let mut bar = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        bar.push(PARTS[eighths % 8 - 1]);
    }
    bar
}

fn text_width(text: &str) -> f64 {
    text.chars().count() as f64 * CHAR_WIDTH
}

/// Shorten to at most `chars` characters, ending in an ellipsis when cut, so
/// a label is never clipped by what it sits beside.
fn truncate(text: &str, chars: f64) -> String {
    let limit = chars.floor().max(1.0) as usize;
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let kept = text
        .chars()
        .take(limit.saturating_sub(1))
        .collect::<String>();
    format!("{kept}…")
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
