#!/usr/bin/env node
// Checks for generating notebook cells with coding agents (agents.js).
//
// The agent's program is a stand-in, test/fake-agent.js, run the way the
// real ones are: the prompt on standard input, the answer on standard output
// or in a file. Its cells are checked by the real `fgx`, so a run is
// exercised end to end without signing in to anything.
//
// Run: node test/agents-check.js [path-to-fgx]

const cp = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");
const Module = require("module");

const root = path.join(__dirname, "..");
const repoRoot = path.join(root, "..", "..", "..");
const fgxPath = process.argv[2] || newestBuild();
const fakeAgent = path.join(__dirname, "fake-agent.js");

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

const agents = require(path.join(root, "agents.js"));
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-agents-check-"));

const NOTEBOOK = [
  "cell intro markdown:",
  "    # Sales by city",
  "",
  "",
  "struct Sale:",
  "    city: str",
  "    amount: i64",
  "",
  "",
  "cell load effects [alloc]:",
  "    let sales: Vec[Sale] = [Sale(city: \"Riga\", amount: 12), Sale(city: \"Oslo\", amount: 30)]",
  "    show(sales)",
  ""
].join("\n");
const GOOD = [
  "cell total_sales effects [alloc]:",
  "    let total: i64 = 0",
  "    for sale in sales:",
  "        total += sale.amount",
  "    show(total)"
].join("\n");

const runFgx = (args, cwd) =>
  new Promise((resolve) => {
    cp.execFile(fgxPath, args, { cwd, maxBuffer: 32 * 1024 * 1024 }, (error, stdout, stderr) => {
      resolve({ code: error ? error.code : 0, stdout, stderr });
    });
  });

/** A stand-in agent, run by Node in the given mode. */
function fake(mode, extra = {}) {
  return {
    id: extra.id || "claude",
    name: extra.name || "Claude Code",
    mode: "background",
    icon: "✳️",
    program: process.execPath,
    args: [fakeAgent, mode, "{out}"],
    ...extra
  };
}

/** One background run of `agent`, checked against NOTEBOOK by the real fgx. */
async function runOnce(agent, request = "total of all sales") {
  const inserted = [];
  const run = {
    id: "t",
    agent,
    request,
    cellName: agents.cellNameFor(request, NOTEBOOK),
    started: Date.now(),
    status: "running"
  };
  const done = agents.runBackground(run, {
    notebook: NOTEBOOK,
    builtins: "fn show[T: Show](value: T) -> void",
    file: "sales.fgx",
    changed: () => {},
    check: (cell) => agents.checkCell(runFgx, NOTEBOOK, cell, "sales.fgx"),
    insert: async (finished) => {
      inserted.push(finished.cell);
    }
  });
  return { run, inserted, done };
}

(async () => {
  // 1. The agents installed are found in their extensions' folders.
  const exe = process.platform === "win32" ? ".exe" : "";
  const claudeDir = path.join(scratch, "anthropic.claude-code-2.1.0");
  const codexDir = path.join(scratch, "openai.chatgpt-26.1.0");
  const emptyDir = path.join(scratch, "openai.chatgpt-0.0.1");
  fs.mkdirSync(path.join(claudeDir, "resources", "native-binary"), { recursive: true });
  fs.writeFileSync(path.join(claudeDir, "resources", "native-binary", `claude${exe}`), "");
  fs.mkdirSync(path.join(codexDir, "bin", "windows-x86_64"), { recursive: true });
  fs.writeFileSync(path.join(codexDir, "bin", "windows-x86_64", `codex${exe}`), "");
  fs.mkdirSync(emptyDir, { recursive: true });
  const extensions = {
    "anthropic.claude-code": { extensionPath: claudeDir },
    "openai.chatgpt": { extensionPath: codexDir },
    "google.google-antigravity": { extensionPath: scratch }
  };
  const found = agents.findAgents((id) => extensions[id]);
  check(
    found.map((agent) => `${agent.id}:${agent.mode}`).join(" ") === "claude:background codex:background antigravity:handoff" &&
      found[0].program.endsWith(path.join("native-binary", `claude${exe}`)) &&
      found[1].program.endsWith(path.join("windows-x86_64", `codex${exe}`)),
    "Claude Code, Codex, and Antigravity are found by their extensions, with the programs they run",
    JSON.stringify(found)
  );
  check(
    agents.findAgents((id) => (id === "openai.chatgpt" ? { extensionPath: emptyDir } : undefined)).length === 0,
    "an agent whose program is missing, or which is not installed, is not offered",
    ""
  );
  check(
    agents.agentArgs({ id: "claude" }, "x").join(" ").includes("--tools  --no-session-persistence") &&
      agents.agentArgs({ id: "codex" }, "last.txt").join(" ") === "exec --ephemeral --skip-git-repo-check -s read-only -o last.txt",
    "agents run with no tools and nothing written, the prompt on standard input",
    ""
  );

  // 2. The prompt, and reading a cell out of an answer.
  const prompt = agents.cellPrompt({ request: "total of all sales", notebook: NOTEBOOK, builtins: "BUILTINS", cellName: "total_sales" });
  check(
    prompt.includes("<notebook>\n" + NOTEBOOK) && prompt.includes("BUILTINS") &&
      prompt.includes("Write a cell named total_sales for this request: total of all sales") &&
      prompt.includes("no code fences") && !prompt.includes("does not check"),
    "the prompt carries the rules, the built-ins, the notebook, and the request",
    prompt.slice(-300)
  );
  const repair = agents.cellPrompt({ request: "r", notebook: "", cellName: "c", previous: "cell c:", diagnostics: "type_mismatch @cell.c" });
  check(repair.includes("does not check") && repair.includes("type_mismatch @cell.c"), "a repair prompt carries the cell and the diagnostics", "");
  check(
    agents.extractCell(`Sure!\n\n\`\`\`fgx\n${GOOD}\n\`\`\`\nDone.`) === GOOD &&
      agents.extractCell(`Here you go:\n${GOOD}\n`) === GOOD &&
      agents.extractCell("struct S:\n    a: i64\n\ncell c effects []:\n    show(1)").startsWith("struct S:") &&
      agents.extractCell("I can't do that.") === null &&
      agents.extractCell("fn f() -> i64:\n    return 1") === null,
    "a cell is read out of fences and prose; an answer with no cell gives none",
    ""
  );
  check(
    agents.cellNameFor("Total sales by city!", NOTEBOOK) === "total_sales_city" &&
      agents.cellNameFor("show the load", NOTEBOOK) === "load_2" &&
      agents.cellNameFor("2024 totals", NOTEBOOK) === "cell_2024_totals" &&
      agents.cellNameFor("??", NOTEBOOK) === "generated",
    "a new cell is named from the request, never as an existing cell",
    [agents.cellNameFor("Total sales by city!", NOTEBOOK), agents.cellNameFor("show the load", NOTEBOOK), agents.cellNameFor("2024 totals", NOTEBOOK)].join(" ")
  );

  // 3. Runs, against the real checker.
  const log = path.join(scratch, "prompts.log");
  process.env.FAKE_AGENT_LOG = log;

  let { run, inserted, done } = await runOnce(fake("good"));
  await done;
  check(run.status === "ready" && run.attempts === 1 && inserted[0] === GOOD, "a cell that checks is inserted after one ask", JSON.stringify(run.status));

  fs.writeFileSync(log, "");
  ({ run, inserted, done } = await runOnce(fake("repair")));
  await done;
  const prompts = fs.readFileSync(log, "utf8").split("\n=====\n").filter(Boolean);
  check(
    run.status === "ready" && run.attempts === 2 && inserted[0] === GOOD &&
      prompts.length === 2 && prompts[1].includes("type_mismatch") && prompts[1].includes("let total: str = 0"),
    "a cell that does not check goes back once with the checker's diagnostics, and the fix is inserted",
    `${run.status} ${run.attempts} ${prompts.length}`
  );

  ({ run, inserted, done } = await runOnce(fake("never")));
  await done;
  check(
    run.status === "unchecked" && run.attempts === 2 && inserted.length === 1 && /type_mismatch @cell\.total_sales/.test(run.diagnostics),
    "a cell that still does not check is inserted, marked, with its diagnostics",
    `${run.status} ${run.diagnostics}`
  );

  ({ run, inserted, done } = await runOnce(fake("prose")));
  await done;
  check(run.status === "failed" && inserted.length === 0 && /no Forgentex cell/.test(run.error), "an answer with no cell inserts nothing", run.error);

  ({ run, inserted, done } = await runOnce(fake("fail")));
  await done;
  check(run.status === "failed" && /Not signed in/.test(run.error) && inserted.length === 0, "an agent that fails says why", run.error);

  ({ run, inserted, done } = await runOnce(fake("lastmessage", { id: "codex", name: "Codex" })));
  await done;
  check(run.status === "ready" && inserted[0] === GOOD, "an agent that writes its last message to a file, as Codex does, is read from it", run.status);

  ({ run, inserted, done } = await runOnce(fake("slow")));
  await new Promise((resolve) => setTimeout(resolve, 500));
  run.status = "stopped";
  run.child.kill();
  await done;
  check(run.status === "stopped" && inserted.length === 0, "a run can be stopped, and inserts nothing", run.status);

  // 4. In VS Code: Generate, the Agents view, and the hand-off.
  const registered = {};
  const executed = [];
  let clipboard = "";
  let applied = null;
  let picks = null;
  let request = "total of all sales";
  class TreeItem {
    constructor(label, collapsibleState) {
      this.label = label;
      this.collapsibleState = collapsibleState;
    }
  }
  const notebookUri = { fsPath: path.join(scratch, "sales.fgx") };
  const notebookStub = { notebookType: "forgentex-notebook", uri: notebookUri, cellCount: 3 };
  const vscodeStub = {
    EventEmitter: class {
      constructor() {
        this.event = () => ({ dispose: () => {} });
      }
      fire() {}
      dispose() {}
    },
    TreeItem,
    TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
    ThemeIcon: class {
      constructor(id) {
        this.id = id;
      }
    },
    ThemeColor: class {},
    NotebookCellKind: { Markup: 1, Code: 2 },
    NotebookCellData: class {
      constructor(kind, value, languageId) {
        Object.assign(this, { kind, value, languageId });
      }
    },
    NotebookEdit: { insertCells: (index, cells) => ({ index, cells }) },
    WorkspaceEdit: class {
      set(uri, edits) {
        this.uri = uri;
        this.edits = edits;
      }
    },
    extensions: { getExtension: () => undefined, onDidChange: () => ({ dispose: () => {} }) },
    env: { clipboard: { writeText: async (text) => { clipboard = text; } } },
    commands: {
      registerCommand: (id, handler) => {
        registered[id] = handler;
        return { dispose: () => {} };
      },
      executeCommand: async (id) => {
        executed.push(id);
      }
    },
    workspace: {
      applyEdit: async (edit) => {
        applied = edit;
        return true;
      },
      openTextDocument: async (options) => options
    },
    window: {
      activeNotebookEditor: { notebook: notebookStub, selections: [{ start: 1, end: 2 }] },
      registerTreeDataProvider: (id, provider) => {
        registered[`tree:${id}`] = provider;
        return { dispose: () => {} };
      },
      showQuickPick: async (items) => picks(items),
      showInputBox: async () => request,
      showInformationMessage: () => {},
      showTextDocument: async (document) => {
        registered.shown = document;
      }
    }
  };
  const originalResolve = Module._resolveFilename;
  Module._resolveFilename = function (name, ...rest) {
    return name === "vscode" ? "vscode" : originalResolve.call(this, name, ...rest);
  };
  require.cache.vscode = { id: "vscode", filename: "vscode", loaded: true, exports: vscodeStub };

  const installed = [
    fake("good"),
    fake("repair", { id: "codex", name: "Codex", icon: "🌀" }),
    { id: "antigravity", name: "Google Antigravity", mode: "handoff", icon: "🪐", commands: ["antigravity.startNewConversation", "antigravity.panel.focus"] }
  ];
  const view = agents.registerAgents({ subscriptions: [] }, vscodeStub, runFgx, { humanSource: async () => NOTEBOOK }, { findAgents: () => installed });
  const tree = registered["tree:forgentex.agents"];
  const roots = tree.getChildren();
  check(
    roots.map((root) => tree.getTreeItem(root).label).join(" | ") === "✳️ Claude Code | 🌀 Codex | 🪐 Google Antigravity",
    "the Agents view lists the agents installed",
    roots.map((root) => tree.getTreeItem(root).label).join(" | ")
  );

  // Two agents at once: each writes a cell, both are inserted after the selection.
  picks = (items) => items.filter((item) => item.agent.mode === "background");
  const inserts = [];
  vscodeStub.workspace.applyEdit = async (edit) => {
    inserts.push(edit.edits[0]);
    return true;
  };
  await registered["forgentex.agents.generate"]();
  const started = Date.now();
  while (view.runs.some((one) => ["running", "repairing"].includes(one.status)) && Date.now() - started < 60000) {
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const byAgent = Object.fromEntries(view.runs.map((one) => [one.agent.name, one.status]));
  check(
    byAgent["Claude Code"] === "ready" && byAgent.Codex === "ready" && inserts.length === 2 &&
      inserts.every((edit) => edit.index === 2 && edit.cells[0].value === GOOD && edit.cells[0].languageId === "forgentex-fgx") &&
      inserts.map((edit) => edit.cells[0].metadata.generatedBy).sort().join(",") === "Claude Code,Codex" &&
      executed.includes("forgentex.agents.focus"),
    "Generate with two agents runs both, and inserts each one's checked cell, tagged, after the selection",
    `${JSON.stringify(byAgent)} ${inserts.length}`
  );
  const claudeRoot = roots[0];
  const claudeRuns = tree.getChildren(claudeRoot);
  const runItem = tree.getTreeItem(claudeRuns[0]);
  check(
    claudeRuns.length === 1 && runItem.label === "total of all sales" && /^cell inserted · checks · \d+s$/.test(runItem.description) &&
      runItem.iconPath.id === "pass" && runItem.command.command === "forgentex.agents.showRun",
    "each run shows under its agent with its request, status, and time",
    `${runItem.label} / ${runItem.description}`
  );
  const codexDetails = tree.getChildren(tree.getChildren(roots[1])[0]).map((detail) => tree.getTreeItem(detail).label);
  check(
    codexDetails.includes("in sales.fgx, cell total_sales") && codexDetails.includes("asked again with the checker's diagnostics"),
    "a run's details say where its cell went, and that it was asked again",
    codexDetails.join(" | ")
  );
  await registered["forgentex.agents.showRun"](claudeRuns[0].run);
  check(
    registered.shown && registered.shown.content.includes("## The cell") && registered.shown.content.includes(GOOD),
    "a run opens as a page with its cell and the agent's answer",
    ""
  );

  // Antigravity: the request goes to its panel, on the clipboard.
  picks = (items) => items.filter((item) => item.agent.id === "antigravity");
  executed.length = 0;
  await registered["forgentex.agents.generate"]();
  const handed = view.runs.find((one) => one.agent.id === "antigravity");
  check(
    handed && handed.status === "handed off" && clipboard.includes("<notebook>") && clipboard.includes("total of all sales") &&
      executed.includes("antigravity.startNewConversation") && executed.includes("antigravity.panel.focus"),
    "Antigravity gets the request in a new conversation in its own panel, with the prompt on the clipboard",
    executed.join(" ")
  );

  // Clearing keeps only runs still working.
  registered["forgentex.agents.clear"]();
  check(view.runs.length === 0, "finished runs can be cleared", String(view.runs.length));

  fs.rmSync(scratch, { recursive: true, force: true });
  if (failures > 0) {
    console.error(`${failures} agent check(s) failed`);
    process.exit(1);
  }
  console.log("all agent checks passed");
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
