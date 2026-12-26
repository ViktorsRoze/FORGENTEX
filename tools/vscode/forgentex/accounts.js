"use strict";

// The AI accounts a Forgentex notebook can use: which are installed, how each
// one's program is run, what its answers look like, and whether it is signed in.
//
// Each account is a program its own VS Code extension installs, signed in with
// that program's own sign-in. Forgentex never sees a password or a key: it runs
// the program, puts a prompt on standard input, and reads the answer.
//
// Nothing here touches VS Code, so the tests drive it directly.

const cp = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const AGENT_KINDS = [
  {
    id: "claude",
    name: "Claude Code",
    provider: "Anthropic",
    extension: "anthropic.claude-code",
    mode: "background",
    icon: "✳️",
    // Aliases for the newest model of each family; the program has no command
    // that lists them.
    models: ["opus", "fable", "sonnet", "haiku"],
    signIn: ["auth", "login"]
  },
  {
    id: "codex",
    name: "Codex",
    provider: "OpenAI",
    extension: "openai.chatgpt",
    mode: "background",
    icon: "🌀",
    signIn: ["login"]
  },
  {
    id: "antigravity",
    name: "Google Antigravity",
    provider: "Google",
    extension: "google.google-antigravity",
    // In the background with its program; without it, a request is handed to
    // the extension's own panel.
    mode: "handoff",
    icon: "🪐",
    commands: ["antigravity.startNewConversation", "antigravity.panel.focus"],
    signIn: ["login"]
  }
];

// Antigravity has no switch that turns its tools off, so every action they
// could take is denied for the run. Deny rules win over any the user allowed.
const ANTIGRAVITY_SETTINGS = JSON.stringify({
  permissions: {
    deny: ["read_file(*)", "write_file(*)", "command(*)", "read_url(*)", "execute_url(*)", "mcp(*)"]
  }
});

/** The program a background agent runs, or `null` if it is not there. */
function agentProgram(id, extensionPath, platform, home) {
  const exe = platform === "win32" ? ".exe" : "";
  const present = (file) => (fs.existsSync(file) ? file : null);
  if (id === "claude") {
    return present(path.join(extensionPath, "resources", "native-binary", `claude${exe}`));
  }
  if (id === "codex") {
    const bin = path.join(extensionPath, "bin");
    const dirs = fs.existsSync(bin) ? fs.readdirSync(bin) : [];
    return dirs.map((dir) => present(path.join(bin, dir, `codex${exe}`))).find(Boolean) || null;
  }
  if (id === "antigravity") {
    // The extension downloads its program here on its first start.
    return present(path.join(home, ".gemini", "bin", `agy${exe}`));
  }
  return null;
}

/**
 * The agents installed, each with how it runs: `background` with the program
 * it runs, or `handoff` to its own panel. `getExtension` is VS Code's
 * `extensions.getExtension`.
 */
function findAgents(getExtension, platform = process.platform, home = os.homedir()) {
  const found = [];
  for (const kind of AGENT_KINDS) {
    const extension = getExtension(kind.extension);
    if (!extension) {
      continue;
    }
    const program = agentProgram(kind.id, extension.extensionPath, platform, home);
    if (program) {
      found.push({ ...kind, mode: "background", program });
    } else if (kind.mode === "handoff") {
      found.push({ ...kind });
    }
  }
  return found;
}

/** Whether `model` can be a model's name, and not an option to the program. */
function validModel(model) {
  return typeof model === "string" && /^[A-Za-z0-9][\w.:/[\]-]*$/.test(model);
}

/**
 * How a background agent is run: text out, no tools, nothing written. The
 * prompt goes in on standard input, since a notebook does not fit on a
 * command line. Codex writes its last message to a file; the others print it.
 */
function agentArgs(agent, lastMessageFile) {
  if (agent.args) {
    // A stand-in program names where its last message goes as `{out}`.
    return agent.args.map((arg) => (arg === "{out}" ? lastMessageFile : arg));
  }
  const model = validModel(agent.model) ? agent.model : null;
  if (agent.id === "claude") {
    return ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--tools", "", "--no-session-persistence", ...(model ? ["--model", model] : [])];
  }
  if (agent.id === "codex") {
    return [
      "exec", "--ephemeral", "--skip-git-repo-check", "-s", "read-only", "--json",
      ...(model ? ["-m", model] : []), "-o", lastMessageFile
    ];
  }
  if (agent.id === "antigravity") {
    return [
      "--input-format", "stream-json", "--output-format", "stream-json", "--sandbox", "--no-server",
      "--disable-slash-commands", "--settings", ANTIGRAVITY_SETTINGS, ...(model ? ["--model", model] : [])
    ];
  }
  throw new Error(`${agent.name} does not run in the background`);
}

/** What is written to the program's standard input to ask `prompt`. */
function agentInput(agent, prompt) {
  return agent.id === "antigravity" && !agent.args
    ? `${JSON.stringify({ event: "user", message: { content: prompt } })}\n`
    : prompt;
}

function jsonLines(text) {
  const values = [];
  for (const line of text.split("\n")) {
    try {
      const value = JSON.parse(line);
      if (value && typeof value === "object") {
        values.push(value);
      }
    } catch (error) {
      // Not an event: a warning the program printed among them.
    }
  }
  return values;
}

/**
 * What a line the program printed says about the work going on: `{ text }`,
 * more of the answer; `{ doing }`, what it is at; `{ limit }`, how much of
 * the account's five-hour allowance is used, 0 to 1; or `null`.
 */
function parseProgress(agent, line) {
  let event;
  try {
    event = JSON.parse(line);
  } catch (error) {
    return null;
  }
  if (!event || typeof event !== "object") {
    return null;
  }
  if (agent.id === "claude") {
    const delta = event.type === "stream_event" && event.event && event.event.delta;
    if (delta) {
      return delta.type === "text_delta" ? { text: delta.text } : delta.type === "thinking_delta" ? { doing: "thinking" } : null;
    }
    const windows = event.type === "rate_limit_event" && (event.rate_limit_info || {}).unifiedWindows;
    return windows && windows.five_hour ? { limit: windows.five_hour.utilization } : null;
  }
  if (agent.id === "codex") {
    // Codex says when a step is done, not how it goes.
    const item = event.item || {};
    if (item.type === "agent_message" && item.text) {
      return { text: item.text };
    }
    return event.type === "turn.started" || item.type === "reasoning" ? { doing: "thinking" } : null;
  }
  const step = event.step_update;
  if (!step) {
    return null;
  }
  return step.text_delta ? { text: step.text_delta } : step.step_type === "agent_response" ? { doing: "thinking" } : null;
}

function lastLines(text) {
  return text.trim().split("\n").slice(-3).join("\n");
}

/**
 * What a finished program said: `{ ok, answer, usage, model }`, or
 * `{ ok: false, error, code }`. `code` is `credits_required` when the account
 * is signed in but its plan does not cover the model asked for. `usage` is
 * tokens in, cached ones included, and out.
 */
function parseReply(agent, { exit, stdout, stderr, lastMessage }) {
  const failed = (message, code) => ({
    ok: false,
    error: message || lastLines(stderr || stdout) || `exited with ${exit}`,
    code: code || null
  });
  if (agent.args) {
    return exit === 0 ? { ok: true, answer: lastMessage === null ? stdout : lastMessage } : failed();
  }
  const events = jsonLines(stdout);
  if (agent.id === "claude") {
    const result = events.find((event) => event.type === "result");
    if (!result) {
      return failed();
    }
    if (result.is_error || exit !== 0) {
      return failed(String(result.result || ""), result.api_error_code);
    }
    const used = result.usage || {};
    // A run can use a small model on the side; the one that cost most answered.
    const [model] = Object.entries(result.modelUsage || {}).sort((a, b) => (b[1].costUSD || 0) - (a[1].costUSD || 0))[0] || [];
    return {
      ok: true,
      answer: String(result.result),
      model: model || null,
      usage: {
        input: (used.input_tokens || 0) + (used.cache_creation_input_tokens || 0) + (used.cache_read_input_tokens || 0),
        output: used.output_tokens || 0
      }
    };
  }
  if (agent.id === "codex") {
    const failure = events.filter((event) => event.type === "turn.failed" || event.type === "error").pop();
    if (exit !== 0 || lastMessage === null) {
      return failed(failure && ((failure.error && failure.error.message) || failure.message));
    }
    const used = (events.filter((event) => event.type === "turn.completed").pop() || {}).usage || {};
    return { ok: true, answer: lastMessage, model: null, usage: { input: used.input_tokens || 0, output: used.output_tokens || 0 } };
  }
  const result = (events.filter((event) => event.event === "result").pop() || {}).result;
  if (!result || result.status !== "SUCCESS" || exit !== 0) {
    return failed(result && result.error);
  }
  const used = result.usage || {};
  return { ok: true, answer: result.response, model: null, usage: { input: used.input_tokens || 0, output: used.output_tokens || 0 } };
}

/** Run an account's program for a quick question about the account itself. */
function query(agent, args) {
  return new Promise((resolve) => {
    cp.execFile(
      agent.program,
      args,
      { cwd: os.tmpdir(), windowsHide: true, timeout: 30000, maxBuffer: 32 * 1024 * 1024 },
      (error, stdout, stderr) => resolve({ ok: !error, stdout, stderr })
    );
  });
}

/**
 * Whether the account is signed in, with its plan where the program says:
 * `{ signedIn, plan, expires }`. Names and addresses are not kept.
 */
async function accountStatus(agent, ask = query) {
  if (agent.id === "claude") {
    const { stdout } = await ask(agent, ["auth", "status"]);
    try {
      const status = JSON.parse(stdout);
      return { signedIn: status.loggedIn === true, plan: status.planTier || null, expires: status.loginExpiresAt || null };
    } catch (error) {
      return { signedIn: false, plan: null, expires: null };
    }
  }
  const { ok } = await ask(agent, agent.id === "codex" ? ["login", "status"] : ["models"]);
  return { signedIn: ok, plan: null, expires: null };
}

/** The models the account offers, newest first as its program lists them. */
async function listModels(agent, ask = query) {
  if (agent.models) {
    return agent.models.map((id) => ({ id, label: id }));
  }
  if (agent.id === "codex") {
    const { ok, stdout } = await ask(agent, ["debug", "models"]);
    try {
      return ok
        ? JSON.parse(stdout).models.filter((model) => model.visibility === "list").map((model) => ({ id: model.slug, label: model.display_name || model.slug }))
        : [];
    } catch (error) {
      return [];
    }
  }
  const { stdout } = await ask(agent, ["models"]);
  return stdout
    .split(/\r?\n/)
    .map((line) => /^(\S+)\t(.+)$/.exec(line))
    .filter(Boolean)
    .map(([, id, label]) => ({ id, label: label.trim() }));
}

module.exports = {
  AGENT_KINDS,
  findAgents,
  validModel,
  agentArgs,
  agentInput,
  parseReply,
  parseProgress,
  accountStatus,
  listModels
};
