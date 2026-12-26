"use strict";

// Coding agents for Forgentex notebooks: generate a cell with the agents
// installed in VS Code, ask one or a whole team of them, and watch them work
// in the Agents view.
//
// `accounts.js` knows each agent's program and `team.js` how a master and its
// workers share a question; this file runs them against a notebook. A run
// sends the notebook and the request. A cell that comes back is checked with
// `fgx check` where it will stand, goes back to the same agent once with what
// the checker said, and is inserted tagged with the agent's name. The programs
// write text, never files: only this extension changes the notebook.
//
// The functions above `registerAgents` do not touch VS Code, so the tests
// drive a whole run with a stand-in agent program.

const cp = require("child_process");
const crypto = require("crypto");
const fs = require("fs");
const os = require("os");
const path = require("path");
const { AGENT_KINDS, findAgents, agentArgs, agentInput, parseReply, parseProgress, accountStatus, listModels } = require("./accounts");
const { withoutPayloads } = require("./files");
const { parseAsk, freeName, findArtifacts, artifactCell, tokens, runTask } = require("./team");

// A run that has said nothing by then is stopped. A large model thinking over
// a long notebook can take minutes.
const AGENT_TIMEOUT_MS = 10 * 60 * 1000;

const ACTIVE = ["running", "repairing", "waiting", "asking"];

// ---------------------------------------------------------------- prompts

const RULES = [
  "You write one cell for a Forgentex notebook. Forgentex is a statically typed language with an indentation syntax, explicit types, and declared effects.",
  "- A code cell is `cell <name> effects [<effects>]:` followed by statements indented four spaces. Declare `alloc` when the cell builds lists, maps, or text; `io.write` when it prints.",
  "- `let name: Type = value` (the type is always written); `name = value` and `name += value` change a binding.",
  "- `if cond:` / `else:`, `for x in xs:`, `for i, x in xs:` (i is a usize), `for i: i64 in 0 .. n:`, `while cond:`, `match value:` with `case Some(x):` / `case None:`, `if let Some(x) = value:`.",
  "- Format strings: f\"{value}\", f\"{price:.2}\", f\"{name:<10}\". Map literals: {\"a\": 1}. Two integer types are never mixed: convert with i64(n).",
  "- Types: i64, f64, str, bool, usize, Vec[T], Map[K, V], Option[T], Result[T, E]. Closures: |x: i64| x * 2.",
  "- show(value) displays a value (a list of structs shows as a table); markdown(text) shows prose; bar_chart(title, labels, values) draws a chart.",
  "- show_media(title, mime, bytes) shows a picture, sound, 3D model, or page the cell computes: show_media(\"Star\", \"image/svg+xml\", str_bytes(svg)), or \"model/obj\" for 3D, or \"application/vnd.forgentex.graph+json\" with str_bytes(to_json(graph)) for a graph of nodes and edges; for \"audio/wav\" build the header and samples as a Vec[u8]. A text block is \"\"\"...\"\"\".",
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
  return freeName(/^[a-z]/.test(base) ? base : `cell_${base}`, notebook);
}

/**
 * `fgx check` on the notebook with `cell` added at its end, named as the
 * notebook so diagnostics read as they would in it. `runFgx(args, cwd)`
 * resolves to `{ code, stdout, stderr }`.
 */
function checkCell(runFgx, notebookSource, cell, name) {
  return checkSource(runFgx, `${notebookSource.replace(/\s+$/, "")}\n\n\n${cell}\n`, name);
}

/** `fgx check` on a notebook's whole text: `{ ok }`, or the diagnostics. */
async function checkSource(runFgx, source, name, at) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-agent-check-"));
  const file = path.join(dir, name);
  fs.writeFileSync(file, source);
  try {
    const result = await runFgx(["check", file, ...(at ? ["--at", at] : [])], dir);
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

/** Remove a run's folder; one a program still holds is left to the system. */
function removeDir(dir) {
  try {
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
  } catch (error) {
    // Only an empty folder or a last message under the temporary directory.
  }
}

/** Keep what a run's program says of its work: its last words, for the board. */
function noteProgress(run, progress) {
  if (!progress) {
    return;
  }
  if (progress.text !== undefined) {
    run.preview = `${run.preview || ""}${progress.text}`.slice(-600);
    run.doing = "writing";
  }
  if (progress.doing) {
    run.doing = progress.doing;
  }
  if (progress.limit !== undefined) {
    run.limit = progress.limit;
  }
  if (run.onProgress) {
    run.onProgress();
  }
}

/**
 * Run an agent's program once with `prompt` on standard input, in an empty
 * folder of its own, so what it knows of the project is what the prompt says.
 */
function callAgent(agent, prompt, run) {
  return new Promise((resolve) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-agent-"));
    const lastMessage = path.join(dir, `${crypto.randomBytes(6).toString("hex")}.txt`);
    let child;
    try {
      child = cp.spawn(agent.program, agentArgs(agent, lastMessage), { cwd: dir, windowsHide: true });
    } catch (error) {
      removeDir(dir);
      resolve({ ok: false, error: error.message });
      return;
    }
    run.child = child;
    run.preview = "";
    run.doing = null;
    let stdout = "";
    let stderr = "";
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, AGENT_TIMEOUT_MS);
    // Decoded as streams, so a character split between two chunks survives.
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    let line = "";
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
      const lines = (line + chunk).split("\n");
      line = lines.pop();
      for (const full of lines) {
        noteProgress(run, agent.args ? { text: `${full}\n` } : parseProgress(agent, full));
      }
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    child.on("error", (error) => {
      stderr += error.message;
    });
    child.on("close", (exit) => {
      clearTimeout(timer);
      run.child = null;
      const message = fs.existsSync(lastMessage) ? fs.readFileSync(lastMessage, "utf8") : null;
      removeDir(dir);
      if (run.status === "stopped") {
        resolve({ ok: false, error: "stopped" });
      } else if (timedOut) {
        resolve({ ok: false, error: `no answer in ${AGENT_TIMEOUT_MS / 60000} minutes` });
      } else {
        resolve(parseReply(agent, { exit, stdout, stderr, lastMessage: message }));
      }
    });
    child.stdin.on("error", () => {});
    child.stdin.end(agentInput(agent, prompt));
  });
}

/**
 * Ask a run's agent, counting what it used. If the account's plan does not
 * cover the model, `deps.chooseModel(run, error)` may name another to use;
 * a model is never swapped without that.
 */
async function askAgent(run, prompt, deps) {
  let reply = await callAgent(run.agent, prompt, run);
  if (!reply.ok && reply.code === "credits_required" && deps.chooseModel) {
    const before = run.status;
    run.status = "waiting";
    deps.changed();
    const model = await deps.chooseModel(run, reply.error);
    if (run.status === "stopped") {
      return { ok: false, error: "stopped" };
    }
    run.status = before;
    if (model) {
      run.agent = { ...run.agent, model };
      deps.changed();
      reply = await callAgent(run.agent, prompt, run);
    }
  }
  if (reply.usage) {
    const sum = run.usage || { input: 0, output: 0 };
    run.usage = { input: sum.input + reply.usage.input, output: sum.output + reply.usage.output };
  }
  run.model = reply.model || run.agent.model || null;
  return reply;
}

/** Ask for prose. The run ends `answered`, `failed`, or `stopped`. */
async function askForAnswer(run, prompt, deps) {
  if (run.status === "stopped") {
    return run;
  }
  run.status = "running";
  deps.changed();
  const reply = await askAgent(run, prompt, deps);
  if (run.status !== "stopped") {
    const empty = reply.ok && String(reply.answer).trim() === "";
    run.status = reply.ok && !empty ? "answered" : "failed";
    run.answer = reply.ok ? reply.answer : undefined;
    run.error = empty ? "the answer was empty" : reply.error;
  }
  run.ended = Date.now();
  deps.changed();
  return run;
}

/**
 * One background run: ask, check the cell with `fgx check` against the
 * notebook, and on diagnostics ask once more with them. `deps` gives the
 * notebook's source, the built-ins, how to check, and how to insert the cell.
 * The run's `status` ends `ready` (inserted, checks), `unchecked` (inserted,
 * with diagnostics to fix), `failed`, or `stopped`; `insert` may find that
 * the cell `clash`es with one added since.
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
    const reply = await askAgent(run, prompt, deps);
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
  if (run.cell) {
    if (deps.record) {
      deps.record(run);
    }
    await deps.insert(run);
  } else if (run.status !== "stopped") {
    run.status = "failed";
    run.error = run.error || "no Forgentex cell in the answers";
  }
  // Only now: a run whose cell is still going in has not ended.
  run.ended = Date.now();
  deps.changed();
  return run;
}

// ---------------------------------------------------------------- VS Code

const STATUS = {
  running: { icon: "loading~spin", text: "working" },
  repairing: { icon: "sync~spin", text: "fixing what the checker found" },
  waiting: { icon: "question", color: "problemsWarningIcon.foreground", text: "waiting for you to choose a model" },
  asking: { icon: "question", color: "problemsWarningIcon.foreground", text: "waiting for your answer" },
  ready: { icon: "pass", color: "testing.iconPassed", text: "cell inserted · checks" },
  unchecked: { icon: "warning", color: "problemsWarningIcon.foreground", text: "cell inserted · does not check yet" },
  clash: { icon: "warning", color: "problemsWarningIcon.foreground", text: "cell inserted · clashes with another cell" },
  answered: { icon: "comment", color: "testing.iconPassed", text: "answered" },
  done: { icon: "pass", color: "testing.iconPassed", text: "done" },
  failed: { icon: "error", color: "problemsErrorIcon.foreground", text: "failed" },
  stopped: { icon: "circle-slash", text: "stopped" },
  "handed off": { icon: "link-external", text: "handed to its panel" }
};

const RUN_LABELS = { plan: "Plan", judge: "Judge", cell: "Cell", answer: "Answer", final: "Answer" };
const MODE_LABELS = { direct: "Ask", delegate: "Team", council: "Council" };
const RECORDS = "forgentex.agents.records";
const MEDIA_MIME = "application/vnd.forgentex.media+json";
// An answer's picture is kept in the file and sent to the next agent asked.
const MAX_ARTIFACT_BYTES = 256 * 1024;
const RENDERER = "forgentex-renderer";
const EXPIRES_SOON_MS = 7 * 24 * 60 * 60 * 1000;

function elapsed(run) {
  const seconds = Math.round(((run.ended || Date.now()) - run.started) / 1000);
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

function shorten(text, length) {
  const line = String(text).replace(/\s+/g, " ").trim();
  return line.length > length ? `${line.slice(0, length - 1)}…` : line;
}

function shuffle(list) {
  const mixed = [...list];
  for (let i = mixed.length - 1; i > 0; i -= 1) {
    const j = crypto.randomInt(i + 1);
    [mixed[i], mixed[j]] = [mixed[j], mixed[i]];
  }
  return mixed;
}

/**
 * The Agents view, the Generate command, and the AI team. `notebooks` is what
 * `registerNotebook` returns; `options` replaces, for the tests, the lookup
 * of installed agents and the questions about their accounts.
 */
function registerAgents(context, vscode, runFgx, notebooks, options = {}) {
  const runs = [];
  const tasks = [];
  const statuses = new Map();
  const changed = new vscode.EventEmitter();
  let builtinsText = null;
  let ticker = null;
  let installed = null;
  let inserting = Promise.resolve();
  const boards = new Set();
  const limits = new Map();
  // Questions agents have open for the person, by id.
  const asked = new Map();

  const settings = () => vscode.workspace.getConfiguration("forgentex.agents");
  // The team is the person's, not the project's: a repository's own settings
  // never decide which accounts its notebooks are sent to.
  const save = (key, value) => settings().update(key, value, vscode.ConfigurationTarget.Global);

  /** The agents installed, each with the model chosen for it. */
  function agentsInstalled() {
    if (installed === null) {
      installed = (options.findAgents || findAgents)((id) => vscode.extensions.getExtension(id));
    }
    const models = settings().get("models") || {};
    return installed.map((agent) => (models[agent.id] ? { ...agent, model: models[agent.id] } : agent));
  }

  const backgroundAgents = () => agentsInstalled().filter((agent) => agent.mode === "background");

  /** The master and the workers, or `null` until a master is chosen. */
  function team() {
    const agents = backgroundAgents();
    const master = agents.find((agent) => agent.id === settings().get("master"));
    const chosen = settings().get("workers") || [];
    return master
      ? { master, workers: agents.filter((agent) => agent.id !== master.id && chosen.includes(agent.id)) }
      : null;
  }

  function refresh() {
    changed.fire();
    for (const board of boards) {
      board.update();
    }
    const active = runs.some((run) => ACTIVE.includes(run.status));
    if (active && !ticker) {
      ticker = setInterval(() => changed.fire(), 1000);
    } else if (!active && ticker) {
      clearInterval(ticker);
      ticker = null;
    }
  }

  // ---------------------------------------------------------------- accounts

  async function checkAccounts() {
    await Promise.all(
      backgroundAgents().map(async (agent) => {
        statuses.set(agent.id, null);
        statuses.set(agent.id, await (options.accountStatus || accountStatus)(agent));
        refresh();
      })
    );
  }

  function accountText(agent) {
    const status = statuses.get(agent.id);
    if (!status) {
      return "checking sign-in…";
    }
    if (!status.signedIn) {
      return "not signed in";
    }
    const left = status.expires ? Date.parse(status.expires) - Date.now() : Infinity;
    const expiry = left < EXPIRES_SOON_MS ? ` · sign-in ends ${new Date(status.expires).toLocaleDateString()}` : "";
    return `signed in${status.plan ? `, ${status.plan}` : ""}${expiry}`;
  }

  /** How each agent's cells have fared with the checker, kept between sessions. */
  function records() {
    return (context.globalState && context.globalState.get(RECORDS)) || {};
  }

  function record(run) {
    if (!context.globalState) {
      return;
    }
    const all = { ...records() };
    const mine = all[run.agent.id] || { asked: 0, first: 0, checked: 0 };
    const checks = run.status === "ready";
    all[run.agent.id] = {
      asked: mine.asked + 1,
      first: mine.first + (checks && run.attempts === 1 ? 1 : 0),
      checked: mine.checked + (checks ? 1 : 0)
    };
    context.globalState.update(RECORDS, all);
  }

  async function signIn(element) {
    const agent = element && element.agent;
    if (!agent || !agent.program) {
      return;
    }
    // In a terminal, where the program can open its sign-in page and ask.
    const terminal = vscode.window.createTerminal({
      name: `Sign in: ${agent.name}`,
      shellPath: agent.program,
      shellArgs: agent.signIn
    });
    terminal.show();
  }

  async function pickModel(agent, title) {
    const models = await (options.listModels || listModels)(agent);
    const picked = await vscode.window.showQuickPick(
      [
        { label: "Default", description: `whichever model ${agent.name} is set to use`, model: "" },
        ...models.map((model) => ({
          label: model.label,
          description: model.id === model.label ? "" : model.id,
          model: model.id
        }))
      ],
      { title, placeHolder: agent.model ? `Now: ${agent.model}` : "Now: Default" }
    );
    return picked ? picked.model : undefined;
  }

  async function saveModel(id, model) {
    const models = { ...(settings().get("models") || {}) };
    if (model) {
      models[id] = model;
    } else {
      delete models[id];
    }
    await save("models", models);
  }

  async function chooseModelFor(element) {
    const agent = element && element.agent;
    if (!agent || agent.mode !== "background") {
      return;
    }
    const model = await pickModel(agent, `Model for ${agent.name}`);
    if (model !== undefined) {
      await saveModel(agent.id, model);
      refresh();
    }
  }

  /** The plan does not cover a model: the person says which to use instead. */
  async function chooseAnother(run, error) {
    const agent = run.agent;
    const other = (agent.models || []).find((model) => model !== agent.model && model !== "fable");
    if (!other) {
      return null;
    }
    const once = `Use ${other} This Time`;
    const always = `Always Use ${other}`;
    const choice = await vscode.window.showWarningMessage(`${agent.name}: ${error}`, once, always);
    if (choice === always) {
      await saveModel(agent.id, other);
    }
    return choice === once || choice === always ? other : null;
  }

  async function setUpTeam() {
    const agents = backgroundAgents();
    if (agents.length === 0) {
      noAgents();
      return null;
    }
    const master = await vscode.window.showQuickPick(
      agents.map((agent) => ({ label: `${agent.icon} ${agent.name}`, description: accountText(agent), agent })),
      { title: "AI team 1/3: the master", placeHolder: "Plans the work, hands it out, and writes the final answer" }
    );
    if (!master) {
      return null;
    }
    const model = await pickModel(master.agent, `AI team 2/3: the model ${master.agent.name} uses`);
    if (model === undefined) {
      return null;
    }
    const others = agents.filter((agent) => agent.id !== master.agent.id);
    const workers = others.length === 0 ? [] : await vscode.window.showQuickPick(
      others.map((agent) => ({
        label: `${agent.icon} ${agent.name}`,
        description: accountText(agent),
        detail: `The notebook's text is sent to ${agent.provider} when this worker is asked`,
        picked: true,
        agent
      })),
      { canPickMany: true, title: "AI team 3/3: the workers", placeHolder: "Answer the master's questions and write cells" }
    );
    if (!workers) {
      return null;
    }
    await saveModel(master.agent.id, model);
    await save("workers", workers.map((item) => item.agent.id));
    await save("master", master.agent.id);
    refresh();
    return team();
  }

  async function setMaster(element) {
    const agent = element && element.agent;
    if (!agent || agent.mode !== "background") {
      return;
    }
    // The old master stays on the team, as a worker.
    const previous = settings().get("master");
    const workers = new Set(settings().get("workers") || []);
    if (previous) {
      workers.add(previous);
    }
    workers.delete(agent.id);
    await save("workers", [...workers]);
    await save("master", agent.id);
    refresh();
  }

  async function toggleWorker(element) {
    const agent = element && element.agent;
    if (!agent || agent.mode !== "background" || agent.id === settings().get("master")) {
      return;
    }
    const workers = new Set(settings().get("workers") || []);
    if (!workers.delete(agent.id)) {
      workers.add(agent.id);
    }
    await save("workers", [...workers]);
    refresh();
  }

  // ---------------------------------------------------------------- the view

  function runDetails(run) {
    const details = [];
    if (run.cellName) {
      details.push({ detail: `in ${run.notebookName}, cell ${run.cellName}`, icon: "notebook" });
    }
    if (run.model) {
      details.push({ detail: `model ${run.model}`, icon: "chip" });
    }
    if (run.usage) {
      details.push({ detail: `${tokens(run.usage.input)} tokens in, ${tokens(run.usage.output)} out`, icon: "graph" });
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
    return details.map((item, index) => ({ ...item, id: `${run.id}.${index}` }));
  }

  function agentItem(agent) {
    const mine = runs.filter((run) => run.agent.id === agent.id);
    const alone = mine.some((run) => !run.task);
    const busy = mine.filter((run) => ACTIVE.includes(run.status)).length;
    const isMaster = agent.id === settings().get("master");
    const isWorker = !isMaster && (settings().get("workers") || []).includes(agent.id);
    const used = mine.reduce((sum, run) => sum + (run.usage ? run.usage.input + run.usage.output : 0), 0);
    const history = records()[agent.id];
    const item = new vscode.TreeItem(
      `${isMaster ? "👑 " : ""}${agent.icon} ${agent.name}`,
      alone ? vscode.TreeItemCollapsibleState.Expanded : vscode.TreeItemCollapsibleState.None
    );
    item.id = `agent.${agent.id}`;
    if (agent.mode !== "background") {
      item.description = "opens in its own panel";
      item.tooltip = `${agent.name} has no program to run in the background here; a request opens in its chat panel.`;
      item.contextValue = "agent.handoff";
      return item;
    }
    item.description = [
      isMaster ? "master" : isWorker ? "worker" : null,
      agent.model || null,
      busy > 0 ? `${busy} working` : accountText(agent),
      used > 0 ? `${tokens(used)} tokens` : null,
      limits.has(agent.id) ? `${Math.round(limits.get(agent.id) * 100)}% of the 5-hour limit` : null
    ].filter(Boolean).join(" · ");
    item.tooltip = [
      `${agent.name}, ${accountText(agent)}`,
      `Runs ${agent.program}, with no tools and nothing written.`,
      `Asking it sends the notebook's text to ${agent.provider}, on your account.`,
      history ? `Its code: ${history.first} of ${history.asked} cells checked at the first try, ${history.checked} after a repair or before.` : null
    ].filter(Boolean).join("\n");
    item.contextValue = isMaster ? "agent.master" : isWorker ? "agent.worker" : "agent.idle";
    return item;
  }

  function statusItem(label, subject, collapsible) {
    const status = STATUS[subject.status] || STATUS.running;
    const item = new vscode.TreeItem(label, collapsible);
    item.description = `${status.text} · ${elapsed(subject)}`;
    item.iconPath = new vscode.ThemeIcon(status.icon, status.color ? new vscode.ThemeColor(status.color) : undefined);
    return item;
  }

  const tree = {
    onDidChangeTreeData: changed.event,
    getChildren(element) {
      if (!element) {
        if (statuses.size === 0) {
          checkAccounts();
        }
        return [...agentsInstalled().map((agent) => ({ agent })), ...tasks.map((task) => ({ task }))];
      }
      if (element.task) {
        const own = runs.filter((run) => run.task === element.task).reverse().map((run) => ({ run }));
        return element.task.error
          ? [...own, { detail: element.task.error.split("\n")[0], icon: "error", id: `${element.task.id}.error` }]
          : own;
      }
      if (element.agent) {
        return runs.filter((run) => run.agent.id === element.agent.id && !run.task).map((run) => ({ run }));
      }
      return element.run ? runDetails(element.run) : [];
    },
    getTreeItem(element) {
      if (element.agent) {
        return agentItem(element.agent);
      }
      if (element.task) {
        const task = element.task;
        const item = statusItem(
          `${MODE_LABELS[task.mode]}: ${shorten(task.request, 60)}`,
          task,
          vscode.TreeItemCollapsibleState.Expanded
        );
        item.id = `task.${task.id}`;
        item.tooltip = task.request;
        item.contextValue = task.status === "running" ? "task.running" : "task.done";
        return item;
      }
      if (element.run) {
        const run = element.run;
        const who = run.task ? `${run.agent.icon} ${run.agent.name} · ${RUN_LABELS[run.kind]}` : shorten(run.request, 60);
        const item = statusItem(who, run, vscode.TreeItemCollapsibleState.Collapsed);
        if (run.task && run.request !== run.task.request) {
          item.description += ` · ${shorten(run.request, 60)}`;
        }
        item.tooltip = `${run.agent.name}: ${run.request}`;
        item.id = `run.${run.id}`;
        item.contextValue = run.status === "asking" ? "run.asking" : ACTIVE.includes(run.status) ? "run.running" : "run.done";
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

  // ---------------------------------------------------------------- the notebook
  //
  // New cells go after a cell, wherever editing has moved it since, and one
  // at a time, so agents that finish together do not race for a place.

  function placeAfter(notebook, index) {
    return { notebook, after: index > 0 ? notebook.cellAt(index - 1) : null, index };
  }

  function position(place) {
    return place.after && place.after.index >= 0
      ? place.after.index + 1
      : Math.min(place.index, place.notebook.cellCount);
  }

  function serially(work) {
    const next = inserting.then(work);
    inserting = next.catch(() => {});
    return next;
  }

  async function insertAt(place, data) {
    const at = position(place);
    const edit = new vscode.WorkspaceEdit();
    edit.set(place.notebook.uri, [vscode.NotebookEdit.insertCells(at, [data])]);
    if (!(await vscode.workspace.applyEdit(edit))) {
      throw new Error("VS Code did not accept the new cell; the answer is on the run's page");
    }
    place.after = place.notebook.cellAt(at);
    place.index = at + 1;
    return place.after;
  }

  /** `cell` under a name no cell of the notebook has: its own, or a numbered one. */
  async function named(place, cell) {
    const header = /^cell\s+([^\s:]+)/m;
    const name = freeName(header.exec(cell)[1], await notebooks.humanSource(place.notebook));
    return { name, text: cell.replace(header, () => `cell ${name}`) };
  }

  /** Check the notebook as it is now, with `cell` where it will stand. */
  async function checkAt(place, cell) {
    const { text } = await named(place, cell);
    const source = await notebooks.humanSource(place.notebook, position(place), text);
    return checkSource(runFgx, source, path.basename(place.notebook.uri.fsPath), place.notebook.uri.fsPath);
  }

  /**
   * Insert a run's cell. The notebook may have changed since the cell was
   * checked, by another agent's cell or by hand: a name that is taken gets a
   * number, and the cell is checked again where it lands.
   */
  function insertCell(place, run) {
    return serially(async () => {
      const { name, text } = await named(place, run.cell);
      run.cell = text;
      run.cellName = name;
      if (run.status === "ready") {
        const again = await checkAt(place, run.cell);
        if (!again.ok) {
          run.status = "clash";
          run.diagnostics = again.diagnostics;
        }
      }
      const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Code, run.cell, "forgentex-fgx");
      data.metadata = { generatedBy: run.agent.name, request: run.request, checks: run.status === "ready" };
      await insertAt(place, data);
    });
  }

  function insertProse(place, base, prose) {
    return serially(async () => {
      const name = freeName(base, await notebooks.humanSource(place.notebook));
      const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Markup, prose, "markdown");
      data.metadata = { name, trailing: 2 };
      return insertAt(place, data);
    });
  }

  function newRun(agent, request, notebook, extra) {
    const run = {
      id: crypto.randomBytes(4).toString("hex"),
      agent,
      request,
      started: Date.now(),
      status: "running",
      notebookName: path.basename(notebook.uri.fsPath),
      onProgress: () => {
        if (run.limit !== undefined) {
          limits.set(agent.id, run.limit);
        }
        for (const board of boards) {
          board.soon();
        }
      },
      ...extra
    };
    runs.unshift(run);
    refresh();
    return run;
  }

  /** A run did not finish as it should have: say so on it, and go on. */
  function broken(run, error) {
    run.status = "failed";
    run.error = error.message;
    run.ended = Date.now();
    refresh();
  }

  // ---------------------------------------------------------------- the board
  //
  // While agents work on a question, a cell under it shows each one: its part,
  // what it is doing, its last words as they arrive, time, and tokens. The
  // cell runs while they do, and stopping it stops them. It is never written
  // to the file: what stays there is the answers.

  function rowOf(run) {
    const status = STATUS[run.status] || STATUS.running;
    const active = ACTIVE.includes(run.status);
    const used = run.usage ? run.usage.input + run.usage.output : 0;
    return {
      who: `${run.agent.icon} ${run.agent.name}`,
      kind: run.kind,
      last: run.kind === "final" || run.kind === "judge",
      part: `${RUN_LABELS[run.kind]}${run.task && run.request === run.task.request ? "" : `: ${shorten(run.request, 160)}`}`,
      state: run.status === "running" && run.doing ? run.doing : status.text,
      tone: active ? "active"
        : ["ready", "answered", "done"].includes(run.status) ? "good"
          : ["unchecked", "clash"].includes(run.status) ? "warn" : "bad",
      time: elapsed(run),
      tokens: used > 0 ? `${tokens(used)} tokens` : "",
      model: run.model || run.agent.model || "",
      // A plan and a cell are shown elsewhere once they are done.
      preview: active ? (run.status === "asking" ? "" : run.preview || "") : run.error ? run.error.split("\n")[0] : ""
    };
  }

  const STEPS = { delegate: ["Plan", "Parts", "Answer"], council: ["Answers", "Judgement"] };

  function stepOf(mode, mine) {
    if (mode === "council") {
      return mine.some((run) => run.kind === "judge") ? 1 : 0;
    }
    const parts = mine.filter((run) => run.kind !== "plan");
    return parts.length === 0 ? 0 : mine.some((run) => run.kind === "final") ? 2 : 1;
  }

  /**
   * Open a board after `place` for the runs `mine()` gives, oldest first.
   * `subject` has the question's `status`, `started`, and `ended`.
   */
  async function openBoard(place, title, mode, subject, mine, stopAll) {
    const silent = { close: () => {} };
    if (!notebooks.startBoard) {
      return silent;
    }
    const data = new vscode.NotebookCellData(
      vscode.NotebookCellKind.Code, `# ${shorten(title, 100)} (progress, not saved in the file)`, "forgentex-fgx"
    );
    data.metadata = { forgentexBoard: true };
    let work;
    try {
      const cell = await serially(async () => {
        await removeOldBoards(place);
        return insertAt(place, data);
      });
      work = await notebooks.startBoard(cell);
      if (!work) {
        await serially(() => removeOldBoards(place, true));
        return silent;
      }
    } catch (error) {
      // The view in the sidebar shows the same work.
      return silent;
    }
    let timer = null;
    let asking = "";
    const board = {
      place,
      update() {
        const questions = [...asked].filter(([, one]) => mine().includes(one.run)).map(([id, one]) => ({ id, who: `${one.run.agent.icon} ${one.run.agent.name}`, items: one.items }));
        const ids = questions.map((one) => one.id).join();
        if (ids !== "" && ids === asking) {
          // Drawn again, the board would lose what is being typed into it.
          return;
        }
        asking = ids;
        const status = STATUS[subject.status] || STATUS.running;
        work.show({
          title: shorten(title, 100),
          state: `${status.text} · ${elapsed(subject)}`,
          steps: subject.status === "running" ? STEPS[mode] || [] : [],
          step: stepOf(mode, mine()),
          rows: mine().map(rowOf),
          questions
        });
      },
      // Words arrive many times a second; the board is drawn a few.
      soon() {
        if (!timer) {
          timer = setTimeout(() => {
            timer = null;
            board.update();
          }, 250);
        }
      },
      close() {
        clearTimeout(timer);
        board.update();
        boards.delete(board);
        work.end(subject.status === "done");
      }
    };
    boards.add(board);
    work.onStop(stopAll);
    board.update();
    return board;
  }

  /** Take away boards whose work is over, so a notebook holds one at a time. */
  async function removeOldBoards(place, all = false) {
    const { notebook } = place;
    const busy = [...boards].some((board) => board.place.notebook === notebook);
    if (busy && !all) {
      return;
    }
    const old = [];
    for (let index = 0; index < notebook.cellCount; index += 1) {
      const cell = notebook.cellAt(index);
      if ((cell.metadata || {}).forgentexBoard === true) {
        old.push(cell);
      }
    }
    for (const cell of old) {
      if (place.after === cell) {
        place.after = cell.index > 0 ? notebook.cellAt(cell.index - 1) : null;
        place.index = cell.index;
      }
      const edit = new vscode.WorkspaceEdit();
      edit.set(notebook.uri, [vscode.NotebookEdit.deleteCells(new vscode.NotebookRange(cell.index, cell.index + 1))]);
      await vscode.workspace.applyEdit(edit);
    }
  }

  /**
   * Add an answer. Each picture, model, or page in it becomes a data section
   * and a cell that shows it, drawn at once: showing it runs nothing of the
   * notebook. One the checker refuses stays in the answer as it was written.
   */
  async function insertAnswer(place, run, prose) {
    const drawn = [];
    let text = prose;
    for (const artifact of findArtifacts(prose)) {
      const source = await notebooks.humanSource(place.notebook);
      const names = `${source}\n${drawn.map((one) => `data ${one.name} x:`).join("\n")}`;
      const name = freeName(`${run.agent.id}_${artifact.noun}`, names);
      const title = artifact.title || `A ${artifact.noun} by ${run.agent.name}`;
      const cell = artifactCell(name, artifact, title);
      // As the section holds it: its lines, each ended.
      const bytes = Buffer.from(`${artifact.source}\n`, "utf8");
      if (bytes.length > MAX_ARTIFACT_BYTES || !(await checkAt(place, cell)).ok) {
        continue;
      }
      text = text.replace(artifact.block, () => `*Drawn below: ${title}, in \`@data.${name}\`.*`);
      drawn.push({ name, title, cell, artifact, bytes });
    }
    await insertProse(place, `${run.agent.id}_answer`, text);
    for (const { title, cell, artifact, bytes } of drawn) {
      const data = new vscode.NotebookCellData(vscode.NotebookCellKind.Code, cell, "forgentex-fgx");
      data.metadata = { generatedBy: run.agent.name, request: run.request, checks: true };
      data.outputs = [
        new vscode.NotebookCellOutput([
          vscode.NotebookCellOutputItem.text(
            JSON.stringify({ title, mime: artifact.mime, bytes: bytes.length, base64: bytes.toString("base64") }),
            MEDIA_MIME
          )
        ])
      ];
      await serially(() => insertAt(place, data));
    }
  }

  const PLACE_MARK = "# --- the new cell goes here; bindings made below it are not in scope ---";

  async function writeCell(run, place, chooseModel) {
    try {
      const before = await notebooks.humanSource(place.notebook);
      run.cellName = cellNameFor(run.request, before);
      await runBackground(run, {
        notebook: withoutPayloads(await notebooks.humanSource(place.notebook, position(place), PLACE_MARK)),
        builtins: await builtins(),
        file: path.basename(place.notebook.uri.fsPath),
        changed: refresh,
        chooseModel,
        record,
        check: (cell) => checkAt(place, cell),
        insert: (done) => insertCell(place, done)
      });
    } catch (error) {
      broken(run, error);
    }
    return run;
  }

  function activeNotebook() {
    const editor = vscode.window.activeNotebookEditor;
    if (!editor || editor.notebook.notebookType !== "forgentex-notebook") {
      vscode.window.showInformationMessage("Open a Forgentex notebook first: a .fgx file, through Open as Notebook.");
      return null;
    }
    const selection = editor.selections && editor.selections[0];
    return { notebook: editor.notebook, index: selection ? selection.end : editor.notebook.cellCount };
  }

  function noAgents() {
    vscode.window.showInformationMessage(
      "No coding agent is installed. Forgentex works with Claude Code, Codex, and Google Antigravity."
    );
  }

  // ---------------------------------------------------------------- questions
  //
  // An agent that needs something only the person knows asks on the board,
  // with buttons. A notification says so while the question is open, for when
  // the board is out of view; cancelling it leaves the choice to the agent.

  function askPerson(run, items) {
    return new Promise((resolve) => {
      const id = crypto.randomBytes(6).toString("hex");
      const settle = (answers) => {
        const open = asked.get(id);
        if (asked.delete(id)) {
          if (open.close) {
            open.close();
          }
          run.settle = null;
          if (run.status === "asking") {
            run.status = "running";
          }
          refresh();
          resolve(answers);
        }
      };
      asked.set(id, { run, items, settle });
      run.status = "asking";
      run.settle = () => settle(null);
      refresh();
      const title = `${run.agent.name} asks: ${items[0].text} Answer under your question, or cancel to let it decide.`;
      vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title, cancellable: true }, (_, token) => {
        token.onCancellationRequested(() => settle(null));
        return new Promise((close) => {
          asked.get(id).close = close;
        });
      });
    });
  }

  /** Answer an open question in VS Code's own prompts, from the Agents view. */
  async function answerQuestion(element) {
    const run = element && element.run;
    const open = [...asked.values()].find((one) => !run || one.run === run);
    if (!open) {
      vscode.window.showInformationMessage("No agent is waiting for an answer.");
      return;
    }
    const answers = [];
    for (const item of open.items) {
      answers.push(await answerInWindow(open.run, item));
    }
    open.settle(answers);
  }

  async function answerInWindow(run, item) {
    const title = `${run.agent.name} asks`;
    const other = "Something else…";
    const picked = item.options.length > 0
      ? await vscode.window.showQuickPick([...item.options, other], { title, placeHolder: item.text })
      : other;
    return picked === other ? (await vscode.window.showInputBox({ title, prompt: item.text })) || "" : picked || "";
  }

  if (vscode.notebooks && vscode.notebooks.createRendererMessaging) {
    context.subscriptions.push(
      vscode.notebooks.createRendererMessaging(RENDERER).onDidReceiveMessage(({ message }) => {
        const open = message && message.type === "forgentex.answer" && asked.get(message.id);
        if (open && Array.isArray(message.answers)) {
          open.settle(open.items.map((_, index) => String(message.answers[index] || "").slice(0, 2000)));
        }
      })
    );
  }

  // ---------------------------------------------------------------- generate

  async function generate() {
    const open = activeNotebook();
    if (!open) {
      return;
    }
    const agents = agentsInstalled();
    if (agents.length === 0) {
      noAgents();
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
    const { notebook } = open;
    const place = placeAfter(notebook, open.index);
    const mine = [];
    const work = [];
    for (const { agent } of picked) {
      const run = newRun(agent, request, notebook, { kind: "cell" });
      if (agent.mode === "handoff") {
        await handOff(agent, run, notebook).catch((error) => broken(run, error));
      } else {
        mine.push(run);
      }
    }
    vscode.commands.executeCommand("forgentex.agents.focus");
    if (mine.length === 0) {
      return;
    }
    const subject = { status: "running", started: Date.now() };
    const board = await openBoard(place, `Generate: ${request}`, "direct", subject, () => mine, () => {
      mine.forEach(stopRun);
      refresh();
    });
    work.push(...mine.map((run) => writeCell(run, place, chooseAnother)));
    Promise.all(work).then(() => {
      subject.status = mine.every((run) => run.status === "ready") ? "done" : mine.some((run) => run.status === "stopped") ? "stopped" : "failed";
      if (subject.status === "failed" && mine.some((run) => run.cell)) {
        subject.status = "unchecked";
      }
      subject.ended = Date.now();
      board.close();
      refresh();
    });
  }

  async function handOff(agent, run, notebook) {
    const source = await notebooks.humanSource(notebook);
    const filePath = notebook.uri.fsPath;
    run.cellName = cellNameFor(run.request, source);
    const prompt = cellPrompt({
      request: run.request,
      notebook: withoutPayloads(source),
      builtins: await builtins(),
      cellName: run.cellName,
      file: path.basename(filePath)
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

  // ---------------------------------------------------------------- ask

  /** Work through a question whose answers go after `place`. */
  async function startTask(ask, place) {
    if (ask.request === "") {
      vscode.window.showInformationMessage("Write the question after the name, for example: @codex what does @cell.load do?");
      return null;
    }
    const needsTeam = ask.mode !== "direct" || ask.to.includes("master");
    const members = team() || (needsTeam ? await setUpTeam() : { master: null, workers: [] });
    if (!members) {
      return null;
    }
    const { notebook } = place;
    const task = { id: crypto.randomBytes(4).toString("hex"), ...ask, status: "running", started: Date.now() };
    tasks.unshift(task);
    refresh();
    vscode.commands.executeCommand("forgentex.agents.focus");
    const board = await openBoard(
      place,
      `${MODE_LABELS[task.mode]}: ${task.title || task.request}`,
      task.mode,
      task,
      () => runs.filter((run) => run.task === task).reverse(),
      () => stop({ task })
    );
    // A model chosen in place of one the plan does not cover holds for the
    // whole task, so the person is asked once.
    const instead = {};
    const chooseModel = async (run, error) => {
      const model = instead[run.agent.id] || (await chooseAnother(run, error));
      if (model) {
        instead[run.agent.id] = model;
      }
      return model;
    };
    try {
      await runTask(task, {
        notebook: withoutPayloads(await notebooks.humanSource(notebook)),
        file: path.basename(notebook.uri.fsPath),
        master: members.master,
        workers: members.workers,
        agent: (id) => backgroundAgents().find((agent) => agent.id === id),
        records: records(),
        shuffle: options.shuffle || shuffle,
        start: (agent, kind, request) => {
          const model = instead[agent.id];
          const run = newRun(model ? { ...agent, model } : agent, request, notebook, { kind, task });
          if (task.status === "stopped") {
            run.status = "stopped";
            run.ended = Date.now();
          }
          return run;
        },
        ask: (run, prompt) => askForAnswer(run, prompt, { changed: refresh, chooseModel }),
        askPerson,
        writeCell: (run) => writeCell(run, place, chooseModel),
        insertAnswer: (run, prose) => insertAnswer(place, run, prose)
      });
    } catch (error) {
      task.status = "failed";
      task.error = error.message;
      task.ended = Date.now();
    }
    board.close();
    if (task.status === "failed") {
      vscode.window.showWarningMessage(`Forgentex: ${task.error}`);
    }
    refresh();
    return task;
  }

  /** Ask from the toolbar: who, then what. The question becomes a cell too. */
  async function ask() {
    const open = activeNotebook();
    if (!open) {
      return;
    }
    const agents = backgroundAgents();
    if (agents.length === 0) {
      noAgents();
      return;
    }
    const members = team() || (await setUpTeam());
    if (!members) {
      return;
    }
    const names = members.workers.map((worker) => worker.name).join(", ") || "no workers yet";
    const picked = await vscode.window.showQuickPick(
      [
        { label: "👑 Team", description: `${members.master.name} plans, ${names} do the parts`, mention: "@team" },
        { label: "⚖️ Council", description: `${names} answer alone, ${members.master.name} judges without names`, mention: "@council" },
        ...agents.map((agent) => ({
          label: `${agent.icon} ${agent.name}`,
          description: agent.id === members.master.id ? "the master, by itself" : "answers by itself",
          mention: `@${agent.id}`
        }))
      ],
      { title: "Ask", placeHolder: "Who should answer?" }
    );
    if (!picked) {
      return;
    }
    const question = await vscode.window.showInputBox({
      title: `Ask ${picked.label}`,
      prompt: "The question and the answers become cells of the notebook",
      placeHolder: "e.g. what could go wrong in @cell.load, and how would you test it?"
    });
    if (!question || question.trim() === "") {
      return;
    }
    const place = placeAfter(open.notebook, open.index);
    const text = `${picked.mention} ${question.trim()}`;
    try {
      await insertProse(place, "question", text);
    } catch (error) {
      vscode.window.showWarningMessage(`Forgentex: ${error.message}`);
      return;
    }
    await startTask(parseAsk(text), place);
  }

  /** Send a prose cell as a question: `@codex …`, `@team …`, `@council …`. */
  async function sendCell(cell) {
    if (cell && cell.document && cell.notebook) {
      await startTask(parseAsk(cell.document.getText()), placeAfter(cell.notebook, cell.index + 1));
    }
  }

  /** Have an agent that did not write a cell review it. */
  async function reviewCell(cell) {
    if (!cell || !cell.document || !cell.notebook) {
      return;
    }
    const author = (cell.metadata || {}).generatedBy;
    const reviewers = backgroundAgents().filter((agent) => agent.name !== author);
    if (reviewers.length === 0) {
      vscode.window.showInformationMessage("A second opinion needs another agent installed.");
      return;
    }
    const picked = reviewers.length === 1 ? { agent: reviewers[0] } : await vscode.window.showQuickPick(
      reviewers.map((agent) => ({ label: `${agent.icon} ${agent.name}`, description: agent.model || "", agent })),
      { title: author ? `Second opinion on ${author}'s cell` : "Second opinion on this cell" }
    );
    if (!picked) {
      return;
    }
    const request = [
      "Review the cell below, which is in the notebook. Say first whether it does what it is meant to.",
      "Then list real problems only, worst first, each with the input that shows it. If there are none, say so.",
      ...(cell.metadata && cell.metadata.request ? [`It was written for this request: ${cell.metadata.request}`] : []),
      "",
      cell.document.getText()
    ].join("\n");
    await startTask({ mode: "direct", to: [picked.agent.id], request, title: `a second opinion from ${picked.agent.name}` }, placeAfter(cell.notebook, cell.index + 1));
  }

  // ---------------------------------------------------------------- runs

  async function showRun(run) {
    const parts = [
      `# ${run.agent.name}: ${shorten(run.request, 200)}`,
      "",
      `Status: ${(STATUS[run.status] || STATUS.running).text}, ${elapsed(run)}`,
      run.attempts > 1 ? "Asked twice: the first cell did not check." : "",
      run.cell ? `\n## The cell\n\n\`\`\`fgx\n${run.cell}\n\`\`\`` : "",
      run.diagnostics ? `\n## What the checker said\n\n\`\`\`\n${run.diagnostics}\n\`\`\`` : "",
      run.error ? `\n## Error\n\n\`\`\`\n${run.error}\n\`\`\`` : "",
      run.answer ? `\n## The agent's answer\n\n${["answer", "final", "judge"].includes(run.kind) ? run.answer.trim() : `\`\`\`\n${run.answer.trim()}\n\`\`\``}` : ""
    ];
    const document = await vscode.workspace.openTextDocument({
      language: "markdown",
      content: parts.filter((part) => part !== "").join("\n")
    });
    await vscode.window.showTextDocument(document, { preview: true });
  }

  function stopRun(run) {
    if (ACTIVE.includes(run.status) && !run.ended) {
      run.status = "stopped";
      run.ended = Date.now();
      if (run.settle) {
        run.settle();
      }
      if (run.child) {
        run.child.kill();
      }
    }
  }

  function stop(element) {
    if (element && element.task) {
      if (element.task.status === "running") {
        element.task.status = "stopped";
        element.task.ended = Date.now();
      }
      runs.filter((run) => run.task === element.task).forEach(stopRun);
    } else if (element) {
      stopRun(element.run || element);
    }
    refresh();
  }

  function clearFinished() {
    const open = tasks.filter((task) => task.status === "running");
    tasks.splice(0, tasks.length, ...open);
    const kept = runs.filter((run) => (run.task ? open.includes(run.task) : ACTIVE.includes(run.status)));
    runs.splice(0, runs.length, ...kept);
    refresh();
  }

  context.subscriptions.push(
    vscode.window.registerTreeDataProvider("forgentex.agents", tree),
    vscode.commands.registerCommand("forgentex.agents.generate", generate),
    vscode.commands.registerCommand("forgentex.agents.ask", ask),
    vscode.commands.registerCommand("forgentex.agents.sendCell", sendCell),
    vscode.commands.registerCommand("forgentex.agents.reviewCell", reviewCell),
    vscode.commands.registerCommand("forgentex.agents.setUpTeam", setUpTeam),
    vscode.commands.registerCommand("forgentex.agents.setMaster", setMaster),
    vscode.commands.registerCommand("forgentex.agents.toggleWorker", toggleWorker),
    vscode.commands.registerCommand("forgentex.agents.chooseModel", chooseModelFor),
    vscode.commands.registerCommand("forgentex.agents.signIn", signIn),
    vscode.commands.registerCommand("forgentex.agents.checkAccounts", checkAccounts),
    vscode.commands.registerCommand("forgentex.agents.showRun", showRun),
    vscode.commands.registerCommand("forgentex.agents.answer", answerQuestion),
    vscode.commands.registerCommand("forgentex.agents.stop", stop),
    vscode.commands.registerCommand("forgentex.agents.clear", clearFinished),
    vscode.extensions.onDidChange(() => {
      installed = null;
      statuses.clear();
      refresh();
    }),
    { dispose: () => ticker && clearInterval(ticker) }
  );
  return { runs, tasks, tree };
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
