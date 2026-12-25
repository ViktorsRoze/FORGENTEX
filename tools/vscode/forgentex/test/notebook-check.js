#!/usr/bin/env node
// Checks for the Forgentex notebook editor (notebook.js).
//
// The file round trip and the output conversion are pure and run directly.
// The serializer and the cell runner are driven through a stubbed `vscode`
// against the real `fgx` binary, so running a cell is exercised end to end.
//
// Run: node test/notebook-check.js [path-to-fgx]

const cp = require("child_process");
const fs = require("fs");
const path = require("path");
const Module = require("module");

const root = path.join(__dirname, "..");
const repoRoot = path.join(root, "..", "..", "..");
const fgxPath = process.argv[2] || newestBuild();

function newestBuild() {
  const exe = process.platform === "win32" ? "fgx.exe" : "fgx";
  const candidates = ["release", "debug"]
    .map((profile) => path.join(repoRoot, "target", profile, exe))
    .filter((candidate) => fs.existsSync(candidate));
  candidates.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs);
  return candidates[0];
}

let failures = 0;
function check(condition, label, detail) {
  if (condition) {
    console.log(`ok ${label}`);
  } else {
    failures += 1;
    console.error(`FAIL ${label}${detail === undefined ? "" : `\n  ${detail}`}`);
  }
}

const notebook = require(path.join(root, "notebook.js"));
const notebookPath = path.join(repoRoot, "examples", "notebooks", "triage.fgx");
const notebookSource = fs.readFileSync(notebookPath, "utf8").replace(/\r\n/g, "\n");

// Where a file's items start, as the editor asks: from the parser, not here.
function sliceWithFgx(file) {
  const source = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  const listed = cp.spawnSync(fgxPath, ["notebook", "cells", file], { encoding: "utf8" });
  if (listed.status !== 0) {
    return { source, sliced: null };
  }
  return { source, sliced: notebook.sliceItems(source, JSON.parse(listed.stdout).items) };
}

// 1. Opening and saving a file unchanged gives back the same bytes, for every
//    example in the repository, notebook or not.
function fgxFiles(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      fgxFiles(full, out);
    } else if (entry.name.endsWith(".fgx")) {
      out.push(full);
    }
  }
  return out;
}
const examples = fgxFiles(path.join(repoRoot, "examples"));
const unparsed = [];
const broken = examples.filter((file) => {
  const { source, sliced } = sliceWithFgx(file);
  if (!sliced) {
    unparsed.push(file);
    return false;
  }
  return notebook.joinItems(sliced) !== source;
});
const parsedCount = examples.length - unparsed.length;
check(
  parsedCount > 20 && broken.length === 0,
  `${parsedCount} example files round-trip byte for byte`,
  broken.join(", ")
);
// A file that does not parse still opens, whole, as one editable cell.
const garbled = notebook.sliceItems("fn broken(\n    nope\n", []);
check(
  garbled.items.length === 1 && notebook.joinItems(garbled) === "fn broken(\n    nope\n",
  "a file that does not parse opens as one cell and saves unchanged"
);

// 2. A notebook's items become cells of the right kinds, prose without its
//    header or indentation.
const split = sliceWithFgx(notebookPath).sliced;
const kinds = split.items.map((item) => (item.name ? `${item.kind}:${item.name}` : item.kind));
check(
  JSON.stringify(kinds.slice(0, 3)) === JSON.stringify(["markdown:intro", "item", "item"]) &&
    kinds.includes("cell:load") &&
    kinds.includes("cell:classify") &&
    kinds.includes("markdown:models"),
  "notebook items become markdown, code, and definition cells",
  kinds.join(", ")
);
const intro = split.items[0];
check(intro.value.startsWith("# Incident triage\n\nOvernight"), "prose is shown without its header or indentation", intro.value);
const attributed = split.items.find((item) => item.value.includes("struct Report:"));
check(attributed && attributed.value.startsWith("@copy\nstruct Report:"), "an attribute stays with its item", attributed && attributed.value);

// 3. Prose edited in the notebook is written back indented under its header,
//    and the file still checks.
const edited = {
  leading: split.leading,
  items: split.items.map((item) =>
    item.name === "intro" ? { ...item, value: "# Incident triage\n\nEdited in the notebook." } : item
  )
};
const editedSource = notebook.joinItems(edited);
check(editedSource.startsWith("cell intro markdown:\n    # Incident triage\n\n    Edited in the notebook.\n"), "edited prose is written back under its header", editedSource.slice(0, 120));
const scratchDir = fs.mkdtempSync(path.join(require("os").tmpdir(), "forgentex-notebook-check-"));
const editedFile = path.join(scratchDir, "edited.fgx");
fs.writeFileSync(editedFile, editedSource);
const checked = cp.spawnSync(fgxPath, ["check", editedFile], { encoding: "utf8" });
check(checked.status === 0, "the edited notebook still checks", checked.stdout + checked.stderr);

// 4. Outputs: a table is offered as HTML for a person, escaped, and as JSON.
const table = { columns: ["service", "note"], rows: [["auth", "<b>&\"x\""], ["db", 3]] };
const items = notebook.displayItems({ mime: notebook.TABLE_MIME, data: table });
check(
  items[0].mime === "text/html" &&
    items[0].data.includes("<th>service</th>") &&
    items[0].data.includes("&lt;b&gt;&amp;&quot;x&quot;") &&
    items[0].data.includes("<td>3</td>") &&
    items[1].mime === notebook.TABLE_MIME,
  "a table becomes an escaped HTML table and keeps its JSON",
  JSON.stringify(items)
);

// A refused run prints one diagnostic per line; the cell shows its own first,
// without its node, then the rest with theirs. `@cell.a` does not own
// `@cell.ab`.
const refused =
  "notebook has diagnostics and was not run:\n" +
  "unknown_function @cell.ab: unknown function 'f'\n" +
  "let_type_mismatch @cell.a.stmt1: let binding does not match (expected str, found i64)\n";
const refusedLines = notebook.diagnosticLines(refused, "@cell.a");
check(
  JSON.stringify(refusedLines) ===
    JSON.stringify([
      "let_type_mismatch: let binding does not match (expected str, found i64)",
      "@cell.ab — unknown_function: unknown function 'f'"
    ]),
  "a refusal's diagnostics show the cell's own first",
  JSON.stringify(refusedLines)
);
check(
  JSON.stringify(notebook.diagnosticLines("fgx: the file could not be read\n", "@cell.a")) ===
    JSON.stringify(["fgx: the file could not be read"]),
  "an error that is not a list of diagnostics is shown as it is",
  ""
);

// A chart shows as its SVG with its data as a table beneath, and keeps its
// JSON and its text as alternatives.
const chartItems = notebook.displayItems({
  mime: notebook.CHART_MIME,
  data: { kind: "bar", title: "T", labels: ["a", "b"], series: [{ name: "T", values: [1, 2] }] },
  also: [
    { mime: "image/svg+xml", data: '<svg class="fgx-chart"></svg>' },
    { mime: "text/plain", data: "T" }
  ]
});
check(
  JSON.stringify(chartItems.map((item) => item.mime)) ===
    JSON.stringify(["text/html", "image/svg+xml", notebook.CHART_MIME, "text/plain"]) &&
    chartItems[0].data.includes('<svg class="fgx-chart">') &&
    chartItems[0].data.includes("<details><summary>Data</summary><table>") &&
    chartItems[0].data.includes("<td>a</td><td>1</td>"),
  "a chart shows as its SVG with a data table, keeping its JSON and text",
  JSON.stringify(chartItems)
);

// 5. The serializer and the cell runner, through a stubbed vscode.
class NotebookCellData {
  constructor(kind, value, languageId) {
    this.kind = kind;
    this.value = value;
    this.languageId = languageId;
  }
}
class NotebookData {
  constructor(cells) {
    this.cells = cells;
  }
}
class NotebookCellOutput {
  constructor(items) {
    this.items = items;
  }
}
// The edits the view switch makes, applied to the stub notebook it targets.
class NotebookRange {
  constructor(start, end) {
    this.start = start;
    this.end = end;
  }
}
const NotebookEdit = {
  replaceCells: (range, cells) => ({ range, cells })
};
class WorkspaceEdit {
  set(uri, edits) {
    this.uri = uri;
    this.edits = edits;
  }
}
class NotebookCellStatusBarItem {
  constructor(text, alignment) {
    this.text = text;
    this.alignment = alignment;
  }
}
let controller = null;
let cellTags = null;
const statusItem = { shown: false, show() { this.shown = true; }, hide() { this.shown = false; }, dispose() {} };
let serializerEntry = null;
let editedNotebook = null;
const registeredCommands = {};
const vscodeStub = {
  NotebookCellData,
  NotebookData,
  NotebookRange,
  NotebookEdit,
  WorkspaceEdit,
  NotebookCellStatusBarItem,
  NotebookCellStatusBarAlignment: { Left: 1, Right: 2 },
  StatusBarAlignment: { Left: 1, Right: 2 },
  EventEmitter: class {
    constructor() {
      this.event = () => ({ dispose: () => {} });
    }
    fire() {}
    dispose() {}
  },
  commands: {
    registerCommand: (id, handler) => {
      registeredCommands[id] = handler;
      return { dispose: () => {} };
    },
    executeCommand: async () => {}
  },
  window: {
    activeNotebookEditor: undefined,
    activeTextEditor: undefined,
    onDidChangeActiveNotebookEditor: () => ({ dispose: () => {} }),
    onDidChangeActiveTextEditor: () => ({ dispose: () => {} }),
    createStatusBarItem: () => statusItem,
    showWarningMessage: (message) => console.error(`  (warning) ${message}`)
  },
  NotebookCellOutput,
  NotebookCellKind: { Markup: 1, Code: 2 },
  NotebookCellOutputItem: {
    text: (data, mime) => ({ mime, data }),
    error: (error) => ({ mime: "application/vnd.code.notebook.error", data: error })
  },
  notebooks: {
    createNotebookController: (id, notebookType, label) => {
      controller = { id, notebookType, label, dispose: () => {} };
      controller.createNotebookCellExecution = (cell) => {
        const execution = { cell, outputs: null, success: null };
        execution.start = () => {};
        execution.replaceOutput = (outputs) => {
          execution.outputs = outputs;
        };
        execution.end = (success) => {
          execution.success = success;
          cell.lastExecution = execution;
        };
        return execution;
      };
      return controller;
    },
    registerNotebookCellStatusBarItemProvider: (type, provider) => {
      cellTags = provider;
      return { dispose: () => {} };
    }
  },
  workspace: {
    // Settings the controller reads, changed by the checks below.
    applyEdit: async (edit) => {
      for (const { range, cells } of edit.edits) {
        const cell = editedNotebook.cells[range.start];
        cell.value = cells[0].value;
        cell.document.languageId = cells[0].languageId;
        cell.metadata = cells[0].metadata;
      }
      return true;
    },
    onDidChangeNotebookDocument: () => ({ dispose: () => {} }),
    getConfiguration: (section) => ({
      get: (key) => (section === "forgentex" ? settings[key] : undefined)
    }),
    registerNotebookSerializer: (type, serializer) => {
      serializerEntry = { type, serializer };
      return { dispose: () => {} };
    }
  }
};
const settings = { notebookLive: false };
const runFgx = (args, cwd) =>
  new Promise((resolve) => {
    cp.execFile(fgxPath, args, { cwd, maxBuffer: 32 * 1024 * 1024 }, (error, stdout, stderr) => {
      resolve({ code: error ? error.code : 0, stdout, stderr });
    });
  });
const registered = notebook.registerNotebook({ subscriptions: [] }, vscodeStub, runFgx);


function stubNotebook(cells, uri) {
  const live = cells.map((cell) => ({
    kind: cell.kind,
    metadata: cell.metadata,
    document: { getText: () => cell.value }
  }));
  return { uri: { fsPath: uri }, getCells: () => live, cells: live };
}

(async () => {
  const data = await serializerEntry.serializer.deserializeNotebook(new TextEncoder().encode(notebookSource));
  const saved = new TextDecoder().decode(await serializerEntry.serializer.serializeNotebook(data));
  check(saved === notebookSource, "the serializer saves an unchanged notebook byte for byte");
  const live = stubNotebook(data.cells, notebookPath);
  const classify = live.cells.find((cell) => cell.document.getText().startsWith("cell classify"));
  await controller.executeHandler([classify], live);
  const run = classify.lastExecution;
  const mimes = (run.outputs || []).flatMap((output) => output.items.map((item) => item.mime));
  const all = JSON.stringify(run.outputs);
  check(
    run.success === true &&
      mimes.includes("text/markdown") &&
      mimes.includes("text/html") &&
      all.includes("2 of 4") &&
      all.includes("auth"),
    "running a cell runs the notebook through it and shows its outputs",
    all
  );

  const chartCell = live.cells.find((cell) => cell.document.getText().startsWith("cell chart"));
  await controller.executeHandler([chartCell], live);
  const chartRun = chartCell.lastExecution;
  const chartHtml = (chartRun.outputs || [])
    .flatMap((output) => output.items)
    .find((item) => item.mime === "text/html");
  check(
    chartRun.success === true && chartHtml && chartHtml.data.includes("<svg") && chartHtml.data.includes("Severity by service"),
    "a chart cell runs and shows its chart",
    JSON.stringify(chartRun.outputs).slice(0, 400)
  );

  // A notebook with a mistake is not run; the cell shows why.
  const broken = data.cells.map((cell) => {
    if (cell.value.startsWith("cell classify")) {
      return { ...cell, value: cell.value.replace("let gate: SeverityModel", "let gate: str") };
    }
    return cell;
  });
  const brokenLive = stubNotebook(broken, notebookPath);
  const brokenClassify = brokenLive.cells.find((cell) => cell.document.getText().startsWith("cell classify"));
  await controller.executeHandler([brokenClassify], brokenLive);
  const failed = brokenClassify.lastExecution;
  const message = JSON.stringify(failed.outputs);
  check(
    failed.success === false &&
      /[a-z_]*type_mismatch: /.test(message) &&
      !message.includes("was not run"),
    "a notebook with a mistake is not run, and the cell says why",
    message
  );

  // A cell that calls a capsule runs its foreign code only when the
  // workspace asks for live runs; otherwise it stops and says how to ask.
  const polyglotPath = path.join(repoRoot, "examples", "notebooks", "polyglot.fgx");
  const polyglotSource = fs.readFileSync(polyglotPath, "utf8").replace(/\r\n/g, "\n");
  const polyglotData = await serializerEntry.serializer.deserializeNotebook(new TextEncoder().encode(polyglotSource));
  const polyglot = stubNotebook(polyglotData.cells, polyglotPath);
  const helloCell = polyglot.cells.find((cell) => cell.document.getText().startsWith("cell hello "));
  const reportCell = polyglot.cells.find((cell) => cell.document.getText().startsWith("cell report"));
  settings.notebookLive = false;
  await controller.executeHandler([helloCell], polyglot);
  const refused = JSON.stringify(helloCell.lastExecution.outputs);
  check(
    helloCell.lastExecution.success === false &&
      refused.includes("capsule_call_not_permitted") &&
      refused.includes("hello_python") &&
      refused.includes("forgentex.notebookLive"),
    "a cell that calls foreign code stops unless live runs are on, and names the setting",
    refused.slice(0, 400)
  );
  // A later cell is not run when an earlier one stops the run, and says which.
  await controller.executeHandler([reportCell], polyglot);
  const skipped = JSON.stringify(reportCell.lastExecution.outputs);
  check(
    reportCell.lastExecution.success === false &&
      skipped.includes("@cell.hello stopped the run") &&
      skipped.includes("forgentex.notebookLive"),
    "a cell after one that stopped the run names that cell and why",
    skipped.slice(0, 400)
  );
  const hasRuntime = (command, flag = "--version") => cp.spawnSync(command, [flag], { encoding: "utf8" }).status === 0;
  if (hasRuntime("python") && hasRuntime("node") && hasRuntime("rustc") && hasRuntime(process.env.CXX || "g++")) {
    settings.notebookLive = true;
    await controller.executeHandler([helloCell], polyglot);
    const hellos = JSON.stringify(helloCell.lastExecution.outputs);
    check(
      helloCell.lastExecution.success === true &&
        ["Python", "TypeScript", "Rust", "C++"].every((language) => hellos.includes(`Hello from ${language}`)),
      "with live runs on, the hello cell runs Python, TypeScript, Rust, and C++ and shows each greeting",
      hellos.slice(0, 400)
    );
    await controller.executeHandler([reportCell], polyglot);
    const ran = JSON.stringify(reportCell.lastExecution.outputs);
    check(
      reportCell.lastExecution.success === true && ran.includes("95.9") && ran.includes("freezing"),
      "with live runs on, a cell runs its Python and TypeScript capsules and shows the results",
      ran.slice(0, 400)
    );
    settings.notebookLive = false;
  } else {
    console.log("skip live capsule cells (need python, node, rustc, and g++ on PATH)");
  }

  // Every cell names its language on its status bar.
  const tagOf = (cell) => (cellTags.provideCellStatusBarItems(cell) || []).map((item) => item.text).join(" | ");
  const tagFor = (start) => tagOf(polyglot.cells.find((cell) => cell.document.getText().startsWith(start)));
  check(
    tagFor("foreign hello_python") === "🐍 Python 3.13" &&
      tagFor("foreign hello_typescript") === "🔷 TypeScript node-24" &&
      tagFor("foreign hello_rust") === "🦀 Rust 2021" &&
      tagFor("foreign hello_cpp") === "⚙️ C++ c++17" &&
      tagFor("data readings") === "📄 Data · csv" &&
      tagFor("cell hello ") === "⭐ Forgentex cell" &&
      tagFor("struct Hello") === "⭐ Forgentex" &&
      polyglot.cells.filter((cell) => cell.kind === vscodeStub.NotebookCellKind.Markup).every((cell) => tagOf(cell) === ""),
    "every code cell is tagged with its language and icon, prose with none",
    polyglot.cells.map(tagOf).join(" / ")
  );
  check(
    tagOf({ kind: 2, metadata: { generatedBy: "Codex", request: "a table", checks: true }, document: { getText: () => "cell t effects [alloc]:\n    show(1)" } }) ===
      "⭐ Forgentex cell | ✨ Codex",
    "a cell an agent wrote names the agent",
    ""
  );
  check(
    notebook.cellTag("CAP hello_rust rust \"2021\" effects [alloc]", false).label === "Rust 2021" &&
      notebook.cellTag("@copy\nstruct Reading:", false).label === "Forgentex",
    "tags read the agent view's headers and skip annotations",
    ""
  );

  // The notebook's source for an agent is the .fgx file's text.
  const forAgents = await registered.humanSource(polyglot);
  check(forAgents === polyglotSource, "the notebook source given to agents is the file's text", "");

  // The switch between text and notebook is labelled on the status bar.
  vscodeStub.window.activeNotebookEditor = { notebook: { notebookType: "forgentex-notebook", uri: { fsPath: polyglotPath } } };
  registered.showSwitcher();
  const inNotebook = `${statusItem.text} ${statusItem.command} ${statusItem.shown}`;
  vscodeStub.window.activeNotebookEditor = undefined;
  vscodeStub.window.activeTextEditor = { document: { uri: { scheme: "file", fsPath: polyglotPath } } };
  registered.showSwitcher();
  const inText = `${statusItem.text} ${statusItem.command} ${statusItem.shown}`;
  vscodeStub.window.activeTextEditor = { document: { uri: { scheme: "file", fsPath: path.join(repoRoot, "README.md") } } };
  registered.showSwitcher();
  check(
    inNotebook === "$(file-code) Open as Text forgentex.openAsText true" &&
      inText === "$(notebook) Open as Notebook forgentex.openAsNotebook true" &&
      statusItem.shown === false,
    "the status bar offers the other editor for a .fgx file, and nothing for other files",
    `${inNotebook} / ${inText} / ${statusItem.shown}`
  );
  vscodeStub.window.activeTextEditor = undefined;

  // The agent view: every code and definition cell in `.fgai`, prose as prose.
  const viewSource = polyglotSource;
  const viewData = await serializerEntry.serializer.deserializeNotebook(new TextEncoder().encode(viewSource));
  const viewNotebook = {
    uri: { fsPath: polyglotPath },
    notebookType: "forgentex-notebook",
    cells: viewData.cells.map((cell, index) => {
      const live = { index, kind: cell.kind, metadata: cell.metadata, outputs: [], value: cell.value };
      live.document = { languageId: cell.languageId, getText: () => live.value };
      return live;
    })
  };
  viewNotebook.getCells = () => viewNotebook.cells;
  editedNotebook = viewNotebook;
  vscodeStub.window.activeNotebookEditor = { notebook: viewNotebook };
  await registeredCommands["forgentex.notebook.showAgentView"]();
  const codeCells = viewNotebook.cells.filter((cell) => cell.kind === vscodeStub.NotebookCellKind.Code);
  const capsule = viewNotebook.cells.find((cell) => cell.value.startsWith("CAP to_fahrenheit"));
  check(
    codeCells.every((cell) => cell.document.languageId === "forgentex-fgai") &&
      viewNotebook.cells.some((cell) => cell.value.startsWith("CELL load effects[alloc] {")) &&
      capsule && capsule.value.includes("def to_fahrenheit(celsius):"),
    "the agent view shows every code and definition cell in .fgai, foreign code as it is",
    codeCells.map((cell) => cell.value.split("\n")[0]).join(" | ")
  );
  check(
    viewNotebook.cells.filter((cell) => cell.kind === vscodeStub.NotebookCellKind.Markup).every((cell) => !cell.value.startsWith("MDCELL")),
    "prose stays prose in the agent view",
    ""
  );
  const asData = (notebook) => {
    const data = new NotebookData(notebook.cells.map((cell) => {
      const one = new NotebookCellData(cell.kind, cell.value, cell.document.languageId);
      one.metadata = cell.metadata;
      return one;
    }));
    data.metadata = viewData.metadata;
    return data;
  };
  const savedInAgentView = new TextDecoder().decode(await serializerEntry.serializer.serializeNotebook(asData(viewNotebook)));
  check(savedInAgentView === viewSource, "saving in the agent view writes the .fgx file byte for byte", "");

  // A cell runs from the agent view, as the human text it stands for.
  const reportInAgentView = viewNotebook.cells.find((cell) => cell.value.startsWith("CELL report"));
  settings.notebookLive = false;
  await controller.executeHandler([reportInAgentView], viewNotebook);
  check(
    JSON.stringify(reportInAgentView.lastExecution.outputs).includes("capsule_call_not_permitted"),
    "a cell runs from the agent view",
    JSON.stringify(reportInAgentView.lastExecution.outputs).slice(0, 300)
  );

  // An edited agent cell is converted; an invalid one refuses to be written.
  const loadCell = viewNotebook.cells.find((cell) => cell.value.startsWith("CELL load"));
  loadCell.value = loadCell.value.replace("show(readings)", "show(readings.len)");
  const converted = await notebook.humanValue(runFgx, loadCell);
  check(converted.includes("    show(readings.len)") && converted.startsWith("cell load effects [alloc]:"),
    "an edited agent cell is written as its .fgx", converted);
  loadCell.value = "CELL load effects[alloc] {\n  LET x: i64 =\n}";
  let refusal = "";
  try {
    await serializerEntry.serializer.serializeNotebook(asData(viewNotebook));
  } catch (error) {
    refusal = error.message;
  }
  check(/not valid \.fgai/.test(refusal), "an invalid agent cell is not written", refusal);
  loadCell.value = loadCell.metadata.forgentexView.agent;

  // And back: the human view is the file's text again, exactly.
  await registeredCommands["forgentex.notebook.showHumanView"]();
  const savedBack = new TextDecoder().decode(await serializerEntry.serializer.serializeNotebook(asData(viewNotebook)));
  check(
    viewNotebook.cells.every((cell) => cell.document.languageId !== "forgentex-fgai") &&
      viewNotebook.cells.every((cell) => !(cell.metadata || {}).forgentexView) &&
      savedBack === viewSource,
    "switching back to the human view restores every cell's text exactly",
    ""
  );

  fs.rmSync(scratchDir, { recursive: true, force: true });
  if (failures > 0) {
    console.error(`${failures} notebook check(s) failed`);
    process.exit(1);
  }
  console.log("all notebook checks passed");
})();
