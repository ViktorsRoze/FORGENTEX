"use strict";

// The notebook editor for Forgentex files.
//
// A file with `cell` items is a notebook (docs/notebooks.md). Opened in the
// notebook editor, every top-level item becomes a cell: a markdown cell shows
// its prose, and a code cell or a definition (function, struct, data, …) stays
// editable source. Saving writes the items back in order, so a file opened
// and saved unchanged is byte-for-byte the same file.
//
// Where items start comes from `fgx notebook cells`, not from parsing here: a
// second parser would be a second answer to "what is in this file", and the
// two would drift. This file only slices text at the lines the parser names.
//
// Running a cell runs the notebook through that cell — `fgx notebook run
// --through @cell.<name>` — so the cell sees the session it would see in a
// full run, without a long-lived process to keep in step with edits.
//
// The functions above `registerNotebook` are pure, so the tests drive them
// without VS Code.

const crypto = require("crypto");
const fs = require("fs");
const os = require("os");
const path = require("path");

const TABLE_MIME = "application/vnd.forgentex.table+json";
const CHART_MIME = "application/vnd.forgentex.chart+json";

// ---------------------------------------------------------------- the file

/**
 * Slice a source into cells at the item starts `fgx notebook cells` reported.
 * Each item runs to the next one's start, its trailing blank lines counted
 * rather than kept, so `joinItems` gives back the source exactly. Anything
 * before the first item that is not blank belongs to it.
 */
function sliceItems(source, parsed) {
  const lines = source.replace(/\r\n/g, "\n").split("\n");
  if (parsed.length === 0) {
    return { leading: 0, items: [wholeFile(lines)] };
  }
  const starts = parsed.map((item) => item.start_line - 1);
  let leading = starts[0];
  if (lines.slice(0, leading).some((line) => line.trim() !== "")) {
    starts[0] = 0;
    leading = 0;
  }
  return {
    leading,
    items: parsed.map((item, index) => {
      const end = index + 1 < starts.length ? starts[index + 1] : lines.length;
      const group = lines.slice(starts[index], end);
      let trailing = 0;
      while (group.length > 1 && group[group.length - 1] === "") {
        group.pop();
        trailing += 1;
      }
      return cellOf(item, group, trailing);
    })
  };
}

/** A file that does not parse opens as one cell, so it can still be fixed. */
function wholeFile(lines) {
  const group = [...lines];
  let trailing = 0;
  while (group.length > 1 && group[group.length - 1] === "") {
    group.pop();
    trailing += 1;
  }
  return { kind: "item", name: null, value: group.join("\n"), trailing };
}

function cellOf(item, group, trailing) {
  if (item.kind === "markdown" && /^cell \S+ markdown:$/.test(group[0])) {
    // Prose shows without its header and indentation, and is written back
    // with them; the name rides along in the cell's metadata.
    const prose = group
      .slice(1)
      .map((line) => (line.startsWith("    ") ? line.slice(4) : line.trimStart()))
      .join("\n");
    return { kind: "markdown", name: item.name, value: prose, trailing };
  }
  const kind = item.kind === "code" ? "cell" : "item";
  return { kind, name: item.name || null, value: group.join("\n"), trailing };
}

/** An item's text as it stands in the file, without its trailing lines. */
function itemText(item) {
  if (item.kind !== "markdown") {
    return item.value;
  }
  const body = item.value
    .split("\n")
    .map((line) => (line.length > 0 ? `    ${line}` : ""))
    .join("\n");
  return `cell ${item.name} markdown:\n${body}`;
}

/** Write items back as a source file: the inverse of `sliceItems`. */
function joinItems(notebook) {
  const parts = notebook.items.map((item) => itemText(item) + "\n".repeat(item.trailing));
  return "\n".repeat(notebook.leading) + parts.join("\n");
}

/** The first line of each item in the file `joinItems` writes, 1-based. */
function itemStartLines(notebook) {
  let line = notebook.leading + 1;
  return notebook.items.map((item) => {
    const start = line;
    line += itemText(item).split("\n").length + item.trailing;
    return start;
  });
}

// ---------------------------------------------------------------- outputs

/** A table display as an HTML table, for the notebook's HTML renderer. */
function tableToHtml(data) {
  const table = typeof data === "string" ? JSON.parse(data) : data;
  const cell = (value) => escapeHtml(typeof value === "string" ? value : JSON.stringify(value));
  const head = table.columns.map((column) => `<th>${cell(column)}</th>`).join("");
  const rows = table.rows
    .map((row) => `<tr>${row.map((value) => `<td>${cell(value)}</td>`).join("")}</tr>`)
    .join("");
  return `<table><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table>`;
}

function escapeHtml(text) {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/**
 * One display from `fgx notebook run --json` as output items, each a MIME
 * type and its data. A table is offered as HTML for a person and as its JSON
 * for anything that reads outputs.
 */
function displayItems(display) {
  switch (display.mime) {
    case "text/plain":
    case "text/markdown":
      return [{ mime: display.mime, data: String(display.data) }];
    case TABLE_MIME:
      return [
        { mime: "text/html", data: tableToHtml(display.data) },
        { mime: TABLE_MIME, data: JSON.stringify(display.data) }
      ];
    case CHART_MIME: {
      // The chart's SVG with its data as a table beneath: a chart never relies
      // on colour alone, and some of its hues are light against the surface.
      const also = display.also || [];
      const svg = also.find((item) => item.mime === "image/svg+xml");
      const text = also.find((item) => item.mime === "text/plain");
      const items = [];
      if (svg) {
        items.push({
          mime: "text/html",
          data: `<figure class="fgx-figure" style="margin:0">${svg.data}${chartTableHtml(display.data)}</figure>`
        });
        items.push({ mime: "image/svg+xml", data: String(svg.data) });
      }
      items.push({ mime: CHART_MIME, data: JSON.stringify(display.data) });
      if (text) {
        items.push({ mime: "text/plain", data: String(text.data) });
      }
      return items;
    }
    default:
      return [{ mime: "application/json", data: JSON.stringify(display.data) }];
  }
}

/** A chart's data as a collapsed table: one row per label, a column per series. */
function chartTableHtml(chart) {
  const columns = ["", ...chart.series.map((series) => series.name)];
  const rows = chart.labels.map((label, index) => [label, ...chart.series.map((series) => series.values[index])]);
  return `<details><summary>Data</summary>${tableToHtml({ columns, rows })}</details>`;
}

/** A cell's result from a notebook run, or `null` if the run did not reach it. */
function cellResult(run, cellId) {
  const cell = run.cells.find((candidate) => candidate.id === cellId);
  if (!cell) {
    return null;
  }
  return {
    status: cell.status,
    outputs: (cell.outputs || []).map(displayItems),
    error: cell.error || null
  };
}

/**
 * The diagnostics a run that was refused reported, as lines a person reads:
 * the cell's own first, then any elsewhere, since any of them keeps the
 * notebook from running. A refusal prints one diagnostic per line as
 * `code node: message`; an error in any other form is shown as it is.
 */
function diagnosticLines(stderr, cellId) {
  const diagnostics = stderr
    .split(/\r?\n/)
    .map((line) => /^([a-z][a-z0-9_]*) (@\S+?): (.*)$/.exec(line.trim()))
    .filter(Boolean)
    .map(([, code, node, message]) => ({ code, node, message }));
  if (diagnostics.length === 0) {
    return [stderr.trim()];
  }
  // `@cell.a` owns `@cell.a.stmt2`, but not `@cell.ab`.
  const inCell = (node) => node === cellId || node.startsWith(`${cellId}.`);
  return [
    ...diagnostics.filter((item) => inCell(item.node)).map((item) => `${item.code}: ${item.message}`),
    ...diagnostics.filter((item) => !inCell(item.node)).map((item) => `${item.node} — ${item.code}: ${item.message}`)
  ];
}

/** A scratch file in a fresh directory no other user can predict. */
function scratchFile(name, contents) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-notebook-"));
  const file = path.join(dir, `${crypto.randomBytes(6).toString("hex")}-${name}`);
  fs.writeFileSync(file, contents);
  return { file, cleanup: () => fs.rmSync(dir, { recursive: true, force: true }) };
}

// ---------------------------------------------------------------- VS Code

function registerNotebook(context, vscode, runFgx) {
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();

  /** Where the items of this text start, by the parser; `[]` if it does not parse. */
  async function itemStarts(text, name) {
    const scratch = scratchFile(name, text);
    try {
      const { code, stdout } = await runFgx(["notebook", "cells", scratch.file], path.dirname(scratch.file));
      return code === 0 ? JSON.parse(stdout).items : [];
    } finally {
      scratch.cleanup();
    }
  }

  function toItem(cell) {
    const meta = cell.metadata || {};
    const markup = cell.kind === vscode.NotebookCellKind.Markup;
    const value = (cell.document ? cell.document.getText() : cell.value).replace(/\n+$/, "");
    return markup
      ? { kind: "markdown", name: meta.name || "note", value, trailing: meta.trailing ?? 2 }
      : { kind: "item", name: null, value, trailing: meta.trailing ?? 2 };
  }

  const serializer = {
    async deserializeNotebook(content) {
      const text = decoder.decode(content);
      const sliced = sliceItems(text, await itemStarts(text, "open.fgx"));
      const cells = sliced.items.map((item) => {
        const data =
          item.kind === "markdown"
            ? new vscode.NotebookCellData(vscode.NotebookCellKind.Markup, item.value, "markdown")
            : new vscode.NotebookCellData(vscode.NotebookCellKind.Code, item.value, "forgentex-fgx");
        data.metadata = { name: item.name, trailing: item.trailing };
        return data;
      });
      const notebook = new vscode.NotebookData(cells);
      notebook.metadata = { leading: sliced.leading };
      return notebook;
    },
    serializeNotebook(data) {
      const leading = (data.metadata && data.metadata.leading) || 0;
      return encoder.encode(joinItems({ leading, items: data.cells.map(toItem) }));
    }
  };

  const controller = vscode.notebooks.createNotebookController(
    "forgentex-notebook-run",
    "forgentex-notebook",
    "Forgentex"
  );
  controller.supportedLanguages = ["forgentex-fgx"];
  controller.supportsExecutionOrder = true;
  let order = 0;
  controller.executeHandler = async (cells, notebook) => {
    for (const cell of cells) {
      await runCell(cell, notebook);
    }
  };

  async function runCell(cell, notebook) {
    const execution = controller.createNotebookCellExecution(cell);
    execution.executionOrder = ++order;
    execution.start(Date.now());
    const all = notebook.getCells();
    const assembled = { leading: 0, items: all.map(toItem) };
    const source = joinItems(assembled);
    const starts = itemStartLines(assembled);
    const index = all.indexOf(cell);
    const from = starts[index];
    const to = index + 1 < starts.length ? starts[index + 1] : Infinity;
    const name = path.basename((notebook.uri && notebook.uri.fsPath) || "notebook.fgx");
    const scratch = scratchFile(name, source);
    try {
      const cwd = path.dirname((notebook.uri && notebook.uri.fsPath) || scratch.file);
      const parsed = await runFgx(["notebook", "cells", scratch.file], cwd);
      if (parsed.code !== 0) {
        execution.replaceOutput([errorOutput(vscode, "notebook does not parse", parsed.stderr.trim())]);
        execution.end(false, Date.now());
        return;
      }
      // The code cell this editor cell holds; the last, if it holds several.
      const target = JSON.parse(parsed.stdout)
        .items.filter((item) => item.kind === "code" && item.start_line >= from && item.start_line < to)
        .pop();
      if (!target) {
        // A definition or prose: nothing to run.
        execution.end(true, Date.now());
        return;
      }
      const { code, stdout, stderr } = await runFgx(
        ["notebook", "run", scratch.file, "--json", "--through", target.id],
        cwd
      );
      const outputs = [];
      let ok = code === 0;
      if (stdout.trim().startsWith("{")) {
        const result = cellResult(JSON.parse(stdout), target.id);
        if (result) {
          for (const items of result.outputs) {
            outputs.push(
              new vscode.NotebookCellOutput(
                items.map((entry) => vscode.NotebookCellOutputItem.text(entry.data, entry.mime))
              )
            );
          }
          if (result.error) {
            outputs.push(errorOutput(vscode, `${target.id} ${result.status}`, result.error));
          }
          ok = result.status === "ok";
        }
      } else {
        outputs.push(errorOutput(vscode, "notebook not run", diagnosticLines(stderr, target.id).join("\n")));
      }
      execution.replaceOutput(outputs);
      execution.end(ok, Date.now());
    } finally {
      scratch.cleanup();
    }
  }

  context.subscriptions.push(
    vscode.workspace.registerNotebookSerializer("forgentex-notebook", serializer, {
      transientOutputs: true
    }),
    controller
  );
  return { serializer, controller };
}

function errorOutput(vscode, name, message) {
  return new vscode.NotebookCellOutput([vscode.NotebookCellOutputItem.error({ name, message })]);
}

module.exports = {
  sliceItems,
  joinItems,
  itemStartLines,
  tableToHtml,
  displayItems,
  cellResult,
  diagnosticLines,
  registerNotebook,
  TABLE_MIME,
  CHART_MIME
};
