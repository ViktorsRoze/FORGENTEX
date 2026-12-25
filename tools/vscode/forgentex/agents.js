"use strict";

// Coding agents for Forgentex notebooks: generate a cell with the agents
// installed in VS Code, watch them work in the Agents view, and compare what
// they write.
//
// Claude Code and Codex ship command-line programs inside their extensions,
// which run without a window. A run sends the notebook, the language's rules,
// and the request; the answer is checked with `fgx check` and inserted as a
// new cell tagged with the agent's name, so several agents asked at once give
// cells side by side. A cell that does not check goes back to the same agent
// once, with what the checker said. The programs run with no tools and a
// read-only sandbox: they write text, never files. Google Antigravity ships no
// such program; a run hands the request to its chat panel instead.
//
// The functions above `registerAgents` do not touch VS Code, so the tests
// drive a whole run with a stand-in agent program.

const cp = require("child_process");
const crypto = require("crypto");
const fs = require("fs");
const os = require("os");
const path = require("path");

const AGENT_KINDS = [
  {
    id: "claude",
    name: "Claude Code",
    extension: "anthropic.claude-code",
    mode: "background",
    icon: "✳️"
  },
  {
    id: "codex",
    name: "Codex",
    extension: "openai.chatgpt",
    mode: "background",
    icon: "🌀"
  },
  {
    id: "antigravity",
    name: "Google Antigravity",
    extension: "google.google-antigravity",
    mode: "handoff",
    icon: "🪐",
    commands: ["antigravity.startNewConversation", "antigravity.panel.focus"]
  }
];

// A run's answer is a cell, and only a cell: it never waits longer than this.
const AGENT_TIMEOUT_MS = 5 * 60 * 1000;

// ---------------------------------------------------------------- agents

/** The program a background agent runs, inside its extension's folder. */
function agentProgram(id, extensionPath, platform) {
  const exe = platform === "win32" ? ".exe" : "";
  if (id === "claude") {
    const file = path.join(extensionPath, "resources", "native-binary", `claude${exe}`);
    return fs.existsSync(file) ? file : null;
  }
  if (id === "codex") {
    const bin = path.join(extensionPath, "bin");
    if (!fs.existsSync(bin)) {
      return null;
    }
    for (const dir of fs.readdirSync(bin)) {
      const file = path.join(bin, dir, `codex${exe}`);
      if (fs.existsSync(file)) {
        return file;
      }
    }
  }
  return null;
}

/**
 * The agents installed, each with how it runs: `background` with the program
 * it runs, or `handoff` to its own panel. `getExtension` is VS Code's
 * `extensions.getExtension`.
 */
function findAgents(getExtension, platform = process.platform) {
  const found = [];
  for (const kind of AGENT_KINDS) {
    const extension = getExtension(kind.extension);
    if (!extension) {
      continue;
    }
    if (kind.mode === "handoff") {
      found.push({ ...kind });
      continue;
    }
    const program = agentProgram(kind.id, extension.extensionPath, platform);
    if (program) {
      found.push({ ...kind, program });
    }
  }
  return found;
}

/**
 * How a background agent is run: text out, no tools, nothing written. The
 * prompt goes in on standard input. Codex writes its last message to a file;
 * Claude Code prints it.
 */
function agentArgs(agent, lastMessageFile) {
  if (agent.args) {
    // A stand-in program names where its last message goes as `{out}`.
    return agent.args.map((arg) => (arg === "{out}" ? lastMessageFile : arg));
  }
  if (agent.id === "claude") {
    return ["-p", "--output-format", "text", "--tools", "", "--no-session-persistence"];
  }
  if (agent.id === "codex") {
    return ["exec", "--ephemeral", "--skip-git-repo-check", "-s", "read-only", "-o", lastMessageFile];
  }
  throw new Error(`${agent.name} does not run in the background`);
}

// ---------------------------------------------------------------- prompts

const RULES = [
  "You write one cell for a Forgentex notebook. Forgentex is a statically typed language with an indentation syntax, explicit types, and declared effects.",
  "- A code cell is `cell <name> effects [<effects>]:` followed by statements indented four spaces. Declare `alloc` when the cell builds lists, maps, or text; `io.write` when it prints.",
  "- `let name: Type = value` (the type is always written); `name = value` and `name += value` change a binding.",
  "- `if cond:` / `else:`, `for x in xs:`, `for i, x in xs:` (i is a usize), `for i: i64 in 0 .. n:`, `while cond:`, `match value:` with `case Some(x):` / `case None:`, `if let Some(x) = value:`.",
  "- Format strings: f\"{value}\", f\"{price:.2}\", f\"{name:<10}\". Map literals: {\"a\": 1}. Two integer types are never mixed: convert with i64(n).",
  "- Types: i64, f64, str, bool, usize, Vec[T], Map[K, V], Option[T], Result[T, E]. Closures: |x: i64| x * 2.",
  "- show(value) displays a value (a list of structs shows as a table); markdown(text) shows prose; bar_chart(title, labels, values) draws a chart.",
  "- Cells share a session: a binding an earlier cell made is in scope in later cells. Functions and structs are top-level items, outside any cell."
].join("\n");

/**
 * What an agent is asked: the language's rules and built-ins, the notebook so
 * far, and the request; on a repair, also the cell it wrote and what the
 * checker said about it.
 */
function cellPrompt({ request, notebook, builtins, cellName, previous, diagnostics, file }) {
  const lines = [
    RULES,
    "",
    "The built-in functions, by their headers:",
    builtins || "(see the notebook for examples)",
    "",
    `The notebook so far${file ? `, ${file}` : ""}:`,
    "<notebook>",
    notebook,
    "</notebook>",
    "",
    `Write a cell named ${cellName} for this request: ${request}`
  ];
  if (previous) {
    lines.push(
      "",
      "The cell you wrote does not check:",
      "<cell>",
      previous,
      "</cell>",
      "The checker said:",
      diagnostics,
      "Write it again, corrected."
    );
  }
  lines.push(
    "",
    "Reply with Forgentex source only: the cell, and before it any `fn` or `struct` items it needs. No explanation, no code fences."
  );
  return lines.join("\n");
}

const ITEM_START = /^(?:cell|fn|struct|enum|const|data|foreign|@copy|@exact)\b/;

/**
 * The Forgentex source in an agent's answer: code fences removed, and any
 * prose before the first item. `null` if it holds none.
 */
function extractCell(answer) {
  let text = String(answer || "").replace(/\r\n/g, "\n");
  const fenced = /```[A-Za-z0-9_-]*\n([\s\S]*?)```/.exec(text);
  if (fenced) {
    text = fenced[1];
  }
  const lines = text.split("\n");
  const start = lines.findIndex((line) => ITEM_START.test(line));
  if (start < 0) {
    return null;
  }
  const source = lines.slice(start).join("\n").replace(/\s+$/, "");
  return /^cell\s+\S+/m.test(source) ? source : null;
}

/** A cell name from a request, `warmest_cities`, unused in `notebook`. */
function cellNameFor(request, notebook) {
  const words = String(request)
    .toLowerCase()
    .replace(/[^a-z0-9\s]/g, " ")
    .split(/\s+/)
    .filter((word) => word.length > 2 && !["the", "and", "all", "with", "for", "that", "show", "make", "cell"].includes(word))
    .slice(0, 3);
  const base = words.length > 0 ? words.join("_") : "generated";
  const taken = (name) => new RegExp(`^cell ${name}\\b`, "m").test(notebook);
  let name = /^[a-z]/.test(base) ? base : `cell_${base}`;
  for (let n = 2; taken(name); n += 1) {
    name = `${base}_${n}`;
  }
  return name;
}

/**
 * `fgx check` on the notebook with `cell` added at its end, named as the
 * notebook so diagnostics read as they would in it. `runFgx(args, cwd)`
 * resolves to `{ code, stdout, stderr }`.
 */
async function checkCell(runFgx, notebookSource, cell, name) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-agent-check-"));
  const file = path.join(dir, name);
  fs.writeFileSync(file, `${notebookSource.replace(/\s+$/, "")}\n\n\n${cell}\n`);
  try {
    const result = await runFgx(["check", file], dir);
    if (result.code === 0) {
      return { ok: true };
    }
    const lines = `${result.stdout}\n${result.stderr}`
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line && !/^check: ok$|^check found \d+ diagnostic/.test(line))
      .map((line) => line.split(file).join(name));
    return { ok: false, diagnostics: lines.join("\n") || `fgx check exited with ${result.code}` };
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------- a run

/** Run an agent's program once with `prompt` on standard input. */
function callAgent(agent, prompt, run) {
  return new Promise((resolve) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-agent-"));
    const lastMessage = path.join(dir, `${crypto.randomBytes(6).toString("hex")}.txt`);
    let child;
    try {
      child = cp.spawn(agent.program, agentArgs(agent, lastMessage), {
        cwd: run.cwd || os.tmpdir(),
        windowsHide: true
      });
    } catch (error) {
      fs.rmSync(dir, { recursive: true, force: true });
      resolve({ ok: false, error: error.message });
      return;
    }
    run.child = child;
    let stdout = "";
    let stderr = "";
    const timer = setTimeout(() => child.kill(), AGENT_TIMEOUT_MS);
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
      run.received = stdout.length;
      if (run.onProgress) {
        run.onProgress();
      }
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    child.on("error", (error) => {
      stderr += error.message;
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      run.child = null;
      let answer = stdout;
      if (fs.existsSync(lastMessage)) {
        answer = fs.readFileSync(lastMessage, "utf8");
      }
      fs.rmSync(dir, { recursive: true, force: true });
      if (run.status === "stopped") {
        resolve({ ok: false, error: "stopped" });
      } else if (code !== 0) {
        resolve({ ok: false, error: (stderr || stdout).trim().split("\n").slice(-3).join("\n") || `exited with ${code}` });
      } else {
        resolve({ ok: true, answer });
      }
    });
    child.stdin.on("error", () => {});
    child.stdin.end(prompt);
  });
}

/**
 * One background run: ask, check the cell with `fgx check` against the
 * notebook, and on diagnostics ask once more with them. `deps` gives the
 * notebook's source, the built-ins, how to check, and how to insert the cell.
 * The run's `status` ends `ready` (inserted, checks), `unchecked` (inserted,
 * with diagnostics to fix), `failed`, or `stopped`.
 */
async function runBackground(run, deps) {
  let previous = null;
  let diagnostics = null;
  for (let attempt = 1; attempt <= 2; attempt += 1) {
    if (run.status === "stopped") {
      return run;
    }
    run.status = attempt === 1 ? "running" : "repairing";
    run.attempts = attempt;
    deps.changed();
    const prompt = cellPrompt({
      request: run.request,
      notebook: deps.notebook,
      builtins: deps.builtins,
      cellName: run.cellName,
      previous,
      diagnostics,
      file: deps.file
    });
    const reply = await callAgent(run.agent, prompt, run);
    if (!reply.ok) {
      if (run.status !== "stopped") {
        run.status = "failed";
        run.error = reply.error;
      }
      run.ended = Date.now();
      deps.changed();
      return run;
    }
    run.answer = reply.answer;
    const cell = extractCell(reply.answer);
    if (!cell) {
      previous = reply.answer.trim() || "(empty)";
      diagnostics = "The answer held no Forgentex cell starting with `cell <name>`.";
      continue;
    }
    const check = await deps.check(cell);
    run.cell = cell;
    // The agent may name the cell otherwise than asked; the view shows its name.
    run.cellName = (/^cell\s+(\S+)/m.exec(cell) || [])[1] || run.cellName;
    if (check.ok) {
      run.diagnostics = null;
      run.status = "ready";
      break;
    }
    previous = cell;
    diagnostics = check.diagnostics;
    run.diagnostics = check.diagnostics;
    run.status = "unchecked";
  }
  run.ended = Date.now();
  if (run.cell) {
    await deps.insert(run);
  } else if (run.status !== "stopped") {
    run.status = "failed";
    run.error = run.error || "no Forgentex cell in the answers";
  }
  deps.changed();
  return run;
}

// ---------------------------------------------------------------- VS Code

const STATUS = {
  running: { icon: "loading~spin", text: "writing" },
  repairing: { icon: "sync~spin", text: "fixing what the checker found" },
  ready: { icon: "pass", color: "testing.iconPassed", text: "cell inserted · checks" },
  unchecked: { icon: "warning", color: "problemsWarningIcon.foreground", text: "cell inserted · does not check yet" },
  failed: { icon: "error", color: "problemsErrorIcon.foreground", text: "failed" },
  stopped: { icon: "circle-slash", text: "stopped" },
  "handed off": { icon: "link-external", text: "handed to its panel" }
};

function elapsed(run) {
  const seconds = Math.round(((run.ended || Date.now()) - run.started) / 1000);
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/**
 * The Agents view and the Generate command. `notebooks` is what
 * `registerNotebook` returns; `options.findAgents` replaces the lookup of
 * installed agents, for the tests.
 */
function registerAgents(context, vscode, runFgx, notebooks, options = {}) {
  const runs = [];
  let builtinsText = null;
  const changed = new vscode.EventEmitter();
  let ticker = null;
  let installed = null;

  /** The agents installed; looked for again when extensions change. */
  function agentsInstalled() {
    if (installed === null) {
      installed = (options.findAgents || findAgents)((id) => vscode.extensions.getExtension(id));
    }
    return installed;
  }

  function refresh() {
    changed.fire();
    const active = runs.some((run) => ["running", "repairing"].includes(run.status));
    if (active && !ticker) {
      ticker = setInterval(() => changed.fire(), 1000);
    } else if (!active && ticker) {
      clearInterval(ticker);
      ticker = null;
    }
  }

  const tree = {
    onDidChangeTreeData: changed.event,
    getChildren(element) {
      if (!element) {
        return agentsInstalled().map((agent) => ({ agent }));
      }
      if (element.agent && !element.run) {
        return runs.filter((run) => run.agent.id === element.agent.id).map((run) => ({ run }));
      }
      if (element.run) {
        const run = element.run;
        const details = [];
        if (run.notebookName) {
          details.push({ detail: `in ${run.notebookName}, cell ${run.cellName}`, icon: "notebook" });
        }
        if (run.attempts > 1) {
          details.push({ detail: "asked again with the checker's diagnostics", icon: "sync" });
        }
        if (run.diagnostics) {
          details.push({ detail: run.diagnostics.split("\n")[0], icon: "warning" });
        }
        if (run.error) {
          details.push({ detail: run.error.split("\n")[0], icon: "error" });
        }
        return details.map((item, index) => ({ ...item, parent: run, id: `${run.id}.${index}` }));
      }
      return [];
    },
    getTreeItem(element) {
      if (element.agent && !element.run) {
        const agent = element.agent;
        const mine = runs.filter((run) => run.agent.id === agent.id);
        const busy = mine.filter((run) => ["running", "repairing"].includes(run.status)).length;
        const item = new vscode.TreeItem(
          `${agent.icon} ${agent.name}`,
          mine.length > 0 ? vscode.TreeItemCollapsibleState.Expanded : vscode.TreeItemCollapsibleState.None
        );
        item.description = busy > 0
          ? `${busy} working`
          : agent.mode === "background" ? "ready · writes cells in the background" : "ready · opens in its own panel";
        item.tooltip = agent.mode === "background"
          ? `${agent.name} runs as ${agent.program}, with no tools and nothing written; its cells are checked with fgx.`
          : `${agent.name} has no program to run in the background; a request opens in its chat panel.`;
        item.id = `agent.${agent.id}`;
        item.contextValue = "agent";
        return item;
      }
      if (element.run) {
        const run = element.run;
        const status = STATUS[run.status] || STATUS.running;
        const item = new vscode.TreeItem(
          run.request.length > 60 ? `${run.request.slice(0, 57)}…` : run.request,
          vscode.TreeItemCollapsibleState.Collapsed
        );
        item.description = `${status.text} · ${elapsed(run)}`;
        item.iconPath = new vscode.ThemeIcon(status.icon, status.color ? new vscode.ThemeColor(status.color) : undefined);
        item.tooltip = `${run.agent.name}: ${run.request}\n${status.text}, ${elapsed(run)}`;
        item.id = `run.${run.id}`;
        item.contextValue = ["running", "repairing"].includes(run.status) ? "run.running" : "run.done";
        item.command = { command: "forgentex.agents.showRun", title: "Show the run", arguments: [run] };
        return item;
      }
      const item = new vscode.TreeItem(element.detail, vscode.TreeItemCollapsibleState.None);
      item.id = `detail.${element.id}`;
      item.iconPath = new vscode.ThemeIcon(element.icon);
      return item;
    }
  };

  async function builtins() {
    if (builtinsText === null) {
      try {
        const listed = await runFgx(["builtins"], os.tmpdir());
        builtinsText = listed.code === 0 ? listed.stdout.trim() : "";
      } catch (error) {
        builtinsText = "";
      }
    }
    return builtinsText;
  }

  async function generate() {
    const editor = vscode.window.activeNotebookEditor;
    if (!editor || editor.notebook.notebookType !== "forgentex-notebook") {
      vscode.window.showInformationMessage("Open a Forgentex notebook first: a .fgx file, through Open as Notebook.");
      return;
    }
    const agents = agentsInstalled();
    if (agents.length === 0) {
      vscode.window.showInformationMessage(
        "No coding agent is installed. Forgentex works with Claude Code, Codex, and Google Antigravity."
      );
      return;
    }
    const picked = await vscode.window.showQuickPick(
      agents.map((agent, index) => ({
        label: `${agent.icon} ${agent.name}`,
        description: agent.mode === "background" ? "writes a cell in the background" : "opens in its own panel",
        picked: index === 0,
        agent
      })),
      { canPickMany: true, title: "Generate a cell with", placeHolder: "Pick one agent, or several to compare their cells" }
    );
    if (!picked || picked.length === 0) {
      return;
    }
    const request = await vscode.window.showInputBox({
      title: "Generate a cell",
      prompt: "What should the new cell do?",
      placeHolder: "e.g. a table of the cities warmer than 10 °C, warmest first"
    });
    if (!request) {
      return;
    }
    const notebook = editor.notebook;
    const selection = editor.selections && editor.selections[0];
    const anchor = selection ? selection.end : notebook.cellCount;
    const source = await notebooks.humanSource(notebook);
    const file = path.basename(notebook.uri.fsPath);
    for (const { agent } of picked) {
      const run = {
        id: crypto.randomBytes(4).toString("hex"),
        agent,
        request,
        cellName: cellNameFor(request, source),
        started: Date.now(),
        status: "running",
        notebookName: file,
        cwd: path.dirname(notebook.uri.fsPath),
        onProgress: () => {}
      };
      runs.unshift(run);
      if (agent.mode === "handoff") {
        await handOff(agent, run, source, file, notebook.uri.fsPath);
        continue;
      }
      runBackground(run, {
        notebook: source,
        builtins: await builtins(),
        file,
        changed: refresh,
        check: (cell) => checkCell(runFgx, source, cell, file),
        insert: async (done) => {
          const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Code, done.cell, "forgentex-fgx");
          data.metadata = { generatedBy: done.agent.name, request: done.request, checks: done.status === "ready" };
          const edit = new vscode.WorkspaceEdit();
          edit.set(notebook.uri, [vscode.NotebookEdit.insertCells(Math.min(anchor, notebook.cellCount), [data])]);
          await vscode.workspace.applyEdit(edit);
        }
      }).catch((error) => {
        run.status = "failed";
        run.error = error.message;
        run.ended = Date.now();
        refresh();
      });
    }
    refresh();
    vscode.commands.executeCommand("forgentex.agents.focus");
  }

  async function handOff(agent, run, source, file, filePath) {
    const prompt = cellPrompt({
      request: run.request,
      notebook: source,
      builtins: await builtins(),
      cellName: run.cellName,
      file
    }) + `\n\nAdd the cell to ${filePath}, after the cell you were asked about, and check it with \`fgx check ${filePath}\`.`;
    await vscode.env.clipboard.writeText(prompt);
    for (const command of agent.commands || []) {
      try {
        await vscode.commands.executeCommand(command);
      } catch (error) {
        // A command the installed version lacks is skipped; the request is
        // on the clipboard either way.
      }
    }
    run.status = "handed off";
    run.ended = Date.now();
    refresh();
    vscode.window.showInformationMessage(
      `${agent.name} is open with a new conversation. The request, with the notebook and Forgentex's rules, is on your clipboard: paste it there.`
    );
  }

  async function showRun(run) {
    const parts = [
      `# ${run.agent.name}: ${run.request}`,
      "",
      `Status: ${(STATUS[run.status] || STATUS.running).text}, ${elapsed(run)}`,
      run.attempts > 1 ? "Asked twice: the first cell did not check." : "",
      run.cell ? `\n## The cell\n\n\`\`\`fgx\n${run.cell}\n\`\`\`` : "",
      run.diagnostics ? `\n## What the checker said\n\n\`\`\`\n${run.diagnostics}\n\`\`\`` : "",
      run.error ? `\n## Error\n\n\`\`\`\n${run.error}\n\`\`\`` : "",
      run.answer ? `\n## The agent's answer\n\n\`\`\`\n${run.answer.trim()}\n\`\`\`` : ""
    ];
    const document = await vscode.workspace.openTextDocument({
      language: "markdown",
      content: parts.filter((part) => part !== "").join("\n")
    });
    await vscode.window.showTextDocument(document, { preview: true });
  }

  function stop(element) {
    const run = element && (element.run || element);
    if (run && run.child) {
      run.status = "stopped";
      run.ended = Date.now();
      run.child.kill();
      refresh();
    }
  }

  function clearFinished() {
    for (let index = runs.length - 1; index >= 0; index -= 1) {
      if (!["running", "repairing"].includes(runs[index].status)) {
        runs.splice(index, 1);
      }
    }
    refresh();
  }

  context.subscriptions.push(
    vscode.window.registerTreeDataProvider("forgentex.agents", tree),
    vscode.commands.registerCommand("forgentex.agents.generate", generate),
    vscode.commands.registerCommand("forgentex.agents.showRun", showRun),
    vscode.commands.registerCommand("forgentex.agents.stop", stop),
    vscode.commands.registerCommand("forgentex.agents.clear", clearFinished),
    vscode.extensions.onDidChange(() => {
      installed = null;
      refresh();
    }),
    { dispose: () => ticker && clearInterval(ticker) }
  );
  return { runs, tree };
}

module.exports = {
  AGENT_KINDS,
  findAgents,
  agentArgs,
  cellPrompt,
  extractCell,
  cellNameFor,
  checkCell,
  runBackground,
  registerAgents
};
