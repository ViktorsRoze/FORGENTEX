#!/usr/bin/env node
// Checks for the Forgentex notebook editor (notebook.js).
//
// The file round trip and the output conversion are pure and run directly.
// The serializer and the cell runner are driven through a stubbed `vscode`
// against the real `fgx` binary, so running a cell is exercised end to end.
//
// Run: node test/notebook-check.js [path-to-fgx]

const crypto = require("crypto");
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

// A chart goes to the viewer as its data, with the drawn SVG and the text as
// alternatives for a host without the viewer.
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
    JSON.stringify([notebook.CHART_MIME, "image/svg+xml", "text/plain"]) &&
    JSON.parse(chartItems[0].data).series[0].values.join() === "1,2",
  "a chart goes to the viewer as its data, keeping its SVG and text",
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
// While true, no cell can run: the notebook has not chosen a kernel.
let unselected = false;
const ran = [];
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
    executeCommand: async (id, options) => {
      if (id === "notebook.selectKernel") {
        ran.push(options);
        unselected = false;
      }
    }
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
  NotebookCellOutputItem: Object.assign(
    class {
      constructor(data, mime) {
        Object.assign(this, { data, mime });
      }
    },
    {
      text: (data, mime) => ({ mime, data }),
      error: (error) => ({ mime: "application/vnd.code.notebook.error", data: error })
    }
  ),
  notebooks: {
    createNotebookController: (id, notebookType, label) => {
      controller = { id, notebookType, label, dispose: () => {} };
      controller.createNotebookCellExecution = (cell) => {
        if (unselected) {
          throw new Error("notebook controller is NOT associated to notebook");
        }
        const execution = { cell, outputs: null, success: null, updates: 0 };
        execution.replaceOutputItems = (items) => {
          execution.updates += 1;
          execution.outputs[0].items = items;
        };
        execution.token = { onCancellationRequested: (stop) => { execution.stop = stop; } };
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
const registered = notebook.registerNotebook({ subscriptions: [], extension: { id: "forgentex.forgentex-vscode" } }, vscodeStub, runFgx);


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
  // Running a cell runs those before it again, so what they asked an AI is
  // kept beside the notebook; a notebook that asks nobody gets no such file.
  const asking = { uri: { scheme: "file", fsPath: path.join(scratchDir, "asks.fgx") } };
  const keptFile = `${asking.uri.fsPath}.replies.json`;
  check(
    notebook.keptReplies(asking, "fs.read:data, ai:claude/opus").join(" ") === `--ai-replies ${keptFile}` &&
      notebook.keptReplies(asking, "net:ai.example.com").length === 0 &&
      notebook.keptReplies({ uri: { scheme: "untitled", fsPath: "Untitled-1" } }, "ai:codex").length === 0,
    "an AI's replies are kept beside the notebook, when it may ask one");
  fs.writeFileSync(keptFile, "{}");
  check(notebook.keptReplies(asking, "").length === 2, "replies that are kept are used without asking anyone");
  fs.unlinkSync(keptFile);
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
  const chartItem = (chartRun.outputs || []).flatMap((output) => output.items)[0];
  check(
    chartRun.success === true && chartItem && chartItem.mime === notebook.CHART_MIME && chartItem.data.includes("Severity by service"),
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

  // Media run in a cell: the display goes to the extension's own renderer.
  const mediaPath = path.join(repoRoot, "examples", "notebooks", "media.fgx");
  const mediaSource = fs.readFileSync(mediaPath, "utf8").replace(/\r\n/g, "\n");
  const mediaData = await serializerEntry.serializer.deserializeNotebook(new TextEncoder().encode(mediaSource));
  const mediaBook = stubNotebook(mediaData.cells, mediaPath);
  const shape = mediaBook.cells.find((cell) => /^cell shape/m.test(cell.document.getText()));
  await controller.executeHandler([shape], mediaBook);
  const [item, fallback] = shape.lastExecution.outputs[0].items;
  const model = JSON.parse(item.data);
  check(
    item.mime === notebook.MEDIA_MIME && model.mime === "model/obj" && /^\[The star, to turn: model\/obj/.test(fallback.data),
    "a cell that shows a 3D model hands it to the viewer, with a line of text for others",
    JSON.stringify(item).slice(0, 200)
  );
  const manifest = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
  const [renderer] = manifest.contributes.notebookRenderer;
  check(
    renderer.mimeTypes.includes(notebook.MEDIA_MIME) && renderer.mimeTypes.includes(notebook.BOARD_MIME) && fs.existsSync(path.join(root, renderer.entrypoint)),
    "the extension declares a renderer for each kind of output it makes",
    JSON.stringify(renderer)
  );

  // The viewer reads each kind of 3D model as triangles.
  const viewerDir = path.join(scratchDir, "viewer");
  fs.mkdirSync(viewerDir);
  fs.writeFileSync(path.join(viewerDir, "package.json"), '{"type": "module"}');
  const modules = fs.readdirSync(root).filter((name) => name === "renderer.js" || name.startsWith("viewer_"));
  modules.forEach((name) => fs.copyFileSync(path.join(root, name), path.join(viewerDir, name)));
  const viewerPath = path.join(viewerDir, "renderer.js");
  const viewer = await import(require("url").pathToFileURL(viewerPath).href);
  const star = viewer.parseModel("model/obj", new Uint8Array(Buffer.from(model.base64, "base64")));
  const square = viewer.parseModel("model/obj", new TextEncoder().encode("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1 2/2 3/3 -1\n"));
  const ascii = viewer.parseModel("model/stl", new TextEncoder().encode("solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 2 3\nendloop\nendfacet\nendsolid"));
  const binary = Buffer.alloc(134);
  binary.writeUInt32LE(1, 80);
  [0, 0, 0, 1, 0, 0, 0, 2, 3].forEach((value, index) => binary.writeFloatLE(value, 96 + index * 4));
  const stl = viewer.parseModel("model/stl", new Uint8Array(binary));
  check(
    star.positions.length === 20 * 9 && square.positions.length === 2 * 9 && ascii.positions.join() === stl.positions.join() &&
      stl.positions.slice(6).join() === "0,3,-2",
    "OBJ faces and both forms of STL are read, STL's z axis standing up",
    `${star.positions.length} ${square.positions.length} ${stl.positions}`
  );
  const points = Buffer.alloc(44);
  [0, 0, 0, 1, 0, 0, 0, 1, 0].forEach((value, index) => points.writeFloatLE(value, index * 4));
  [0, 1, 2].forEach((value, index) => points.writeUInt16LE(value, 36 + index * 2));
  const scene = Buffer.from(JSON.stringify({
    scenes: [{ nodes: [0] }], nodes: [{ translation: [10, 0, 0], scale: [2, 2, 2], children: [1] }, { mesh: 0 }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 }, indices: 1, material: 0 }] }],
    materials: [{ pbrMetallicRoughness: { baseColorFactor: [1, 0.5, 0, 1] } }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3 }, { bufferView: 1, componentType: 5123, count: 3 }],
    bufferViews: [{ byteOffset: 0 }, { byteOffset: 36 }]
  }).padEnd(600));
  const chunk = (type, data) => {
    const head = Buffer.alloc(8);
    head.writeUInt32LE(data.length, 0);
    head.writeUInt32LE(type, 4);
    return Buffer.concat([head, data]);
  };
  const glb = viewer.parseModel("model/gltf-binary", new Uint8Array(Buffer.concat([Buffer.from("glTF00000000"), chunk(0x4e4f534a, scene), chunk(0x004e4942, points)])));
  check(
    glb.positions.join() === "10,0,0,12,0,0,10,2,0" && glb.colors.slice(0, 3).join() === "1,0.5,0",
    "a binary glTF is read with its nodes' transforms and its base colour",
    `${glb.positions}`
  );
  let modelError = "";
  try {
    viewer.parseModel("model/obj", new TextEncoder().encode("v 0 0 0\nf 1 2 3\n"));
  } catch (error) {
    modelError = error.message;
  }
  check(/corner 2, which is not there/.test(modelError), "a model that is broken says how", modelError);

  // A rendered page carries the modules as one script, so no two may
  // declare one name, and an import must be a line of its own to leave out.
  const declared = modules.flatMap((name) =>
    Array.from(fs.readFileSync(path.join(root, name), "utf8").matchAll(/^(?:export )?(?:async )?(?:function|class|const|let) (\w+)/gm), (match) => match[1]));
  const twice = declared.filter((name, index) => declared.indexOf(name) !== index);
  check(twice.length === 0, "the viewer's modules can share one script", twice.join(", "));

  // Sound as frequencies: a 1 kHz tone is one bright band, at 1 kHz.
  const tone = Float32Array.from({ length: 8000 }, (_, i) => Math.sin((2 * Math.PI * 1000 * i) / 8000));
  const bands = viewer.spectrogram(tone, 5);
  const loudest = bands.map((band) => band.indexOf(Math.max(...band)));
  check(
    loudest.every((bin) => bin === 128) && Math.abs(bands[2][128]) < 0.2 && bands[2][300] < -80,
    "a spectrogram shows a tone at its frequency, at full strength, and nothing elsewhere",
    `${loudest} ${bands[2][128]} ${bands[2][300]}`
  );

  // Documents: delimited text, and the zip that Office files are.
  const documents = await import(require("url").pathToFileURL(path.join(viewerDir, "viewer_documents.js")).href);
  const parsedRows = documents.parseDelimited('\ufeffa,b\r\n"x, ""y""","two\nlines"\r\n\r\n1,\n', ",");
  check(JSON.stringify(parsedRows) === '[["a","b"],["x, \\"y\\"","two\\nlines"],["1",""]]', "CSV is read with its quotes and line breaks", JSON.stringify(parsedRows));
  const zlib = require("zlib");
  const packed = zlib.deflateRawSync("<w>hello hello hello</w>");
  const localHead = Buffer.alloc(30);
  localHead.writeUInt32LE(0x04034b50, 0);
  localHead.writeUInt16LE(5, 26);
  const entry = Buffer.alloc(46);
  entry.writeUInt32LE(0x02014b50, 0);
  entry.writeUInt16LE(8, 10);
  entry.writeUInt32LE(packed.length, 20);
  entry.writeUInt16LE(5, 28);
  const tail = Buffer.alloc(22);
  tail.writeUInt32LE(0x06054b50, 0);
  tail.writeUInt16LE(1, 10);
  tail.writeUInt32LE(35 + packed.length, 16);
  const zip = await documents.openZip(new Uint8Array(Buffer.concat([localHead, Buffer.from("a.xml"), packed, entry, Buffer.from("a.xml"), tail])));
  check((await zip.text("a.xml")) === "<w>hello hello hello</w>" && (await zip.text("b.xml")) === null, "a file in a zip is read out of it", zip.names.join());

  // Files kept in the notebook: small ones inside it, large ones beside it.
  const files = require(path.join(root, "files.js"));
  const small = path.join(scratchDir, "Star Map.svg");
  const large = path.join(scratchDir, "big talk.pdf");
  fs.writeFileSync(small, '<svg xmlns="http://www.w3.org/2000/svg">\n\n  <g/>\n</svg>\n');
  fs.writeFileSync(large, Buffer.concat([Buffer.from("%PDF-1.7\n"), crypto.randomBytes(300000)]));
  const bookPath = path.join(scratchDir, "book", "book.fgx");
  fs.mkdirSync(path.dirname(bookPath));
  const book = stubNotebook(data.cells, bookPath);
  book.uri.scheme = "file";
  book.notebookType = "forgentex-notebook";
  Object.defineProperty(book, "cellCount", { get: () => book.cells.length });
  const addedCells = [];
  const applyEdit = vscodeStub.workspace.applyEdit;
  vscodeStub.workspace.applyEdit = async (edit) => {
    for (const { index, inserted } of edit.edits) {
      inserted.forEach((cell, offset) => book.cells.splice(index + offset, 0, { ...cell, document: { getText: () => cell.value } }));
      addedCells.push(...inserted);
    }
    return true;
  };
  NotebookEdit.insertCells = (index, inserted) => ({ index, inserted });
  vscodeStub.window.activeNotebookEditor = { notebook: book, selections: [{ start: 0, end: 1 }] };
  await registeredCommands["forgentex.notebook.addFile"]([{ fsPath: small }, { fsPath: large }, { fsPath: small }]);
  vscodeStub.window.activeNotebookEditor = undefined;
  vscodeStub.workspace.applyEdit = applyEdit;
  const heads = addedCells.map((cell) => cell.value.split("\n")[0]);
  const split = (cell) => {
    const bytes = cell.outputs[0].items[0].data;
    const line = bytes.indexOf(10);
    return { about: JSON.parse(bytes.subarray(0, line).toString()), bytes: bytes.subarray(line + 1) };
  };
  const shownPdf = split(addedCells[1]);
  check(
    heads.join(" ") === "data star_map svg: blob big_talk application/pdf: data star_map_2 svg:" &&
      shownPdf.about.mime === "application/pdf" && shownPdf.about.title === "big talk.pdf" && shownPdf.bytes.equals(fs.readFileSync(large)) &&
      fs.existsSync(path.join(scratchDir, "book", ".fgstore")) && split(addedCells[0]).about.mime === "image/svg+xml",
    "files are added as sections under free names, shown at once, a large one's bytes kept beside the notebook",
    heads.join(" | ")
  );
  fs.writeFileSync(bookPath, await registered.humanSource(book));
  const whole = await runFgx(["check", bookPath], path.dirname(bookPath));
  const pdfCell = book.cells.find((cell) => cell.document.getText().startsWith("blob big_talk"));
  await controller.executeHandler([pdfCell], book);
  const again = pdfCell.lastExecution.outputs[0].items[0];
  check(
    whole.code === 0 && pdfCell.lastExecution.success && again.mime === notebook.FILE_MIME && again.data.length > 300000,
    "the notebook checks, and running a file's cell shows the file again",
    whole.stdout
  );
  const stored = path.join(scratchDir, "book", .../store "([^"]+)"/.exec(pdfCell.document.getText())[1].split("/"));
  fs.appendFileSync(stored, "x");
  await controller.executeHandler([pdfCell], book);
  const changedFile = JSON.stringify(pdfCell.lastExecution.outputs);
  check(!pdfCell.lastExecution.success && /not the ones the section declares/.test(changedFile), "a file changed behind the notebook's back is not shown", changedFile.slice(0, 200));
  check(
    cellTags.provideCellStatusBarItems({ ...pdfCell, kind: 2 })[0].text === "📎 File · application/pdf",
    "a file's cell is tagged as one",
    ""
  );
  const lean = files.withoutPayloads(`blob a image/png:\n    bytes 6\n    inline:\n        Zm9v\n        YmFy\n\n\ndata b txt:\n    content:\n        ${"y".repeat(7000)}\n\n\ncell c effects []:\n    show(1)\n`);
  check(
    lean.includes("(base64 left out)") && !lean.includes("Zm9v") && lean.includes("more characters left out") && lean.length < 6400 && lean.endsWith("\ncell c effects []:\n    show(1)\n") &&
      files.withoutPayloads(notebookSource) === notebookSource,
    "an agent is sent the notebook without its files' bytes, and otherwise word for word",
    lean.slice(0, 200)
  );

  // The knowledge graph: what the notebook is made of, and what uses what.
  const { notebookGraph } = require(path.join(root, "graph.js"));
  const map = notebookGraph([
    { prose: true, name: "intro", text: "# Sales\nSee `@cell.load`." },
    { text: "data sales csv:\n    content:\n        a,b" },
    { text: "struct Sale:\n    city: str\n\n\n@copy\nstruct Other:\n    a: i64" },
    { text: "# makes a Sale of nothing\nfn parse(line: str) -> Sale:\n    return Sale(city: \"Other\")" },
    { text: "cell load effects [alloc]:\n    let sales: Vec[Sale] = [parse(section_text(\"@data.sales\"))]" },
    { text: "cell total effects []:\n    show(f\"{sales.len}\")", author: "Codex" },
    { prose: true, name: "question", text: "@codex why?" },
    { prose: true, name: "codex_answer", text: "> 🌀 **Codex** · 5s\n\nBecause of @data.sales." }
  ]);
  const says = map.edges.map((edge) => `${edge.from} ${edge.label} ${edge.to}`);
  check(
    [
      "fn.parse uses struct.Sale", "cell.load uses fn.parse", "cell.load uses data.sales", "cell.load uses struct.Sale", "cell.total reads sales from cell.load",
      "agent.Codex wrote cell.total", "agent.Codex wrote prose.codex_answer", "prose.question answered by prose.codex_answer",
      "prose.codex_answer mentions data.sales", "prose.intro mentions cell.load"
    ].every((edge) => says.includes(edge)) && says.length === 10 && map.nodes.find((node) => node.id === "struct.Other").group === "Types",
    "a notebook's graph has its parts, the agents, and what each uses, reads, answers, or wrote",
    says.join(" | ")
  );
  const graphs = await import(require("url").pathToFileURL(path.join(viewerDir, "viewer_graphs.js")).href);
  const laid = graphs.layOut([{}, {}, {}, {}], [[0, 1]], 760, 420);
  const apart = (a, b) => Math.hypot(laid[a].x - laid[b].x, laid[a].y - laid[b].y);
  check(
    laid.every(({ x, y }) => x >= 47 && x <= 713 && y >= 21 && y <= 396) && apart(0, 1) < apart(0, 2) && apart(2, 3) > 40 &&
      JSON.stringify(laid) === JSON.stringify(graphs.layOut([{}, {}, {}, {}], [[0, 1]], 760, 420)),
    "a graph is laid out inside its frame, linked things nearer, the same way each time",
    JSON.stringify(laid)
  );
  check(graphs.ticks(0, 97).join() === "0,20,40,60,80,100" && graphs.ticks(-3, 4).includes(0) && graphs.ticks(0, 1, 5, true).join() === "0,1", "a chart's gridlines are at round values", graphs.ticks(0, 97).join());

  // The board: shown by running a cell, and never part of the file.
  const boarded = stubNotebook(data.cells, notebookPath);
  const boardCell = { kind: 2, metadata: { forgentexBoard: true }, document: { getText: () => "# Team (progress)" } };
  boarded.cells.splice(1, 0, boardCell);
  const without = await registered.humanSource(boarded);
  const added = await registered.humanSource(boarded, 2, "cell added effects []:\n    let a: i64 = 1");
  const savedBoard = new TextDecoder().decode(await serializerEntry.serializer.serializeNotebook({ metadata: data.metadata, cells: [...data.cells.slice(0, 1), { kind: 2, value: "# Team", languageId: "forgentex-fgx", metadata: { forgentexBoard: true } }, ...data.cells.slice(1)] }));
  const plain = await registered.humanSource(stubNotebook(data.cells, notebookPath), 1, "cell added effects []:\n    let a: i64 = 1");
  check(
    savedBoard === notebookSource && !without.includes("progress") && added === plain,
    "a board is left out of the saved file and of what agents read, and shifts no cell's place",
    ""
  );
  unselected = true;
  const work = await registered.startBoard(boardCell);
  work.show({ title: "Team", state: "working", rows: [{ who: "Codex", part: "Cell", state: "writing", time: "1s" }] });
  await new Promise((resolve) => setTimeout(resolve, 5));
  let stoppedWork = false;
  work.onStop(() => { stoppedWork = true; });
  work.show({ title: "Team", state: "done", rows: [] });
  await new Promise((resolve) => setTimeout(resolve, 5));
  work.end(true);
  work.show({ title: "late", state: "", rows: [] });
  await new Promise((resolve) => setTimeout(resolve, 5));
  const boardRun = boardCell.lastExecution;
  boardRun.stop();
  check(
    ran[0].extension === "forgentex.forgentex-vscode" && boardRun.success === true && boardRun.updates === 1 && stoppedWork &&
      boardRun.outputs[0].items[0].mime === notebook.BOARD_MIME && boardRun.outputs[0].items[1].data === "Team: done",
    "a board runs as a cell, choosing the kernel if none is, updates in place, and can be stopped",
    `${JSON.stringify(ran)} ${boardRun.updates}`
  );

  fs.rmSync(scratchDir, { recursive: true, force: true });
  if (failures > 0) {
    console.error(`${failures} notebook check(s) failed`);
    process.exit(1);
  }
  console.log("all notebook checks passed");
})();
