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
const accounts = require(path.join(root, "accounts.js"));
const team = require(path.join(root, "team.js"));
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
  const home = path.join(scratch, "home");
  const found = agents.findAgents((id) => extensions[id], process.platform, home);
  check(
    found.map((agent) => `${agent.id}:${agent.mode}`).join(" ") === "claude:background codex:background antigravity:handoff" &&
      found[0].program.endsWith(path.join("native-binary", `claude${exe}`)) &&
      found[1].program.endsWith(path.join("windows-x86_64", `codex${exe}`)),
    "Claude Code, Codex, and Antigravity are found by their extensions, with the programs they run",
    JSON.stringify(found)
  );
  fs.mkdirSync(path.join(home, ".gemini", "bin"), { recursive: true });
  fs.writeFileSync(path.join(home, ".gemini", "bin", `agy${exe}`), "");
  const google = agents.findAgents((id) => extensions[id], process.platform, home)[2];
  check(
    google.mode === "background" && google.program.endsWith(`agy${exe}`),
    "Antigravity runs in the background once its program is there",
    JSON.stringify(google)
  );
  check(
    agents.findAgents((id) => (id === "openai.chatgpt" ? { extensionPath: emptyDir } : undefined)).length === 0,
    "an agent whose program is missing, or which is not installed, is not offered",
    ""
  );
  const googleArgs = agents.agentArgs({ id: "antigravity" }, "x");
  const denied = JSON.parse(googleArgs[googleArgs.indexOf("--settings") + 1]).permissions.deny;
  check(
    agents.agentArgs({ id: "claude" }, "x").join("|").includes("--tools||--no-session-persistence") &&
      agents.agentArgs({ id: "codex" }, "last.txt").join(" ") === "exec --ephemeral --skip-git-repo-check -s read-only --json -o last.txt" &&
      ["read_file(*)", "write_file(*)", "command(*)", "read_url(*)", "execute_url(*)", "mcp(*)"].every((rule) => denied.includes(rule)),
    "agents run with no tools and nothing written, the prompt on standard input",
    ""
  );
  check(
    agents.agentArgs({ id: "claude", model: "fable" }, "x").slice(-2).join(" ") === "--model fable" &&
      agents.agentArgs({ id: "codex", model: "gpt-6-sol" }, "x").join(" ").includes("-m gpt-6-sol") &&
      !agents.agentArgs({ id: "claude", model: "--dangerously-skip-permissions" }, "x").includes("--dangerously-skip-permissions"),
    "a chosen model is passed on, and a model's name can never be an option",
    ""
  );

  // What each program prints, as recorded from the real ones.
  const said = (id, stdout, extra) => accounts.parseReply({ id, name: id }, { exit: 0, stdout, stderr: "", lastMessage: null, ...extra });
  const claudeSaid = said("claude", JSON.stringify({
    type: "result", is_error: false, result: "PONG",
    usage: { input_tokens: 2, cache_creation_input_tokens: 3266, cache_read_input_tokens: 649, output_tokens: 5 },
    modelUsage: { "claude-haiku-5-5": { outputTokens: 14, costUSD: 0.0001 }, "claude-opus-5-6": { outputTokens: 5, costUSD: 0.026 } }
  }));
  const codexSaid = said("codex", '{"type":"turn.started"}\n{"type":"turn.completed","usage":{"input_tokens":12466,"output_tokens":6}}\n', { lastMessage: "PONG" });
  const googleSaid = said("antigravity", 'warning\n{"event":"init"}\n{"event":"result","result":{"status":"SUCCESS","response":"PONG\\n","usage":{"input_tokens":12761,"output_tokens":29}}}\n');
  check(
    claudeSaid.answer === "PONG" && claudeSaid.model === "claude-opus-5-6" && claudeSaid.usage.input === 3917 &&
      codexSaid.answer === "PONG" && codexSaid.usage.input === 12466 && googleSaid.answer === "PONG\n" && googleSaid.usage.output === 29,
    "each program's answer, model, and tokens are read from what it prints",
    JSON.stringify([claudeSaid, codexSaid, googleSaid])
  );
  const noCredits = said("claude", '{"type":"result","is_error":true,"api_error_code":"credits_required","result":"Fable 5.2 requires usage credits."}', { exit: 1 });
  const googleFailed = said("antigravity", '{"event":"result","result":{"status":"ERROR","response":"","error":"authentication required"}}', { exit: 1 });
  check(
    !noCredits.ok && noCredits.code === "credits_required" && /usage credits/.test(noCredits.error) && googleFailed.error === "authentication required" &&
      said("claude", "", { exit: 1, stderr: "boom" }).error === "boom",
    "a refused run says why, and a model the plan does not cover is told apart",
    JSON.stringify([noCredits, googleFailed])
  );
  const signedIn = await accounts.accountStatus({ id: "claude" }, async () => ({ ok: true, stdout: '{"loggedIn":true,"planTier":"pro","email":"a@b.c"}' }));
  const listed = await accounts.listModels({ id: "antigravity" }, async () => ({ ok: true, stdout: "Fetching available models...\ngemini-4-neon-high\tGemini Neon (High)\r\n" }));
  check(
    signedIn.signedIn && signedIn.plan === "pro" && !JSON.stringify(signedIn).includes("a@b.c") &&
      listed.length === 1 && listed[0].id === "gemini-4-neon-high" && listed[0].label === "Gemini Neon (High)",
    "an account's sign-in, plan, and models are read, and its address is not kept",
    JSON.stringify([signedIn, listed])
  );

  const seen = [
    ["claude", '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}'],
    ["claude", '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}'],
    ["claude", '{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.09}}}}'],
    ["codex", '{"type":"turn.started"}'],
    ["codex", '{"type":"item.completed","item":{"type":"agent_message","text":"Done"}}'],
    ["antigravity", '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"A st"}}'],
    ["antigravity", "warning: x"]
  ].map(([id, line]) => JSON.stringify(accounts.parseProgress({ id }, line)));
  check(
    seen.join(" ") === '{"text":"Hi"} {"doing":"thinking"} {"limit":0.09} {"doing":"thinking"} {"text":"Done"} {"text":"A st"} null',
    "what each program says while it works is read: its words, that it thinks, and how much of the limit is used",
    seen.join(" ")
  );

  // Who a question is for, and what a plan may say.
  const askedOf = (text) => {
    const ask = team.parseAsk(text);
    return `${ask.mode}:${ask.to.join("+")}:${ask.request}`;
  };
  check(
    askedOf("@codex, @google what now?") === "direct:codex+antigravity:what now?" && askedOf("why?") === "direct:master:why?" &&
      askedOf("@team build it") === "delegate::build it" && askedOf("@council which?") === "council::which?" &&
      askedOf("@cell.load is slow") === "direct:master:@cell.load is slow" && askedOf("ask @codex") === "direct:master:ask @codex",
    "a question goes to the agents it starts by naming, or to the master",
    [askedOf("@codex, @google what now?"), askedOf("@cell.load is slow")].join(" | ")
  );
  const crew = [{ id: "codex" }, { id: "antigravity" }];
  const problem = (text) => team.parsePlan(text, crew).problem || "ok";
  check(
    problem('{"tasks": []}') === "ok" && /not JSON/.test(problem("no")) && /not one of/.test(problem('{"tasks":[{"to":"x","kind":"cell","task":"t"}]}')) &&
      /not a kind/.test(problem('{"tasks":[{"to":"codex","kind":"shell","task":"t"}]}')) &&
      /the most is 4/.test(problem(JSON.stringify({ tasks: Array(5).fill({ to: "codex", kind: "cell", task: "t" }) }))),
    "a master's plan is used only if it names real workers, known kinds, and few parts",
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
  let picks = null;
  let request = "total of all sales";
  class TreeItem {
    constructor(label, collapsibleState) {
      this.label = label;
      this.collapsibleState = collapsibleState;
    }
  }
  const notebookUri = { fsPath: path.join(scratch, "sales.fgx") };
  // A notebook that takes edits, its cells sharing the document's source.
  const cells = [];
  const notebookStub = {
    notebookType: "forgentex-notebook",
    uri: notebookUri,
    get cellCount() {
      return cells.length;
    },
    cellAt: (index) => cells[index]
  };
  const addCell = (at, value, kind, metadata) => {
    cells.splice(at, 0, { value, kind, metadata: metadata || {}, notebook: notebookStub, document: { getText: () => value }, get index() { return cells.indexOf(this); } });
    return cells[at];
  };
  const sourceOf = (value, kind, name) =>
    kind === 1 ? `cell ${name} markdown:\n${value.split("\n").map((line) => (line ? `    ${line}` : "")).join("\n")}` : value;
  const humanSource = async (notebook, at, extra) => {
    at -= cells.slice(0, at).filter((cell) => cell.metadata.forgentexBoard).length;
    const parts = cells.filter((cell) => !cell.metadata.forgentexBoard).map((cell) => sourceOf(cell.value, cell.kind, cell.metadata.name));
    if (extra !== undefined) {
      parts.splice(at, 0, extra);
    }
    return `${parts.join("\n\n\n")}\n`;
  };
  const resetNotebook = () => {
    cells.length = 0;
    addCell(0, "# Sales by city", 1, { name: "intro" });
    addCell(1, NOTEBOOK.slice(NOTEBOOK.indexOf("struct"), NOTEBOOK.indexOf("cell load")).trimEnd(), 2);
    addCell(2, NOTEBOOK.slice(NOTEBOOK.indexOf("cell load")).trimEnd(), 2);
    addCell(3, "cell last effects []:\n    let shown: i64 = 1", 2);
  };
  resetNotebook();
  let fromBoard = null;
  let notice = null;
  let withBoard = false;
  const boardShown = [];
  let boardStop = null;
  let boardEnded = null;
  const startBoard = () => {
    boardShown.length = 0;
    boardEnded = null;
    return { show: (board) => boardShown.push(board), end: (ok) => { boardEnded = ok; }, onStop: (stop) => { boardStop = stop; } };
  };
  const config = {};
  const stored = {};
  let warning = null;
  let answerWarning = () => undefined;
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
    ConfigurationTarget: { Global: 1 },
    NotebookCellKind: { Markup: 1, Code: 2 },
    NotebookCellData: class {
      constructor(kind, value, languageId) {
        Object.assign(this, { kind, value, languageId });
      }
    },
    NotebookEdit: { insertCells: (index, cells) => ({ index, cells }), deleteCells: (range) => ({ index: range.start, cells: [], remove: range.end - range.start }) },
    NotebookRange: class {
      constructor(start, end) {
        Object.assign(this, { start, end });
      }
    },
    NotebookCellOutput: class {
      constructor(items) {
        this.items = items;
      }
    },
    NotebookCellOutputItem: { text: (data, mime) => ({ data, mime }) },
    WorkspaceEdit: class {
      set(uri, edits) {
        this.uri = uri;
        this.edits = edits;
      }
    },
    extensions: { getExtension: () => undefined, onDidChange: () => ({ dispose: () => {} }) },
    env: { clipboard: { writeText: async (text) => { clipboard = text; } } },
    notebooks: {
      createRendererMessaging: () => ({ onDidReceiveMessage: (handler) => { fromBoard = handler; return { dispose: () => {} }; } })
    },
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
      getConfiguration: () => ({
        get: (key) => config[key],
        update: async (key, value, target) => {
          config[key] = value;
          config.target = target;
        }
      }),
      applyEdit: async (edit) => {
        for (const { index, cells: added, remove } of edit.edits) {
          cells.splice(index, remove || 0);
          added.forEach((data, offset) => {
            addCell(index + offset, data.value, data.kind, data.metadata).outputs = data.outputs;
          });
        }
        return true;
      },
      openTextDocument: async (options) => options
    },
    ProgressLocation: { Notification: 15 },
    window: {
      withProgress: async (options, work) => {
        notice = { title: options.title, open: true };
        await work({}, { onCancellationRequested: (cancel) => { notice.cancel = cancel; } });
        notice.open = false;
      },
      activeNotebookEditor: { notebook: notebookStub, selections: [{ start: 2, end: 3 }] },
      registerTreeDataProvider: (id, provider) => {
        registered[`tree:${id}`] = provider;
        return { dispose: () => {} };
      },
      showQuickPick: async (items) => picks(items),
      showInputBox: async () => request,
      showInformationMessage: () => {},
      showWarningMessage: async (message, ...buttons) => {
        warning = message;
        return answerWarning(buttons);
      },
      createTerminal: (options) => {
        registered.terminal = options;
        return { show: () => {} };
      },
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
  const view = agents.registerAgents(
    { subscriptions: [], globalState: { get: (key) => stored[key], update: async (key, value) => { stored[key] = value; } } },
    vscodeStub,
    runFgx,
    { humanSource, startBoard: (cell) => (withBoard ? startBoard(cell) : null) },
    {
      findAgents: () => installed,
      accountStatus: async (agent) => ({ signedIn: agent.id !== "codex", plan: agent.id === "claude" ? "pro" : null, expires: null }),
      listModels: async () => [{ id: "fable", label: "fable" }, { id: "opus", label: "opus" }],
      shuffle: (list) => [...list].reverse()
    }
  );
  const tree = registered["tree:forgentex.agents"];
  const roots = tree.getChildren();
  check(
    roots.map((root) => tree.getTreeItem(root).label).join(" | ") === "✳️ Claude Code | 🌀 Codex | 🪐 Google Antigravity",
    "the Agents view lists the agents installed",
    roots.map((root) => tree.getTreeItem(root).label).join(" | ")
  );

  // Two agents at once: each writes a cell, both are inserted after the
  // selection. The second takes another name, so the notebook still checks.
  picks = (items) => items.filter((item) => item.agent.mode === "background");
  await registered["forgentex.agents.generate"]();
  const started = Date.now();
  while (view.runs.some((one) => !one.ended) && Date.now() - started < 60000) {
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const byAgent = Object.fromEntries(view.runs.map((one) => [one.agent.name, one.status]));
  const both = cells.slice(3, 5);
  const notebookChecks = async () => {
    const file = path.join(scratch, "whole.fgx");
    fs.writeFileSync(file, await humanSource());
    return (await runFgx(["check", file], scratch)).code === 0;
  };
  check(
    byAgent["Claude Code"] === "ready" && byAgent.Codex === "ready" && cells.length === 6 &&
      both[0].value === GOOD && both[1].value === GOOD.replace("total_sales", "total_sales_2") &&
      both.map((cell) => cell.metadata.generatedBy).sort().join(",") === "Claude Code,Codex" &&
      executed.includes("forgentex.agents.focus") && (await notebookChecks()),
    "Generate with two agents inserts both checked cells after the selection, under names that do not clash",
    `${JSON.stringify(byAgent)} ${cells.map((cell) => cell.value.split("\n")[0]).join(" | ")}`
  );
  const kept = stored["forgentex.agents.records"];
  check(
    kept.claude.first === 1 && kept.codex.asked === 1 && kept.codex.first === 0 && kept.codex.checked === 1,
    "how each agent's cells fared with the checker is remembered",
    JSON.stringify(kept)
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
    codexDetails.some((line) => /^in sales\.fgx, cell total_sales(_2)?$/.test(line)) && codexDetails.includes("asked again with the checker's diagnostics"),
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

  // 5. The team: set up, delegate, council, one agent, and a second opinion.
  const member = (mode, id, name, icon) => ({ ...fake(mode, { id, name, icon }), args: [fakeAgent, mode, "{none}", name], provider: `${name}'s maker`, models: ["fable", "opus"], signIn: ["login"] });
  installed.splice(0, 3, member("team", "claude", "Claude Code", "✳️"), member("team", "codex", "Codex", "🌀"), member("team", "antigravity", "Google Antigravity", "🪐"));
  registered["forgentex.agents.clear"]();
  const told = [];
  picks = (items) => {
    told.push(...items.map((item) => item.detail).filter(Boolean));
    return items[0].agent && items[0].picked ? items : items.find((item) => item.model === "fable") || items[0];
  };
  await registered["forgentex.agents.setUpTeam"]();
  await registered["forgentex.agents.checkAccounts"]();
  const rootItems = tree.getChildren().map((root) => tree.getTreeItem(root));
  check(
    config.master === "claude" && config.workers.join() === "codex,antigravity" && config.models.claude === "fable" && config.target === 1 &&
      told.length === 2 && told[0].includes("sent to Codex's maker") &&
      rootItems[0].label === "👑 ✳️ Claude Code" && rootItems[0].description.startsWith("master · fable · signed in, pro") &&
      rootItems[1].description.startsWith("worker · not signed in"),
    "setting up the team picks a master, its model, and the workers, and says whose servers see the notebook",
    `${JSON.stringify(config)} ${rootItems.map((item) => item.description).join(" | ")}`
  );

  resetNotebook();
  fs.writeFileSync(log, "");
  const question = addCell(3, "@team how much was sold?", 1, { name: "question" });
  await registered["forgentex.agents.sendCell"](question);
  const names = () => cells.map((cell) => cell.metadata.name || cell.value.split(/[ :]/)[1]).join(" ");
  const task = view.tasks[0];
  const taskRuns = tree.getChildren({ task }).map((child) => tree.getTreeItem(child).label);
  const lastCell = cells[cells.length - 2];
  check(
    task.status === "done" && lastCell.value.startsWith("> 👑 **Claude Code**, master · fable · ") && lastCell.value.includes("The total is **42**") &&
      cells[cells.length - 1].value.startsWith("cell last") && names().includes("claude_answer") && names().includes("antigravity_answer") && names().includes("total_sales"),
    "@team: the master plans, the workers do the parts, and the parts and the final answer become cells after the question",
    `${task.status} ${task.error} ${names()}`
  );
  check(
    taskRuns[0] === "✳️ Claude Code · Plan" && taskRuns.includes("🌀 Codex · Cell") && taskRuns.includes("🪐 Google Antigravity · Answer") &&
      taskRuns[3] === "✳️ Claude Code · Answer" && tree.getTreeItem({ task }).label === "Team: how much was sold?",
    "a task shows as a tree of who did which part",
    taskRuns.join(" | ")
  );
  const teamPrompts = fs.readFileSync(log, "utf8").split("\n=====\n").filter(Boolean);
  const final = teamPrompts.find((prompt) => prompt.includes("Write the final answer"));
  check(
    teamPrompts.length === 4 && teamPrompts[0].includes("codex: Codex by") && teamPrompts[0].includes("0 of its 1 code cells here checked at the first try") &&
      final.includes("The compiler accepts this cell") && final.includes("It holds two sales, says Google Antigravity."),
    "the master is told how each worker's code has fared, and gets the results with the compiler's verdict",
    `${teamPrompts.length}`
  );
  check(await notebookChecks(), "a notebook holding answers, whatever is in them, still checks", await humanSource());

  resetNotebook();
  fs.writeFileSync(log, "");
  await registered["forgentex.agents.sendCell"](addCell(3, "@council how much was sold?", 1, { name: "question" }));
  const judged = fs.readFileSync(log, "utf8").split("\n=====\n").find((prompt) => prompt.includes("You judge them"));
  const verdict = cells[cells.length - 2].value;
  check(
    view.tasks[0].status === "done" && judged.includes('<answer id="A">') && !/<answer id="[AB]">[^<]*\*\*(Codex|Google)/.test(judged) &&
      !judged.includes("codex") && verdict.includes("judging unnamed answers") && verdict.includes("*A was Google Antigravity · B was Codex*"),
    "@council: the workers answer alone, the master judges by letter, and the notebook then says who was who",
    verdict
  );

  // The plan does not cover the master's model: the person chooses, once.
  installed[0] = member("team", "claude", "Claude Code", "✳️");
  const refusing = path.join(scratch, "refusing.js");
  fs.writeFileSync(refusing, `const model = process.argv[process.argv.indexOf("--model") + 1];
process.stdin.resume().on("end", () => console.log(JSON.stringify(model === "fable"
  ? { type: "result", is_error: true, api_error_code: "credits_required", result: "Fable 5.2 requires usage credits." }
  : { type: "result", is_error: false, result: "Answered by " + model, usage: { input_tokens: 1200, output_tokens: 300 } })));`);
  // Run as the real program is, its arguments after a script's name.
  const spawn = cp.spawn;
  cp.spawn = (program, args, spawnOptions) => (program === refusing ? spawn(process.execPath, [refusing, ...args], spawnOptions) : spawn(program, args, spawnOptions));
  installed[0] = { ...installed[0], program: refusing, args: undefined };
  resetNotebook();
  answerWarning = () => undefined;
  await registered["forgentex.agents.sendCell"](addCell(3, "how much?", 1, { name: "question" }));
  const refused = view.tasks[0];
  const unchanged = cells.length;
  answerWarning = (buttons) => buttons[0];
  await registered["forgentex.agents.sendCell"](cells[3]);
  check(
    refused.status === "failed" && /usage credits/.test(refused.error) && unchanged === 5 &&
      view.tasks[0].status === "done" && cells[4].value.includes("Answered by opus") && cells[4].value.includes("· opus ·") && cells[4].value.includes("1.5k tokens") &&
      config.models.claude === "fable",
    "a model the plan does not cover is never swapped unasked; choosing another for this time answers with it",
    `${refused.error} / ${cells[4] && cells[4].value}`
  );
  cp.spawn = spawn;

  // Plans that cannot be used.
  installed[0] = member("badplan", "claude", "Claude Code", "✳️");
  resetNotebook();
  await registered["forgentex.agents.sendCell"](addCell(3, "@team go", 1, { name: "question" }));
  const mended = view.tasks[0].status;
  installed[0] = member("noplan", "claude", "Claude Code", "✳️");
  resetNotebook();
  await registered["forgentex.agents.sendCell"](addCell(3, "@team go", 1, { name: "question" }));
  check(
    mended === "done" && view.tasks[0].status === "failed" && /not JSON/.test(view.tasks[0].error) && cells.length === 5 && /not JSON/.test(warning),
    "a plan that cannot be used goes back to the master once, then the task fails and says why",
    `${mended} ${view.tasks[0].status} ${view.tasks[0].error}`
  );

  // A stopped task stops its workers and adds nothing more.
  installed[0] = member("team", "claude", "Claude Code", "✳️");
  installed[1] = member("slow", "codex", "Codex", "🌀");
  resetNotebook();
  const going = registered["forgentex.agents.sendCell"](addCell(3, "@codex go", 1, { name: "question" }));
  while (!view.runs[0].child) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  registered["forgentex.agents.stop"]({ task: view.tasks[0] });
  await going;
  check(view.tasks[0].status === "stopped" && view.runs[0].status === "stopped" && cells.length === 5, "stopping a task stops the agents working on it", view.tasks[0].status);

  // The board: a cell under the question that shows each agent at work.
  withBoard = true;
  installed[1] = member("team", "codex", "Codex", "🌀");
  resetNotebook();
  await registered["forgentex.agents.sendCell"](addCell(3, "@team how much was sold?", 1, { name: "question" }));
  const lastBoard = boardShown[boardShown.length - 1];
  const working = boardShown.find((board) => board.rows.length === 3 && board.rows.some((row) => row.tone === "active"));
  check(
    boardEnded === true && cells[4].metadata.forgentexBoard === true && lastBoard.rows.length === 4 && lastBoard.rows.every((row) => row.tone === "good") &&
      /^done · /.test(lastBoard.state) && working && working.steps.join() === "Plan,Parts,Answer" && working.step === 1 &&
      cells[cells.length - 1].value.startsWith("cell last"),
    "a board under the question shows each agent's part, state, and time while the team works, and how it ended",
    `${boardEnded} ${JSON.stringify(lastBoard)}`
  );

  // A picture in an answer is drawn, and kept in the file as data.
  await registered["forgentex.agents.sendCell"](addCell(3, "@codex draw it", 1, { name: "question_2" }));
  const boardsNow = cells.filter((cell) => cell.metadata.forgentexBoard).length;
  const drawing = cells.find((cell) => cell.value.startsWith("data codex_picture svg:"));
  const written = cells.find((cell) => cell.value.includes("Here it is."));
  const pixels = drawing && JSON.parse(drawing.outputs[0].items[0].data);
  check(
    boardsNow === 1 && drawing && drawing.value.includes('show_media("A \\"red\\" dot", "image/svg+xml", section_bytes("@data.codex_picture"))') &&
      pixels.mime === "image/svg+xml" && Buffer.from(pixels.base64, "base64").toString().includes('<circle r="4"/>') &&
      written.value.includes("*Drawn below: ") && written.value.includes("```svg\nsorry\n```") && drawing.index === written.index + 1 && (await notebookChecks()),
    "a picture in an answer is drawn under it and kept in the file; what is not one stays as text; an old board makes way",
    `${boardsNow} ${drawing && drawing.value} ${written && written.value}`
  );
  const drawnFile = path.join(scratch, "drawn.fgx");
  fs.writeFileSync(drawnFile, await humanSource());
  const again = JSON.parse((await runFgx(["notebook", "run", drawnFile, "--json"], scratch)).stdout);
  const same = again.cells.find((cell) => cell.name === "codex_picture").outputs[0].data;
  check(same.base64 === pixels.base64 && same.title === pixels.title, "running that cell later shows the very same picture", JSON.stringify(same).slice(0, 200));

  // An agent that needs to know something asks, on the board, and goes on.
  const parsed = team.parseQuestions('```question\n{"questions": [{"text": " A? ", "options": ["x", 3, ""]}, {"text": ""}, {"text": "B?"}]}\n```');
  check(
    JSON.stringify(parsed) === '[{"text":"A?","options":["x"]},{"text":"B?","options":[]}]' &&
      team.parseQuestions("Here:\n```question\nnot json\n```") === null && team.parseQuestions("An answer.") === null,
    "questions are read out of a reply, and an answer is not taken for one",
    JSON.stringify(parsed)
  );
  const boardQuestion = async () => {
    for (;;) {
      const board = boardShown[boardShown.length - 1];
      if (board && board.questions && board.questions.length > 0) {
        return board.questions[0];
      }
      await new Promise((resolve) => setTimeout(resolve, 30));
    }
  };
  installed[1] = member("asks", "codex", "Codex", "🌀");
  resetNotebook();
  const asking = registered["forgentex.agents.sendCell"](addCell(3, "@codex how much?", 1, { name: "question" }));
  const openQuestion = await boardQuestion();
  const drawnBefore = boardShown.length;
  view.runs[0].onProgress();
  await new Promise((resolve) => setTimeout(resolve, 400));
  const drawnAfter = boardShown.length;
  fromBoard({ message: { type: "forgentex.answer", id: "other", answers: ["no"] } });
  fromBoard({ message: { type: "forgentex.answer", id: openQuestion.id, answers: ["Oslo"] } });
  await asking;
  await new Promise((resolve) => setTimeout(resolve, 10));
  const closed = !notice.open && notice.title.includes("Codex asks: Which city?");
  const told2 = cells.find((cell) => cell.value.includes("So: Oslo."));
  check(
    closed && openQuestion.items.length === 2 && openQuestion.items[0].options.join() === "Riga,Oslo" && drawnBefore === drawnAfter &&
      view.tasks[0].status === "done" && told2 && told2.value.includes("*You were asked: Which city? You said: Oslo*") && told2.value.includes("Since when? You said: nothing"),
    "an agent's questions are shown with their options, left alone while they are answered, and the answer is kept with what it led to",
    `${drawnBefore} ${drawnAfter} ${view.tasks[0].error} ${told2 && told2.value}`
  );
  installed[1] = member("team", "codex", "Codex", "🌀");
  installed[0] = member("asks", "claude", "Claude Code", "✳️");
  resetNotebook();
  fs.writeFileSync(log, "");
  const planningAsk = registered["forgentex.agents.sendCell"](addCell(3, "@team how much?", 1, { name: "question" }));
  await boardQuestion();
  notice.cancel();
  await planningAsk;
  const decided = fs.readFileSync(log, "utf8").split("\n=====\n").find((prompt) => prompt.includes("Write the final answer"));
  check(
    view.tasks[0].status === "done" && decided.includes("The person was asked, and answered:") && decided.includes("decide, and say what you assumed"),
    "a master may ask before it plans, and is told when the person leaves it to decide",
    `${view.tasks[0].status} ${view.tasks[0].error}`
  );
  installed[0] = member("team", "claude", "Claude Code", "✳️");
  installed[1] = member("asks", "codex", "Codex", "🌀");
  resetNotebook();
  const inView = registered["forgentex.agents.sendCell"](addCell(3, "@codex how much?", 1, { name: "question" }));
  await boardQuestion();
  const itsRun = { run: view.runs[0] };
  const context = tree.getTreeItem(itsRun).contextValue;
  picks = (items) => items[0];
  request = "Monday";
  await registered["forgentex.agents.answer"](itsRun);
  await inView;
  check(
    context === "run.asking" && cells.some((cell) => cell.value.includes("You said: Riga*") && cell.value.includes("You said: Monday*")),
    "a question can be answered from the Agents view as well",
    context
  );
  installed[1] = member("team", "codex", "Codex", "🌀");

  // Stopping the board's cell stops the agents.
  installed[1] = member("slow", "codex", "Codex", "🌀");
  resetNotebook();
  const slow = registered["forgentex.agents.sendCell"](addCell(3, "@codex go", 1, { name: "question" }));
  while (!view.runs[0].child || view.runs[0].request !== "go") {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  boardStop();
  await slow;
  check(view.tasks[0].status === "stopped" && boardEnded === false, "stopping the board stops the agents on it", view.tasks[0].status);
  withBoard = false;

  // A second opinion never comes from the cell's own author.
  installed[1] = member("team", "codex", "Codex", "🌀");
  resetNotebook();
  let offered = [];
  picks = (items) => {
    offered = items.map((item) => item.agent.id);
    return items[0];
  };
  const reviewed = addCell(3, GOOD, 2, { generatedBy: "Claude Code", request: "total of all sales" });
  await registered["forgentex.agents.reviewCell"](reviewed);
  check(
    offered.join() === "codex,antigravity" && cells[4].metadata.name === "codex_answer" && view.tasks[0].request.includes("written for this request: total of all sales"),
    "a second opinion is offered from the other agents, and lands under the cell",
    `${offered} ${names()}`
  );

  await registered["forgentex.agents.setMaster"]({ agent: installed[1] });
  registered["forgentex.agents.signIn"]({ agent: installed[1] });
  check(
    config.master === "codex" && config.workers.sort().join() === "antigravity,claude" && registered.terminal.shellArgs.join() === "login",
    "another agent can be made master, the old one staying as a worker, and sign-in opens its own program",
    JSON.stringify(config)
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
