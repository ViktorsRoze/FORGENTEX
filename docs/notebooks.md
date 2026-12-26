# Notebooks

A Forgentex file is a notebook when it has cells. Cells are ordinary items, in
the same AST as `fn`, `struct`, and `data`, so a notebook is one file a person
reads top to bottom and an agent addresses by node id — `@cell.load` — with
the same tools it uses for every other item.

```fgx
cell intro markdown:
    # Incident triage

    Overnight reports arrive as `severity|service|message` lines.

data overnight txt:
    content:
        1|billing|slow invoices
        4|auth|login errors

cell load effects [alloc]:
    let reports: Vec[Report] = []
    for line in section_text("@data.overnight").split("\n"):
        if line.trim() != "":
            push(reports, parse_report(line)?)
    show(reports)

cell classify effects [alloc]:
    let urgent: Vec[Report] = reports.filter(|r: Report| r.severity >= 3)
    markdown(f"**{urgent.len} of {reports.len}** reports page someone.")
    show(urgent)
```

[examples/notebooks/triage.fgx](../examples/notebooks/triage.fgx) is a complete
one: a log in a `data` section, records parsed with `?`, a trait with two
implementations, and tables of the results.

## Cells

- `cell <name> markdown:` holds prose, indented, kept verbatim.
- `cell <name>:` or `cell <name> effects [...]:` holds statements.

A notebook's cells run in file order. Definitions — functions, structs,
traits, data — stay ordinary items between them and are in scope everywhere.

### The session

Code cells share one session: a binding a cell's top-level `let` makes is in
scope for every cell after it, as in Jupyter. A binding made inside a loop or
a branch ends with it, and a cell cannot see a binding a later cell makes.

### Effects

A code cell declares its effects as a function does, so reading a notebook
shows what each step touches, and the checker holds each cell to what it
declares. A cell that reads a file says `effects [fs.read]`; one that only
builds lists says `effects [alloc]`.

### Checking

Each code cell is checked as a function: its statements are the body, its
effects are the function's, and every binding earlier cells made is a
parameter of its declared type. Diagnostics name the cell, `@cell.load`, and
its statements, `@cell.load.stmt.2`.

A cell has no caller, so it cannot `return` (`return_in_cell`). A `?` in a
cell stops the cell with the `Err` or `None` it met.

One thing the checker does not see: a value a cell moved is a fresh input to
the next, so using it again is not reported. Jupyter does not track that
either; the interpreter keeps every binding a cell made.

## Showing values

`show(value)` displays a value, presented by its shape:

| Value | Presentation |
| --- | --- |
| a number, bool, or string | text |
| a list of records (structs of one kind) | a table, columns in field order |
| a list of numbers, bools, or strings | a table with one `value` column |
| a map | a table of `key` and `value` |
| one record | a table of `field` and `value` |
| an `Option` or `Result` | text, such as `Option.Some(7)` |
| anything else | JSON |

`markdown(text)` displays prose as prose; with a format string it reports
results in sentences, `markdown(f"**{n}** reports page someone.")`.

### Charts

```fgx
bar_chart("Severity by service", reports.map(|r: Report| r.service), reports.map(|r: Report| r.severity))
line_chart("Latency by model (ms)", days, latency)   # latency: Map[str, Vec[f64]]
```

`bar_chart(title, labels, values)` draws one series as bars from zero.
`line_chart(title, labels, series)` draws one series, or a `Map[str, ...]` of
up to eight, each line named in a legend and at its end. A chart whose values
do not match its labels stops the cell (`chart_shape`), as does a ninth series
(`chart_series`): there are eight distinguishable colours, and a ninth would
be a guess.

In the editor a chart is one to explore: point at it, or use the arrow keys, to
read values off; press a series' name to hide it; drag across a stretch to
zoom in; and switch to its data as a table. A terminal and a report draw the
same data still. The look is fixed: bars at most 24px wide with a
rounded data end and a square base, 2px lines with ringed end-dots, hairline
gridlines, text in ink rather than series colour, and hues assigned in an order
validated for colour-vision deficiency in light and dark. Bars start at zero; a
line's scale fits its values, since its shape is the point. Some light hues
are faint against the surface, so a chart never relies on colour alone: its
series are named, and its data travels with it as a table.

### Pictures, sound, video, 3D models, documents, and pages

```fgx
show_media("Logo", "image/svg+xml", section_bytes("@data.logo"))
show_media("Chime", "audio/wav", wav(samples, 8000))
show_media("Part", "model/obj", str_bytes(model))
```

`show_media(title, mime, bytes)` shows a file's bytes as what `mime` names. The
bytes come from a section of the file (`section_bytes`), from text
(`str_bytes`), or from the cell's own computing.
[examples/notebooks/media.fgx](../examples/notebooks/media.fgx) does each.

| Type | Shown as |
| --- | --- |
| `image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp`, `image/svg+xml` | a picture; click it for its full size |
| `audio/wav`, `audio/mpeg`, `audio/ogg` | a player with the sound's waveform or its spectrogram, which reads out time, frequency, and level under the pointer |
| `video/mp4`, `video/webm` | a player |
| `model/stl`, `model/obj`, `model/gltf-binary` | a 3D model to turn and zoom, with its size and triangle count |
| `application/pdf` | its pages, to scroll and zoom |
| `text/csv`, `text/tab-separated-values` | a table to sort and filter |
| `application/json` | a tree to open level by level |
| `text/x-latex` | set mathematics, or a document with its sections, lists, and formulas |
| Word, Excel, PowerPoint (`application/vnd.openxmlformats-officedocument…`) | text with its headings, lists, tables, and pictures; sheets as tables; slides one at a time |
| `text/plain` | text |
| `application/vnd.forgentex.graph+json` | a graph of what is connected to what, to explore |
| `application/vnd.forgentex.chart+json` | a chart, from its data |
| `text/html` | a page, in a sandboxed frame of its own that reaches neither the notebook nor the network |

A graph is `{"nodes": [{"id", "label", "group", "detail"}], "edges": [{"from",
"to", "label"}]}`; `str_bytes(to_json(value))` makes one from a struct with
those fields. Nodes are coloured by group. Point at one to see what it touches,
drag it, search, hide a group, or list the links as text.

The bytes are checked against the type before they are shown: a WAV that is not
one stops the cell with `media_format`, a type not in the table with
`media_type`, and more than 8 MB with `media_size`. A glTF model shows its
shape and base colours, not its textures. LaTeX is the common mathematics and
document commands, not a TeX engine: one it does not know is shown in red as it
was written. Office files are read for their content, not their exact layout.
VS Code plays WebM (VP8, VP9) and most MP4 video, but may lack an MP4's sound.
One viewer draws all of it, in the
editor and in a rendered page; a terminal prints a line naming what it cannot
show.

Each display is a MIME type and its data as JSON:

| MIME type | Data |
| --- | --- |
| `text/plain` | a string |
| `text/markdown` | a string |
| `application/vnd.forgentex.table+json` | `{"columns": [...], "rows": [[...], ...]}`, each cell a JSON value |
| `application/vnd.forgentex.chart+json` | `{"kind": "bar" or "line", "title", "labels": [...], "series": [{"name", "values"}]}` |
| `application/vnd.forgentex.media+json` | `{"title", "mime", "bytes": the count, "base64"}` |
| `application/json` | the value |

A display may carry other renderings of the same thing in `also`: a chart
carries its SVG (`image/svg+xml`) and its terminal text (`text/plain`), and
whatever shows the display picks the richest it can. In a terminal it is drawn
in block characters, or as a sparkline per series.

## Running

`fgx notebook run <file>` checks the notebook, then runs its cells in order and
prints each cell's outputs, prose as written and tables aligned in columns. A
notebook with diagnostics is not run, as for `fgx run`. A cell that fails, or
that a `?` stops, ends the run: the cells after it are skipped rather than run
against a session missing what the failed cell would have made, and the
command exits non-zero naming the cell.

`--json` prints the run as `forgentex.notebook_run.v1`:

```json
{
  "schema": "forgentex.notebook_run.v1",
  "status": "ok",
  "cells": [
    {"id": "@cell.intro", "name": "intro", "kind": "markdown", "status": "shown", "text": "# Incident triage ..."},
    {"id": "@cell.load", "name": "load", "kind": "code", "status": "ok",
     "outputs": [{"mime": "application/vnd.forgentex.table+json", "data": {"columns": [...], "rows": [...]}}]}
  ]
}
```

A code cell's status is `ok`, `error` (with the trap in `error`), `stopped`
(by a `?`, with the value it met), or `skipped`.

`--through @cell.<name>` stops after that cell. Every cell before it still
runs first, so the cell sees the session it would see in a full run; this is
how the editor runs a single cell.

### Other languages in a notebook

A notebook can hold code in another language as a `foreign` capsule: Python,
TypeScript, C, C++, Rust, Zig, Go, Java, C#, Julia, and others. The capsule is
typed at its boundary (`input`, `output`) and carries `mock` fixtures, so a
cell that calls it is checked like any call.
[examples/notebooks/polyglot.fgx](../examples/notebooks/polyglot.fgx) has a
Python capsule that converts temperatures and a TypeScript one that labels
them, called from cells over a CSV `data` section, ending in a table and a
chart.

Calling a capsule runs foreign code, so a notebook does it only when asked:

```sh
fgx notebook run examples/notebooks/polyglot.fgx --live
```

`--live` takes the grants `fgx run --live` takes (`--allow-effects`,
`--grant-fs`, `--grant-net`, `--grant-env`), and `notebook render` takes it
too. `--allow` gives a notebook files, web hosts, and programs by name, as it
does a program; see [reaching outside](outside_world.md). Without it, the first cell that calls a capsule stops with
`capsule_call_not_permitted`, and the run stays deterministic. In VS Code the
setting `forgentex.notebookLive` runs cells live.

## A page of a run

```sh
fgx notebook render examples/notebooks/triage.fgx --out triage.html
```

`fgx notebook render <file>` runs the notebook and writes the run as one HTML
page, for reviewing what a notebook did without the editor. The page leads
with the outcome (how many cells ran, failed, stopped, or were skipped) and
then follows the notebook in order: prose rendered, and each code cell with
its status, the effects it declared, its source behind a disclosure, and its
outputs as text, tables, charts with their data, or media. A status is always a word
and an icon, never colour alone. The page is self-contained, loading nothing
from the network, and follows the reader's light or dark setting, or a
`data-theme` attribute on its root. It is laid out for a phone as well as a
desktop.

Without `--out` the page goes to standard output. `--fragment` leaves out the
document wrapper (`<!doctype>`, `<html>`, `<head>`, `<body>`) and writes the
title, styles, and content alone, for a host that supplies its own. A run
that stops still writes its page, since the page is how a reader sees where
and why, and the command then exits non-zero as `run` does. The same run
renders the same page; it carries no timestamp.

Prose is rendered from a subset of markdown: headings, paragraphs, lists,
quotes, fenced code, rules, and inline code, bold, italics, and links. All of
it is escaped, and so is everything a cell shows, so nothing in a notebook can
add markup to the page. A page that shows media carries the viewer's script,
and no other; a `text/html` display runs in a sandboxed frame. A link must be `http`, `https`, a `#` fragment, or a
relative path; any other target, such as `javascript:`, is dropped and its
words kept.

`fgx notebook cells <file>` lists where each top-level item starts, as
`forgentex.notebook_cells.v1`: its id, whether it is a `markdown` cell, a
`code` cell, or another `item`, its name, and its first line (an attribute
line, if it has one). An item runs to where the next one starts.

## The editor

The VS Code extension opens any `.fgx` file as a notebook through **Reopen
Editor With… → Forgentex Notebook**; the text editor stays the default. Every
top-level item becomes a cell: a markdown cell shows its prose, rendered, and
a code cell or a definition stays editable source. Saving writes the items
back in order, so a file opened and saved unchanged is the same file, byte
for byte. Where items start comes from `fgx notebook cells`; the extension
slices text at those lines and does not parse the language itself.

**Graph** on the toolbar draws the notebook itself: its cells, definitions, and
files, the questions asked in it and the agents that answered, and what each
uses, reads, or mentions. It is read from the text by name, in a cell that is
not saved; run that cell to draw it again.

**Add File** on the toolbar brings a file into the notebook as a section and
shows it. Text such as CSV, SVG, or LaTeX becomes a `data` section to read and
edit; anything else a `blob`, inline up to 256 KB and otherwise in `.fgstore`
beside the notebook, under its hash. Running a section's cell shows the file
again, of any size, after checking its bytes are the ones declared.

Running a cell runs the notebook through it, from a fresh session each time.
Tables appear as HTML tables, with the table JSON alongside for anything that
reads outputs; a notebook with diagnostics is not run, and the cell shows
them. Outputs are not saved into the file. A capsule's `code:` block is
highlighted in its own language, and with `forgentex.notebookLive` on, a cell
that calls it runs it; off, the cell stops and names the setting.

The notebook's toolbar switches every cell between the human view (`.fgx`)
and the agent view (`.fgai`): **Agent View (.fgai)** and **Human View
(.fgx)**, also in the command palette. Prose stays prose; every code and
definition cell is shown in the other syntax, a capsule's foreign code as it
is. The file on disk stays `.fgx`: a cell shown in the agent view keeps the
text it was shown from, so while it is unchanged, switching back, saving, and
running use that text exactly, comments included; once edited, its `.fgai` is
converted by `fgx fmt`, and a cell that is not valid `.fgai` refuses to be
saved rather than be written wrong. A cell is checked as part of its notebook,
when it runs, never alone.

Each cell's status bar names the language its code is in, with an icon, and
**Open as Text** and **Open as Notebook** switch between the editors. A cell
after one that stopped the run says which cell stopped it, and why.
**Generate** asks the coding agents installed in VS Code (Claude Code, Codex,
Google Antigravity) for a new cell, checks what they write with `fgx check`,
and shows their runs in the Agents view; see
[the extension](vscode_extension.md#agents).

## Not yet

- **A live session.** `--live` runs a notebook's capsules and host access
  for one run; a capsule's warm worker does not outlive it, since every run
  starts a fresh process (see the kernel, below).
- **A kernel.** Running a cell re-runs every cell before it. A long-running
  kernel that keeps the session between runs matters once a cell is expensive,
  such as a call to a model.
- **Saved outputs.** Outputs are produced by a run, not stored in the file.
- **More chart forms.**
