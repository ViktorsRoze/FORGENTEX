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
const { sectionFile, sectionFromFile } = require("./files");
const { freeName } = require("./team");
const { notebookGraph } = require("./graph");

const TABLE_MIME = "application/vnd.forgentex.table+json";
const CHART_MIME = "application/vnd.forgentex.chart+json";
// Drawn by renderer.js, the extension's notebook renderer.
const MEDIA_MIME = "application/vnd.forgentex.media+json";
const FILE_MIME = "application/vnd.forgentex.file";
const GRAPH_MIME = "application/vnd.forgentex.graph+json";
const BOARD_MIME = "application/vnd.forgentex.board+json";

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
      const also = display.also || [];
      const svg = also.find((item) => item.mime === "image/svg+xml");
      const text = also.find((item) => item.mime === "text/plain");
      // The viewer's chart, to point at and zoom, comes first; the drawn one
      // stays for whatever cannot show that.
      const items = [{ mime: CHART_MIME, data: JSON.stringify(display.data) }];
      if (svg) {
        items.push({ mime: "image/svg+xml", data: String(svg.data) });
      }
      if (text) {
        items.push({ mime: "text/plain", data: String(text.data) });
      }
      return items;
    }
    case MEDIA_MIME: {
      const text = (display.also || []).find((item) => item.mime === "text/plain");
      return [
        { mime: MEDIA_MIME, data: JSON.stringify(display.data) },
        ...(text ? [{ mime: "text/plain", data: String(text.data) }] : [])
      ];
    }
    default:
      return [{ mime: "application/json", data: JSON.stringify(display.data) }];
  }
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

/** The cell that stopped a run before `cellId` was reached, with its error. */
function stoppedBy(run, cellId) {
  const index = run.cells.findIndex((cell) => cell.id === cellId);
  const before = index < 0 ? run.cells : run.cells.slice(0, index);
  const stopper = before.find((cell) => cell.status !== "ok" && cell.status !== "skipped" && cell.error);
  return stopper ? { id: stopper.id, error: stopper.error } : null;
}

/** What to do about a capsule call that a run without live capsules refused. */
function liveHint(live, error) {
  if (/add `--allow [^`]+`/.test(error)) {
    return "\nIn VS Code, put what follows --allow in the setting forgentex.notebookAllow.";
  }
  return !live && /capsule_call_not_permitted/.test(error)
    ? "\nThat cell calls foreign code. Turn on the setting forgentex.notebookLive to run it in the language's own runtime."
    : "";
}

/**
 * Where an AI's replies to a notebook's cells are kept, as options for the
 * run. Running a cell runs the cells before it again, and what they asked
 * should not be asked, and paid for, each time. A notebook that is not a file
 * yet has no place beside it.
 */
function keptReplies(notebook, allow) {
  const file = `${notebook.uri.fsPath}.replies.json`;
  const asks = allow.split(",").some((item) => /^ai(:|$)/.test(item.trim()));
  return notebook.uri.scheme === "file" && (asks || fs.existsSync(file)) ? ["--ai-replies", file] : [];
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

// ---------------------------------------------------------------- views

const HUMAN = "forgentex-fgx";
const AGENT = "forgentex-fgai";

function cellText(cell) {
  return (cell.document ? cell.document.getText() : cell.value).replace(/\n+$/, "");
}

/** The cell that shows agents at work: part of the view, never of the file. */
function isBoard(cell) {
  return Boolean((cell.metadata || {}).forgentexBoard);
}

function cellLanguage(cell) {
  return cell.document ? cell.document.languageId : cell.languageId;
}

/**
 * One item's text in the other syntax, `to` being `fgai` or `fgx`, as
 * `fgx fmt` writes it; or the reason it could not be.
 */
async function convertItem(runFgx, text, to) {
  const from = to === "fgai" ? "fgx" : "fgai";
  const scratch = scratchFile(`cell.${from}`, `${text}\n`);
  try {
    const { code, stdout, stderr } = await runFgx(["fmt", scratch.file, "--to", to], path.dirname(scratch.file));
    if (code !== 0) {
      return { ok: false, error: (stderr || "").trim() || `fgx fmt --to ${to} failed` };
    }
    return { ok: true, text: stdout.replace(/\n+$/, "") };
  } finally {
    scratch.cleanup();
  }
}

/**
 * A cell's text as the `.fgx` file holds it. In the human view it is the
 * cell's own text. In the agent view it is the human text the cell was shown
 * from, exactly, comments and layout included, while the agent text is
 * unchanged; once edited, the agent text converted by `fgx fmt`. Throws if an
 * edited agent cell is not valid `.fgai`, so nothing invalid is written.
 */
async function humanValue(runFgx, cell) {
  const text = cellText(cell);
  if (cellLanguage(cell) !== AGENT) {
    return text;
  }
  const view = (cell.metadata || {}).forgentexView;
  if (view && view.agent === text) {
    return view.human;
  }
  const back = await convertItem(runFgx, text, "fgx");
  if (!back.ok) {
    throw new Error(`a cell in the agent view is not valid .fgai: ${back.error.split("\n")[0]}`);
  }
  return back.text;
}

// ---------------------------------------------------------------- tags

// The language a capsule's code is written in, as its header names it, with
// the icon its tag shows. The names follow `fgx`'s capsule languages.
const LANGUAGE_TAGS = {
  python: ["🐍", "Python"],
  typescript: ["🔷", "TypeScript"],
  javascript: ["🟨", "JavaScript"],
  rust: ["🦀", "Rust"],
  cpp: ["⚙️", "C++"],
  c: ["⚙️", "C"],
  cuda: ["🟩", "CUDA"],
  go: ["🐹", "Go"],
  java: ["☕", "Java"],
  csharp: ["🟪", "C#"],
  julia: ["🟣", "Julia"],
  zig: ["⚡", "Zig"],
  moonbit: ["🌙", "MoonBit"],
  shell: ["🐚", "Shell"],
  bash: ["🐚", "Bash"],
  powershell: ["💠", "PowerShell"]
};

/**
 * The tag a cell shows on its status bar: the language its code is written
 * in, with an icon. A capsule (`foreign name lang …:`, `CAP name lang …`) is
 * tagged with its foreign language and version; a data section with its
 * format; everything else is Forgentex. `null` for prose.
 */
function cellTag(text, markup) {
  if (markup) {
    return null;
  }
  const head = String(text)
    .split("\n")
    .map((line) => line.trim())
    .find((line) => line !== "" && !line.startsWith("#") && !line.startsWith("@") && !/^A\s+\w+$/.test(line)) || "";
  const capsule = /^(?:foreign|CAP)\s+(\S+)\s+([a-z][a-z0-9_+-]*)(?:\s+(?:version\s+)?"([^"]*)")?/.exec(head);
  if (capsule) {
    const [, name, language, version] = capsule;
    const [icon, label] = LANGUAGE_TAGS[language] || ["🧩", language];
    return {
      icon,
      label: version ? `${label} ${version}` : label,
      tooltip: `Foreign capsule ${name}: its code is ${label}, run in ${label}'s own runtime when notebook cells run live.`
    };
  }
  const blob = /^(?:blob|BLOB)\s+(\S+)\s+([^\s:]+)/.exec(head);
  if (blob) {
    return { icon: "📎", label: `File · ${blob[2].replace(/^application\/vnd\.openxmlformats-officedocument\.(\w+)ml\..*$/, "$1")}`, tooltip: `The file ${blob[1]}, ${blob[2]}. Run the cell to see it.` };
  }
  const data = /^(?:data|DATA)\s+(\S+)\s+([a-z]+)/.exec(head);
  if (data) {
    return { icon: "📄", label: `Data · ${data[2]}`, tooltip: `Data section ${data[1]}, ${data[2]}.` };
  }
  const isCell = /^(?:cell|CELL)\s/.test(head);
  return {
    icon: "⭐",
    label: isCell ? "Forgentex cell" : "Forgentex",
    tooltip: isCell ? "A Forgentex code cell: run it to see its outputs." : "A Forgentex definition, used by the cells."
  };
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

  /** A cell as an item of the file; `value` is its human text (`humanValue`). */
  function toItem(cell, value) {
    const meta = cell.metadata || {};
    const markup = cell.kind === vscode.NotebookCellKind.Markup;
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
    // A cell shown in the agent view is written as the human text it stands
    // for, so the file on disk is always `.fgx`.
    async serializeNotebook(data) {
      const leading = (data.metadata && data.metadata.leading) || 0;
      return encoder.encode(joinItems({ leading, items: await itemsOf(data.cells) }));
    }
  };

  async function itemsOf(cells) {
    const items = [];
    for (const cell of cells.filter((one) => !isBoard(one))) {
      items.push(toItem(cell, await humanValue(runFgx, cell)));
    }
    return items;
  }

  const controller = vscode.notebooks.createNotebookController(
    "forgentex-notebook-run",
    "forgentex-notebook",
    "Forgentex"
  );
  controller.supportedLanguages = [HUMAN, AGENT];
  controller.supportsExecutionOrder = true;
  let order = 0;
  controller.executeHandler = async (cells, notebook) => {
    for (const cell of cells) {
      await runCell(cell, notebook);
    }
  };

  /**
   * Start showing work in a board cell: `{ show(board), end(ok), onStop }`,
   * or `null` if VS Code will not run cells with this extension's kernel.
   */
  async function startBoard(cell) {
    const start = () => {
      try {
        return controller.createNotebookCellExecution(cell);
      } catch (error) {
        return null;
      }
    };
    let execution = start();
    if (!execution) {
      // A notebook no cell has been run in has no kernel chosen yet.
      await Promise.resolve(
        vscode.commands.executeCommand("notebook.selectKernel", { id: controller.id, extension: context.extension && context.extension.id })
      ).catch(() => {});
      execution = start();
    }
    if (!execution) {
      return null;
    }
    execution.start(Date.now());
    const output = new vscode.NotebookCellOutput([]);
    let shown = false;
    let ended = false;
    // The cell may be deleted while the work goes on; the work does not mind.
    const quietly = (work) => Promise.resolve().then(work).catch(() => {});
    return {
      show(board) {
        if (ended) {
          return;
        }
        const items = [
          vscode.NotebookCellOutputItem.text(JSON.stringify(board), BOARD_MIME),
          vscode.NotebookCellOutputItem.text(boardText(board), "text/plain")
        ];
        if (shown) {
          quietly(() => execution.replaceOutputItems(items, output));
        } else {
          shown = true;
          output.items = items;
          quietly(() => execution.replaceOutput([output]));
        }
      },
      end(ok) {
        if (!ended) {
          ended = true;
          quietly(() => execution.end(ok, Date.now()));
        }
      },
      onStop: (stop) => execution.token.onCancellationRequested(stop)
    };
  }

  async function runCell(cell, notebook) {
    if (isBoard(cell)) {
      if (cell.metadata.forgentexBoard === "graph") {
        const drawing = controller.createNotebookCellExecution(cell);
        drawing.start(Date.now());
        drawing.replaceOutput([await graphOutput(notebook)]);
        drawing.end(true, Date.now());
      }
      return;
    }
    const execution = controller.createNotebookCellExecution(cell);
    execution.executionOrder = ++order;
    execution.start(Date.now());
    const all = notebook.getCells().filter((one) => !isBoard(one));
    let assembled;
    try {
      assembled = { leading: 0, items: await itemsOf(all) };
    } catch (error) {
      execution.replaceOutput([errorOutput(vscode, "notebook not run", error.message)]);
      execution.end(false, Date.now());
      return;
    }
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
        // A definition: nothing to run, but a file it holds can be seen.
        const text = assembled.items[index].value;
        let ok = true;
        try {
          const file = sectionFile(text, path.dirname((notebook.uri && notebook.uri.fsPath) || scratch.file));
          if (file) {
            execution.replaceOutput([fileOutput(vscode, file)]);
          }
        } catch (error) {
          ok = false;
          execution.replaceOutput([errorOutput(vscode, "file not shown", error.message)]);
        }
        execution.end(ok, Date.now());
        return;
      }
      // A cell that calls a capsule runs its foreign code only in a live run,
      // which this workspace asks for by name; otherwise the call traps.
      const live = vscode.workspace.getConfiguration("forgentex").get("notebookLive") === true;
      // Files, web hosts, and programs are given by name, as to a program.
      const allow = String(vscode.workspace.getConfiguration("forgentex").get("notebookAllow") || "").trim();
      const { code, stdout, stderr } = await runFgx(
        ["notebook", "run", scratch.file, "--json", "--through", target.id, ...place(notebook), ...(live ? ["--live"] : []), ...(allow ? ["--allow", allow] : []), ...keptReplies(notebook, allow)],
        cwd
      );
      const outputs = [];
      let ok = code === 0;
      if (stdout.trim().startsWith("{")) {
        const run = JSON.parse(stdout);
        const result = cellResult(run, target.id);
        const stopper = result && result.status === "skipped" ? stoppedBy(run, target.id) : null;
        if (stopper) {
          // An earlier cell stopped the run before this one: say which, and why.
          outputs.push(errorOutput(vscode, `${target.id} not run`, `${stopper.id} stopped the run: ${stopper.error}${liveHint(live, stopper.error)}`));
          ok = false;
        } else if (result) {
          for (const items of result.outputs) {
            outputs.push(
              new vscode.NotebookCellOutput(
                items.map((entry) => vscode.NotebookCellOutputItem.text(entry.data, entry.mime))
              )
            );
          }
          if (result.error) {
            outputs.push(errorOutput(vscode, `${target.id} ${result.status}`, result.error + liveHint(live, result.error)));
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

  // ---------------------------------------------------------------- views
  //
  // The whole notebook switches between its human (.fgx) and agent (.fgai)
  // views. Prose stays prose; every other cell is shown in the other syntax,
  // and keeps the text it was shown from, so switching back, saving, and
  // running use that text exactly while the cell is unchanged.

  function replaceCell(cell, value, languageId, metadata) {
    const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Code, value, languageId);
    data.metadata = metadata;
    data.outputs = [...(cell.outputs || [])];
    return vscode.NotebookEdit.replaceCells(new vscode.NotebookRange(cell.index, cell.index + 1), [data]);
  }

  function viewOf(notebook) {
    return notebook.getCells().some((cell) => cellLanguage(cell) === AGENT) ? "agent" : "human";
  }

  function showView(notebook) {
    return vscode.commands.executeCommand(
      "setContext",
      "forgentex.notebookView",
      notebook && notebook.notebookType === "forgentex-notebook" ? viewOf(notebook) : "human"
    );
  }

  /** Show every code and definition cell of `notebook` in `view`. */
  async function setView(notebook, view) {
    const edits = [];
    const failures = [];
    for (const cell of notebook.getCells()) {
      if (cell.kind !== vscode.NotebookCellKind.Code || isBoard(cell)) {
        continue;
      }
      const shown = cellLanguage(cell);
      if (view === "agent" && shown !== AGENT) {
        const human = cellText(cell);
        const agent = await convertItem(runFgx, human, "fgai");
        if (!agent.ok) {
          failures.push(`cell ${cell.index + 1}: ${agent.error.split("\n")[0]}`);
          continue;
        }
        edits.push(replaceCell(cell, agent.text, AGENT, { ...(cell.metadata || {}), forgentexView: { human, agent: agent.text } }));
      } else if (view === "human" && shown === AGENT) {
        let human;
        try {
          human = await humanValue(runFgx, cell);
        } catch (error) {
          failures.push(`cell ${cell.index + 1}: ${error.message}`);
          continue;
        }
        const { forgentexView, ...rest } = cell.metadata || {};
        edits.push(replaceCell(cell, human, HUMAN, rest));
      }
    }
    if (edits.length > 0) {
      const edit = new vscode.WorkspaceEdit();
      edit.set(notebook.uri, edits);
      await vscode.workspace.applyEdit(edit);
    }
    if (failures.length > 0) {
      vscode.window.showWarningMessage(
        `Forgentex: ${failures.length} cell(s) stayed in the ${view === "agent" ? "human" : "agent"} view. ${failures.join(" ")}`
      );
    }
    await showView(notebook);
  }

  function activeForgentexNotebook() {
    const editor = vscode.window.activeNotebookEditor;
    return editor && editor.notebook.notebookType === "forgentex-notebook" ? editor.notebook : null;
  }

  async function switchTo(view) {
    const notebook = activeForgentexNotebook();
    if (notebook) {
      await setView(notebook, view);
    }
  }

  // ---------------------------------------------------------------- graph

  /** The notebook's knowledge graph, as an output. */
  async function graphOutput(notebook) {
    const cells = [];
    for (const cell of notebook.getCells().filter((one) => !isBoard(one))) {
      const meta = cell.metadata || {};
      const prose = cell.kind === vscode.NotebookCellKind.Markup;
      cells.push({ prose, name: meta.name, text: prose ? cellText(cell) : await humanValue(runFgx, cell), author: meta.generatedBy });
    }
    const data = Buffer.from(JSON.stringify(notebookGraph(cells)), "utf8");
    return fileOutput(vscode, { title: "What this notebook is made of", mime: GRAPH_MIME, data });
  }

  /** Show it in a cell of its own, which is never saved; run it to redraw. */
  async function showGraph() {
    const notebook = activeForgentexNotebook();
    if (!notebook) {
      return;
    }
    try {
      const editor = vscode.window.activeNotebookEditor;
      const selection = editor && editor.selections && editor.selections[0];
      const data = new vscode.NotebookCellData(
        vscode.NotebookCellKind.Code, "# Knowledge graph of this notebook (not saved in the file; run to redraw)", HUMAN
      );
      data.metadata = { forgentexBoard: "graph" };
      data.outputs = [await graphOutput(notebook)];
      const edit = new vscode.WorkspaceEdit();
      edit.set(notebook.uri, [vscode.NotebookEdit.insertCells(selection ? selection.end : notebook.cellCount, [data])]);
      await vscode.workspace.applyEdit(edit);
    } catch (error) {
      vscode.window.showWarningMessage(`Forgentex: ${error.message}`);
    }
  }

  // ---------------------------------------------------------------- files

  /** Bring files into the notebook, each as a section shown at once. */
  async function addFiles(uris) {
    const notebook = activeForgentexNotebook();
    if (!notebook || notebook.uri.scheme !== "file") {
      vscode.window.showInformationMessage("Open a saved Forgentex notebook first: files are kept in it or beside it.");
      return;
    }
    const chosen = Array.isArray(uris) ? uris : await vscode.window.showOpenDialog({
      canSelectMany: true, openLabel: "Add to Notebook", title: "Add files to the notebook: pictures, sound, video, PDF, Office, CSV, 3D models…"
    });
    const editor = vscode.window.activeNotebookEditor;
    const selection = editor && editor.selections && editor.selections[0];
    let at = selection ? selection.end : notebook.cellCount;
    for (const uri of chosen || []) {
      try {
        const base = path.basename(uri.fsPath, path.extname(uri.fsPath)).toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "");
        const name = freeName(/^[a-z]/.test(base) ? base : `file_${base}`, await humanSource(notebook));
        const folder = path.dirname(notebook.uri.fsPath);
        const text = await sectionFromFile(runFgx, uri.fsPath, name, folder, vscode.workspace.getConfiguration("forgentex").get("author"));
        const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Code, text, HUMAN);
        data.metadata = { name: null, trailing: 2 };
        data.outputs = [fileOutput(vscode, { ...sectionFile(text, folder), title: path.basename(uri.fsPath) })];
        const edit = new vscode.WorkspaceEdit();
        edit.set(notebook.uri, [vscode.NotebookEdit.insertCells(at, [data])]);
        await vscode.workspace.applyEdit(edit);
        at += 1;
      } catch (error) {
        vscode.window.showWarningMessage(`Forgentex: ${path.basename(uri.fsPath)} was not added: ${error.message}`);
      }
    }
  }

  // ---------------------------------------------------------------- tags
  //
  // Every cell's status bar names the language its code is written in, and a
  // cell an agent wrote names the agent.

  const tagsChanged = new vscode.EventEmitter();
  const tags = {
    onDidChangeCellStatusBarItems: tagsChanged.event,
    provideCellStatusBarItems(cell) {
      const items = [];
      if (isBoard(cell)) {
        const graph = cell.metadata.forgentexBoard === "graph";
        const item = new vscode.NotebookCellStatusBarItem(`${graph ? "🕸️ Knowledge graph" : "🤝 AI team"} · not saved in the file`, vscode.NotebookCellStatusBarAlignment.Left);
        item.tooltip = graph ? "Run the cell to draw the graph again." : "What each AI is doing on this question. Stop the cell to stop them.";
        return [item];
      }
      const tag = cellTag(cellText(cell), cell.kind === vscode.NotebookCellKind.Markup);
      if (tag) {
        const view = cellLanguage(cell) === AGENT ? " · .fgai" : "";
        const item = new vscode.NotebookCellStatusBarItem(`${tag.icon} ${tag.label}${view}`, vscode.NotebookCellStatusBarAlignment.Left);
        item.tooltip = tag.tooltip;
        items.push(item);
      }
      const meta = cell.metadata || {};
      if (meta.generatedBy) {
        const item = new vscode.NotebookCellStatusBarItem(
          `✨ ${meta.generatedBy}${meta.checks === false ? " · does not check yet" : ""}`,
          vscode.NotebookCellStatusBarAlignment.Left
        );
        item.tooltip = `Written by ${meta.generatedBy} for: ${meta.request || "a request"}`;
        items.push(item);
      }
      return items;
    }
  };

  // ---------------------------------------------------------------- text or notebook
  //
  // A .fgx file opens as text or as a notebook. The switch is a button on
  // the editor's title bar and the notebook's toolbar, and a labelled item on
  // the status bar, so it is in view whichever is open.

  const switcher = vscode.window.createStatusBarItem("forgentex.openAs", vscode.StatusBarAlignment.Left, 100);
  switcher.name = "Forgentex: text or notebook";

  function showSwitcher() {
    const notebook = activeForgentexNotebook();
    const editor = vscode.window.activeTextEditor;
    if (notebook) {
      switcher.text = "$(file-code) Open as Text";
      switcher.tooltip = "Show this Forgentex notebook as its .fgx source";
      switcher.command = "forgentex.openAsText";
      switcher.show();
    } else if (editor && editor.document.uri.scheme === "file" && editor.document.uri.fsPath.endsWith(".fgx")) {
      switcher.text = "$(notebook) Open as Notebook";
      switcher.tooltip = "Show this .fgx file as a notebook: a cell per item, run in place";
      switcher.command = "forgentex.openAsNotebook";
      switcher.show();
    } else {
      switcher.hide();
    }
  }

  /** Reopen the active .fgx file in the other editor, replacing its tab. */
  async function reopenAs(uri, editorId) {
    const target = uri || activeUri();
    if (!target) {
      return;
    }
    const groups = vscode.window.tabGroups;
    const previous = groups && groups.activeTabGroup && groups.activeTabGroup.activeTab;
    const document = editorId === "default"
      ? activeForgentexNotebook()
      : vscode.window.activeTextEditor && vscode.window.activeTextEditor.document;
    if (document && document.isDirty) {
      await document.save();
    }
    await vscode.commands.executeCommand("vscode.openWith", target, editorId);
    if (previous && groups.activeTabGroup.activeTab !== previous && groups.all.some((group) => group.tabs.includes(previous))) {
      await groups.close(previous);
    }
    showSwitcher();
  }

  function activeUri() {
    const notebook = activeForgentexNotebook();
    if (notebook) {
      return notebook.uri;
    }
    const editor = vscode.window.activeTextEditor;
    return editor && editor.document.uri.fsPath.endsWith(".fgx") ? editor.document.uri : null;
  }

  /**
   * The notebook's source as the .fgx file holds it, every cell in its human
   * text; with `extra` given, as it would be with that item added at `at`.
   */
  async function humanSource(notebook, at, extra) {
    const leading = (notebook.metadata && notebook.metadata.leading) || 0;
    const cells = notebook.getCells();
    const items = await itemsOf(cells);
    if (extra !== undefined) {
      at -= cells.slice(0, at).filter(isBoard).length;
      items.splice(at, 0, { kind: "item", name: null, value: extra, trailing: 2 });
      if (at > 0) {
        items[at - 1] = { ...items[at - 1], trailing: Math.max(2, items[at - 1].trailing) };
      }
    }
    return joinItems({ leading, items });
  }

  context.subscriptions.push(
    vscode.notebooks.registerNotebookCellStatusBarItemProvider("forgentex-notebook", tags),
    tagsChanged,
    // A header edited into a capsule, or out of one, retags the cell.
    vscode.workspace.onDidChangeNotebookDocument((event) => {
      if (event.notebook.notebookType === "forgentex-notebook") {
        tagsChanged.fire();
      }
    }),
    switcher,
    vscode.commands.registerCommand("forgentex.notebook.addFile", addFiles),
    vscode.commands.registerCommand("forgentex.notebook.showGraph", showGraph),
    vscode.commands.registerCommand("forgentex.openAsNotebook", (uri) => reopenAs(uri, "forgentex-notebook")),
    vscode.commands.registerCommand("forgentex.openAsText", (uri) => reopenAs(uri && uri.fsPath ? uri : null, "default")),
    vscode.window.onDidChangeActiveTextEditor(showSwitcher),
    vscode.window.onDidChangeActiveNotebookEditor(showSwitcher)
  );
  showSwitcher();

  context.subscriptions.push(
    vscode.workspace.registerNotebookSerializer("forgentex-notebook", serializer, {
      transientOutputs: true
    }),
    controller,
    vscode.commands.registerCommand("forgentex.notebook.showAgentView", () => switchTo("agent")),
    vscode.commands.registerCommand("forgentex.notebook.showHumanView", () => switchTo("human")),
    vscode.window.onDidChangeActiveNotebookEditor((editor) => showView(editor && editor.notebook))
  );
  showView(activeForgentexNotebook());
  return { serializer, controller, startBoard, setView, tags, humanSource, showSwitcher, switcher };
}

/** A section's file as an output: for the viewer, or as VS Code shows it. */
function fileOutput(vscode, { title, mime, data }) {
  if (mime === "text/markdown") {
    return new vscode.NotebookCellOutput([vscode.NotebookCellOutputItem.text(data.toString("utf8"), mime)]);
  }
  const about = Buffer.from(`${JSON.stringify({ title, mime, bytes: data.length })}\n`, "utf8");
  return new vscode.NotebookCellOutput([new vscode.NotebookCellOutputItem(Buffer.concat([about, data]), FILE_MIME)]);
}

/** A board as text, for copying and for a host without the renderer. */
function boardText(board) {
  return [
    `${board.title}: ${board.state}`,
    ...board.rows.map((row) => `${row.who} — ${[row.part, row.state, row.time, row.tokens].filter(Boolean).join(" · ")}`)
  ].join("\n");
}

/** Where a notebook is, for a scratch copy of it to find its imports. */
function place(notebook) {
  return notebook.uri && notebook.uri.fsPath ? ["--at", notebook.uri.fsPath] : [];
}

function errorOutput(vscode, name, message) {
  return new vscode.NotebookCellOutput([vscode.NotebookCellOutputItem.error({ name, message })]);
}

module.exports = {
  keptReplies,
  cellTag,
  stoppedBy,
  convertItem,
  humanValue,
  sliceItems,
  joinItems,
  itemStartLines,
  tableToHtml,
  displayItems,
  cellResult,
  diagnosticLines,
  registerNotebook,
  TABLE_MIME,
  CHART_MIME,
  MEDIA_MIME,
  FILE_MIME,
  BOARD_MIME
};
