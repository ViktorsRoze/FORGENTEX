#!/usr/bin/env node
// Behavioural smoke test for the Forgentex VS Code extension.
//
// VS Code is not available here, so the `vscode` module is stubbed and the
// extension is driven directly. The `fgx` binary is real: diagnostics,
// formatting, and completion are exercised end to end against it.
//
// Run: node test/extension-smoke.js [path-to-fgx]

const cp = require("child_process");
const Module = require("module");
const path = require("path");
const fs = require("fs");
const os = require("os");

const root = path.join(__dirname, "..");
const repoRoot = path.join(root, "..", "..", "..");
// Prefer an explicit path, else whichever build is newer: a stale release
// binary silently lacks commands the extension now calls, which shows up as an
// empty view rather than an error.
const fgxPath = process.argv[2] || newestBuild();

function newestBuild() {
  const exe = process.platform === "win32" ? "fgx.exe" : "fgx";
  const candidates = ["release", "debug"]
    .map((profile) => path.join(repoRoot, "target", profile, exe))
    .filter((candidate) => fs.existsSync(candidate));
  candidates.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs);
  return candidates[0] || path.join(repoRoot, "target", "release", exe);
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

// ---------------------------------------------------------------- vscode stub
const registered = {
  commands: [],
  symbolProviders: 0,
  hoverProviders: 0,
  formattingProviders: 0,
  completionProviders: 0,
  debugAdapters: [],
  codeLensProviders: [],
  treeViews: [],
  handlers: {},
  executed: [],
  listeners: {}
};
const published = new Map();

class Position {
  constructor(line, character) {
    this.line = line;
    this.character = character;
  }
}
class Range {
  constructor(a, b, c, d) {
    if (typeof a === "number") {
      this.start = new Position(a, b);
      this.end = new Position(c, d);
    } else {
      this.start = a;
      this.end = b;
    }
  }
}
class Diagnostic {
  constructor(range, message, severity) {
    this.range = range;
    this.message = message;
    this.severity = severity;
  }
}
class CompletionItem {
  constructor(label, kind) {
    this.label = label;
    this.kind = kind;
  }
}
class TextEdit {
  constructor(range, newText) {
    this.range = range;
    this.newText = newText;
  }
  static replace(range, newText) {
    return new TextEdit(range, newText);
  }
}

let settings = {
  fgxPath,
  defaultDeps: "types,effects,tests",
  languageServiceMode: "cli",
  checkOnType: true,
  checkDelayMs: 400
};

const vscodeStub = {
  Position,
  Range,
  Diagnostic,
  CompletionItem,
  TextEdit,
  DiagnosticSeverity: { Error: 0, Warning: 1 },
  CompletionItemKind: { Keyword: 0, TypeParameter: 1, Constant: 2, EnumMember: 3 },
  SymbolKind: { Function: 0, Struct: 1, Object: 2 },
  Uri: { file: (p) => ({ fsPath: p, toString: () => `file://${p}` }) },
  languages: {
    createDiagnosticCollection: () => ({
      set: (uri, items) => published.set(uri.toString(), items),
      delete: (uri) => published.delete(uri.toString()),
      dispose: () => {}
    }),
    registerDocumentSymbolProvider: () => { registered.symbolProviders += 1; return { dispose: () => {} }; },
    registerHoverProvider: () => { registered.hoverProviders += 1; return { dispose: () => {} }; },
    registerDocumentFormattingEditProvider: () => { registered.formattingProviders += 1; return { dispose: () => {} }; },
    registerCompletionItemProvider: () => { registered.completionProviders += 1; return { dispose: () => {} }; },
    registerCodeLensProvider: (selector, provider) => {
      registered.codeLensProviders.push(provider);
      return { dispose: () => {} };
    }
  },
  commands: {
    registerCommand: (name, handler) => {
      registered.commands.push(name);
      registered.handlers[name] = handler;
      return { dispose: () => {} };
    },
    executeCommand: async (name, ...args) => {
      registered.executed.push([name, ...args]);
    }
  },
  debug: {
    registerDebugAdapterDescriptorFactory: (type, factory) => {
      registered.debugAdapters.push({ type, factory });
      return { dispose: () => {} };
    }
  },
  DebugAdapterExecutable: class {
    constructor(command, args, options) {
      this.command = command;
      this.args = args;
      this.options = options;
    }
  },
  workspace: {
    workspaceFolders: [{ uri: { fsPath: repoRoot } }],
    textDocuments: [],
    getConfiguration: () => ({ get: (key) => settings[key] }),
    onDidOpenTextDocument: (fn) => { registered.listeners.open = fn; return { dispose: () => {} }; },
    onDidSaveTextDocument: (fn) => { registered.listeners.save = fn; return { dispose: () => {} }; },
    onDidChangeTextDocument: (fn) => { registered.listeners.change = fn; return { dispose: () => {} }; },
    onDidCloseTextDocument: (fn) => { registered.listeners.close = fn; return { dispose: () => {} }; },
    openTextDocument: async (opts) => opts,
    findFiles: async () => [],
    registerNotebookSerializer: (type, serializer) => {
      registered.notebookSerializer = { type, serializer };
      return { dispose: () => {} };
    },
    onDidChangeNotebookDocument: () => ({ dispose: () => {} })
  },
  notebooks: {
    createNotebookController: (id, notebookType, label) => {
      registered.notebookController = { id, notebookType, label };
      return { id, notebookType, label, dispose: () => {} };
    },
    registerNotebookCellStatusBarItemProvider: (type, provider) => {
      registered.cellStatusBar = { type, provider };
      return { dispose: () => {} };
    }
  },
  extensions: {
    getExtension: () => undefined,
    onDidChange: () => ({ dispose: () => {} })
  },
  env: { clipboard: { writeText: async () => {} } },
  StatusBarAlignment: { Left: 1, Right: 2 },
  NotebookCellStatusBarAlignment: { Left: 1, Right: 2 },
  window: {
    activeTextEditor: undefined,
    activeNotebookEditor: undefined,
    onDidChangeActiveNotebookEditor: () => ({ dispose: () => {} }),
    createStatusBarItem: () => ({ show: () => {}, hide: () => {}, dispose: () => {} }),
    registerTreeDataProvider: (id, provider) => {
      registered.treeViews.push({ id, options: { treeDataProvider: provider } });
      return { dispose: () => {} };
    },
    setStatusBarMessage: () => {},
    showErrorMessage: (message) => { console.error(`  (popup) ${message}`); },
    showInformationMessage: () => {},
    showTextDocument: async () => {},
    createWebviewPanel: () => ({ webview: { html: "" }, dispose: () => {} }),
    createTreeView: (id, options) => {
      registered.treeViews.push({ id, options });
      return { dispose: () => {} };
    },
    onDidChangeActiveTextEditor: (fn) => {
      registered.listeners.activeEditor = fn;
      return { dispose: () => {} };
    }
  },
  ViewColumn: { One: 1, Two: 2, Beside: 3 },
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  TreeItem: class {
    constructor(label, collapsibleState) {
      this.label = label;
      this.collapsibleState = collapsibleState;
    }
  },
  ThemeIcon: class {
    constructor(id, color) {
      this.id = id;
      this.color = color;
    }
  },
  ThemeColor: class {
    constructor(id) {
      this.id = id;
    }
  },
  MarkdownString: class {
    constructor(value) {
      this.value = value;
    }
  },
  CodeLens: class {
    constructor(range, command) {
      this.range = range;
      this.command = command;
    }
  },
  EventEmitter: class {
    constructor() {
      this.event = () => ({ dispose: () => {} });
    }
    fire() {}
    dispose() {}
  },
  Uri: {
    file: (value) => ({ fsPath: value, toString: () => `file://${value}` })
  }
};

const originalResolve = Module._resolveFilename;
Module._resolveFilename = function (request, ...rest) {
  if (request === "vscode") {
    return "vscode";
  }
  return originalResolve.call(this, request, ...rest);
};
require.cache.vscode = { id: "vscode", filename: "vscode", loaded: true, exports: vscodeStub };

const extension = require(path.join(root, "extension.js"));

// ------------------------------------------------------------------ documents
function makeDocument(text, languageId, filePath) {
  const lines = text.split("\n");
  return {
    languageId,
    isUntitled: !filePath,
    isDirty: !filePath,
    uri: vscodeStub.Uri.file(filePath || `/virtual/buffer.${languageId === "forgentex-fgai" ? "fgai" : "fgx"}`),
    lineCount: lines.length,
    getText: () => text,
    lineAt: (i) => ({ text: lines[i], range: new Range(i, 0, i, lines[i].length) }),
    positionAt: (offset) => {
      const before = text.slice(0, offset).split("\n");
      return new Position(before.length - 1, before[before.length - 1].length);
    }
  };
}

async function main() {
  if (!fs.existsSync(fgxPath)) {
    console.error(`fgx binary not found at ${fgxPath}; build it with: cargo build --release --bin fgx`);
    process.exit(2);
  }

  // 1. activate() must wire every provider and command.
  const context = { subscriptions: [] };
  extension.activate(context);
  check(
    registered.notebookSerializer && registered.notebookSerializer.type === "forgentex-notebook",
    "activate registers the notebook serializer"
  );
  check(
    registered.notebookController && registered.notebookController.notebookType === "forgentex-notebook",
    "activate registers the notebook controller"
  );
  // Compared against the manifest rather than a fixed number, so adding a
  // command cannot quietly go unregistered and cannot break this check either.
  const contributed = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"))
    .contributes.commands.map((entry) => entry.command);
  const missing = contributed.filter((name) => !registered.commands.includes(name));
  check(
    missing.length === 0,
    `activate registers every contributed command (${registered.commands.length}/${contributed.length}${missing.length ? `, missing ${missing.join(", ")}` : ""})`
  );
  check(registered.symbolProviders === 4, `symbol providers for 4 languages (got ${registered.symbolProviders})`);
  check(registered.hoverProviders === 4, `hover providers for 4 languages (got ${registered.hoverProviders})`);
  check(registered.formattingProviders === 2, `formatting providers for 2 source languages (got ${registered.formattingProviders})`);
  check(registered.completionProviders === 2, `completion providers for 2 source languages (got ${registered.completionProviders})`);
  check(
    ["open", "save", "change", "close"].every((k) => typeof registered.listeners[k] === "function"),
    "automatic diagnostics subscribe to open/save/change/close"
  );

  // The debug adapter shim must run the same binary the extension checks with,
  // not whatever `fgx` happens to be on PATH.
  check(
    registered.debugAdapters.length === 1 && registered.debugAdapters[0].type === "forgentex",
    "a forgentex debug adapter factory is registered"
  );
  const descriptor = registered.debugAdapters[0].factory.createDebugAdapterDescriptor();
  check(
    descriptor.args.length === 1 && descriptor.args[0].endsWith("adapter.js"),
    `adapter descriptor runs adapter.js (got ${descriptor.args})`
  );
  check(
    descriptor.options.env.FORGENTEX_FGX_PATH === fgxPath,
    "adapter inherits the configured fgx path"
  );

  // 2. A dirty buffer with a type error must produce a diagnostic carrying the
  //    real code. `forgentex.diagnostics.v1` names that field `error`, so this
  //    fails if the extension reads `code` instead.
  const collection = {
    set: (uri, items) => published.set(uri.toString(), items),
    delete: (uri) => published.delete(uri.toString())
  };
  const broken = makeDocument('fn bad() -> i32:\n    return "x"\n', "forgentex-fgx", null);
  const count = await extension.__test.checkDocument(broken, collection, { quiet: true });
  const items = published.get(broken.uri.toString()) || [];
  check(count === 1, `dirty buffer yields 1 diagnostic (got ${count})`);
  check(items.length === 1 && items[0].code === "return_type_mismatch",
    `diagnostic code is return_type_mismatch (got ${items[0] && items[0].code})`);
  check(items.length === 1 && /expected i32, found str/.test(items[0].message),
    `diagnostic message carries expected/found (got ${items[0] && items[0].message})`);

  // 3. A clean on-disk file must publish an empty list, not a stale one.
  const cleanPath = path.join(repoRoot, "examples", "public_0_1", "portable_core.fgx");
  const clean = makeDocument(fs.readFileSync(cleanPath, "utf8"), "forgentex-fgx", cleanPath);
  const cleanCount = await extension.__test.checkDocument(clean, collection, { quiet: true });
  check(cleanCount === 0, `clean file yields 0 diagnostics (got ${cleanCount})`);

  // 4. Non-source documents must be ignored rather than sent to `fgx check`.
  const patch = makeDocument("OP REPLACE\n", "forgentex-fgp", null);
  check(await extension.__test.checkDocument(patch, collection, { quiet: true }) === null,
    "patch documents are not checked");
  // A notebook cell is one item of its notebook, which checks it whole when
  // the cell runs; checked alone it would be read without the other cells.
  const notebookCell = makeDocument("cell load:\n    show(parse(1))\n", "forgentex-fgx", null);
  notebookCell.uri = { ...(notebookCell.uri || {}), scheme: "vscode-notebook-cell" };
  check(await extension.__test.checkDocument(notebookCell, collection, { quiet: true }) === null,
    "notebook cells are not checked alone");

  // 5. Formatting must round-trip real source through `fgx fmt`.
  const formatter = new extension.__test.ForgentexFormattingProvider();
  const messy = makeDocument("fn  hello()  -> i32:\n    return   42\n", "forgentex-fgx", null);
  const edits = await formatter.provideDocumentFormattingEdits(messy);
  check(Array.isArray(edits) && edits.length === 1 && /fn hello\(\) -> i32/.test(edits[0].newText),
    "formatting normalises spacing via fgx fmt");
  const commented = makeDocument("# keep me\nfn  hello()  -> i32:\n    return   42  # and me\n", "forgentex-fgx", null);
  const commentEdits = await formatter.provideDocumentFormattingEdits(commented);
  check(Array.isArray(commentEdits) && commentEdits.length === 1 &&
    commentEdits[0].newText === "# keep me\nfn hello() -> i32:\n    return 42  # and me\n",
    `formatting keeps a file's comments (got ${JSON.stringify(commentEdits)})`);
  // A file that cannot be formatted is left as it is, and the status bar says
  // why.
  const statusMessages = [];
  const setStatus = vscodeStub.window.setStatusBarMessage;
  vscodeStub.window.setStatusBarMessage = (message) => { statusMessages.push(message); };
  const unparsed = makeDocument("fn hello( -> i32:\n    return 42\n", "forgentex-fgx", null);
  const unparsedEdits = await formatter.provideDocumentFormattingEdits(unparsed);
  vscodeStub.window.setStatusBarMessage = setStatus;
  check(Array.isArray(unparsedEdits) && unparsedEdits.length === 0 && statusMessages.length === 1,
    `a file that does not parse is left alone, and the status bar says why (got ${JSON.stringify(statusMessages)})`);

  // 6. Completion must be context sensitive.
  const completer = new extension.__test.ForgentexCompletionProvider();
  const effectsDoc = makeDocument("fn f() -> i32 effects [", "forgentex-fgx", null);
  const inEffects = completer.provideCompletionItems(effectsDoc, new Position(0, 23));
  check(inEffects.every((i) => i.detail === "Forgentex effect") && inEffects.some((i) => i.label === "fs.read"),
    "completion inside effects[...] offers only effects");

  const bindDoc = makeDocument("    bind samples ", "forgentex-fgx", null);
  const inBind = completer.provideCompletionItems(bindDoc, new Position(0, 17));
  check(inBind.length === 4 && inBind.map((i) => i.label).join(",") === "read,rw,move,update",
    `completion after bind offers the 4 modes (got ${inBind.map((i) => i.label).join(",")})`);

  const general = completer.provideCompletionItems(makeDocument("fo", "forgentex-fgx", null), new Position(0, 2));
  check(general.some((i) => i.label === "foreign") && general.some((i) => i.label === "Vec"),
    "general completion offers keywords and types");

  const agent = completer.provideCompletionItems(makeDocument("W", "forgentex-fgai", null), new Position(0, 1));
  check(agent.some((i) => i.label === "WH") && !agent.some((i) => i.label === "while"),
    "agent completion offers dense tokens, not human keywords");

  // 7. Disabling the language service must stop all CLI work.
  settings = { ...settings, languageServiceMode: "disabled" };
  check(await extension.__test.checkDocument(broken, collection, { quiet: true }) === null,
    "languageServiceMode=disabled suppresses checking");
  settings = { ...settings, languageServiceMode: "cli" };

  // 8. The project filesystem view: a file's sections, grouped, with every
  //     remark hanging under the thing it is about. Driven against the real
  //     CLI, so a change to the `fgx fs` output shape fails here.
  const projectFs = require("../projectFs.js");
  check(
    registered.treeViews.some((view) => view.id === "forgentex.projectFilesystem"),
    "activate registers the project filesystem view"
  );
  const agentsView = registered.treeViews.find((view) => view.id === "forgentex.agents");
  check(
    agentsView && agentsView.options.treeDataProvider.getChildren().length === 0 &&
      registered.cellStatusBar && registered.cellStatusBar.type === "forgentex-notebook",
    "activate registers the Agents view, empty with no agent installed, and the notebook's cell tags"
  );

  const projectDir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-fsview-"));
  const projectFile = path.join(projectDir, "project.fgx");
  fs.writeFileSync(
    projectFile,
    [
      "data sales csv:",
      '    created "2026-09-20T09:00:00Z" by "human:viktor"',
      "    content:",
      "        region,units",
      "        north,120",
      "",
      "blob logo image/png:",
      "    bytes 6",
      '    sha256 "c3ab8ff13720e8ad9047dd39466b3c8974e592c2fa383d4a3960714caef0c4f2"',
      "    inline:",
      "        Zm9vYmFy",
      "",
      'note n1 on "@data.sales":',
      '    by "agent:claude-opus-5"',
      '    status "open"',
      "    text:",
      "        North looks doubled.",
      "",
      "fn total(a: i32, b: i32) -> i32:",
      "    return a + b",
      ""
    ].join("\n")
  );

  const provider = new projectFs.__test.ProjectFsProvider();
  await provider.load({
    languageId: "forgentex-fgx",
    uri: vscodeStub.Uri.file(projectFile)
  });
  const groups = provider.getChildren();
  check(
    groups.map((group) => group.label).join(",") === "Data,Bytes",
    `sections are grouped (got ${groups.map((g) => g.label).join(",") || "nothing"})`
  );
  const dataRows = groups[0] ? provider.getChildren(groups[0]) : [];
  check(
    dataRows.length === 1 && dataRows[0].entry.id === "@data.sales",
    "the data group lists the carried payload"
  );
  check(
    dataRows[0] && provider.getChildren(dataRows[0]).length === 1,
    "a remark hangs under the section it is about"
  );
  const noteRow = dataRows[0] && provider.getChildren(dataRows[0])[0];
  check(
    noteRow && noteRow.entry.agent === true && noteRow.description.includes("agent"),
    "an agent's remark is marked as one"
  );
  const blobRow = groups[1] ? provider.getChildren(groups[1])[0] : null;
  check(
    blobRow && blobRow.description.includes("image/png") && blobRow.description.includes("6 B"),
    `a blob shows its type and size (got ${blobRow ? blobRow.description : "nothing"})`
  );

  // A preview renders a payload for what it is, rather than as text.
  const png = projectFs.__test.blobPreviewHtml("@blob.logo", "image/png", Buffer.from("foobar"));
  check(png.includes("<img src=\"data:image/png;base64,"), "an image blob previews as an image");
  const opaque = projectFs.__test.blobPreviewHtml(
    "@blob.raw",
    "application/octet-stream",
    Buffer.from([0, 1, 2, 250])
  );
  check(
    opaque.includes("00000000") && opaque.includes("00 01 02 fa"),
    "an opaque blob previews as a hex dump"
  );
  fs.rmSync(projectDir, { recursive: true, force: true });

  // 9. Spelling: Code Spell Checker, when installed, is given Forgentex's
  //    words, and leaves a capsule's foreign code alone.
  let spellConfig = null;
  vscodeStub.extensions.getExtension = (id) =>
    id === "streetsidesoftware.code-spell-checker"
      ? { isActive: false, activate: async () => ({ registerConfig: (file) => { spellConfig = file; } }) }
      : undefined;
  const registeredSpelling = await extension.__test.registerSpelling(root);
  vscodeStub.extensions.getExtension = () => undefined;
  const noChecker = await extension.__test.registerSpelling(root);
  check(
    registeredSpelling === true && noChecker === false &&
      spellConfig === path.join(root, "cspell", "cspell-ext.json") && fs.existsSync(spellConfig),
    "the spell checker, when installed, is given the extension's Forgentex spelling"
  );

  const cspell = JSON.parse(fs.readFileSync(path.join(root, "cspell", "cspell-ext.json"), "utf8"));
  const pattern = (name) => {
    const [, body, flags] = /^\/(.*)\/([a-z]*)$/s.exec(cspell.patterns.find((entry) => entry.name === name).pattern);
    return new RegExp(body, flags);
  };
  /** The lines of `text` a pattern covers, by number. */
  const covered = (text, regex) => {
    const lines = new Set();
    for (const match of text.matchAll(regex)) {
      const first = text.slice(0, match.index).split("\n").length - 1;
      const last = first + match[0].replace(/\n$/, "").split("\n").length - 1;
      for (let line = first; line <= last; line += 1) {
        lines.add(line);
      }
    }
    return lines;
  };
  const polyglotFile = path.join(repoRoot, "examples", "notebooks", "polyglot.fgx");
  const polyglotText = fs.readFileSync(polyglotFile, "utf8").replace(/\r\n/g, "\n");
  const polyglotAgent = cp.spawnSync(fgxPath, ["fmt", polyglotFile, "--to", "fgai"], { encoding: "utf8" }).stdout;
  for (const [label, text, regex] of [
    [".fgx", polyglotText, pattern("forgentex-capsule-code")],
    [".fgai", polyglotAgent, pattern("forgentex-capsule-code-fgai")]
  ]) {
    const lines = text.split("\n");
    const skipped = covered(text, regex);
    const foreign = ["def hello_python", "export function hello_typescript", "pub extern \"C\" fn hello_rust", "#include \"types.h\"", "std::memcpy"];
    // Forgentex's own lines, by the shapes the formatter writes: item heads
    // at the margin, a capsule's fields, and the hello cell's statements.
    const ours = /^(?:foreign|cell|struct|fn|data) |^ {4}(?:output|sandbox) |^ {4}(?:let hellos|show\()|^(?:CAP|ENDCAP|CELL|MDCELL|ENDCELL|S|F|DATA)\b|^ {2}(?:OUT|SBX) /;
    const missed = foreign.filter((needle) => !lines.some((line, index) => line.includes(needle) && skipped.has(index)));
    const wrong = lines.filter((line, index) => skipped.has(index) && ours.test(line));
    check(
      missed.length === 0 && wrong.length === 0,
      `the spell checker skips foreign code in ${label}, and only that`,
      `missed ${missed.join(", ")}; skipped ${wrong.slice(0, 3).join(" | ")}`
    );
  }
  const pointer = pattern("forgentex-fgai-pointer");
  check(
    "IN text &mutstr".match(pointer)[0] === "&mutstr" && "F bad(ptr *constu8)".match(pointer)[0] === "*constu8" &&
      "let a = &x * b".match(pointer) === null,
    "the spell checker reads .fgai's &mutstr and *constu8 as types"
  );

  const words = new Set(
    fs.readFileSync(path.join(root, "cspell", "forgentex-words.txt"), "utf8")
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && !line.startsWith("#"))
      .map((word) => word.toLowerCase())
  );
  const builtinNames = [...cp.spawnSync(fgxPath, ["builtins"], { encoding: "utf8" }).stdout.matchAll(/^ {2}fn ([a-z_0-9]+)/gm)].map((m) => m[1]);
  const unknown = [...new Set(builtinNames.flatMap((name) => name.split("_")).filter((part) => /^[a-z]{4,}$/.test(part) && !words.has(part)))];
  check(
    builtinNames.length > 50 && unknown.length === 0,
    `every built-in's name is a word to the spell checker (${builtinNames.length} built-ins)`,
    `cspell/forgentex-words.txt lacks ${unknown.join(", ")}`
  );

  // 10. No scratch mirror files may survive a run.
  const leaked = fs.readdirSync(os.tmpdir()).filter((f) => f.startsWith("forgentex-check-"));
  check(leaked.length === 0, `no scratch files leaked (found ${leaked.length})`);

  if (failures > 0) {
    console.error(`\n${failures} check(s) failed`);
    process.exit(1);
  }
  console.log("\nall extension smoke checks passed");
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
