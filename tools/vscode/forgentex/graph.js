"use strict";

// The knowledge graph of a notebook: its cells, definitions, files, and
// questions, the agents that answered them, and what each one uses. It is
// read from the text by name, for a picture to find one's way by; `fgx
// graph` has the compiler's own.

const HEADER = /^(cell|fn|struct|enum|trait|impl|const|type|foreign|data|blob|extern|pipeline)\s+([^\s:(\[=]+)?/;
const ATTRIBUTE = /^(?:@\w+|#)/;
const GROUPS = {
  cell: "Cells", fn: "Functions", extern: "Functions", struct: "Types", enum: "Types", trait: "Types", impl: "Types", type: "Types",
  const: "Constants", foreign: "Other languages", data: "Files and data", blob: "Files and data", pipeline: "Functions"
};
const AGENTS = ["Claude Code", "Codex", "Google Antigravity"];

/** The top-level items in a cell's text: `{ kind, name, text }`. */
function itemsIn(text) {
  const found = [];
  let before = [];
  for (const line of text.split("\n")) {
    const header = HEADER.exec(line);
    if (header) {
      found.push({ kind: header[1], name: header[2] || header[1], lines: [...before, line] });
      before = [];
    } else if (ATTRIBUTE.test(line)) {
      before.push(line);
    } else if (found.length > 0) {
      found[found.length - 1].lines.push(line);
    }
  }
  return found.map(({ kind, name, lines }) => ({ kind, name, text: lines.join("\n") }));
}

/** Code without its comments and plain strings; a format string names things. */
function codeOnly(text) {
  return text.replace(/f"(?:\\.|[^"\\])*"|"(?:\\.|[^"\\])*"|#.*$/gm, (part) => (part.startsWith("f\"") ? part : " "));
}

/**
 * `cells` in order, each `{ prose, name, text, author }`, `author` being the
 * agent that wrote a code cell, where that is known.
 */
function notebookGraph(cells) {
  const nodes = [];
  const edges = [];
  const agents = new Set();
  const agent = (name) => {
    if (!agents.has(name)) {
      agents.add(name);
      nodes.push({ id: `agent.${name}`, label: name, group: "AI" });
    }
    return `agent.${name}`;
  };
  const code = [];
  const prose = [];
  let question = null;
  cells.forEach((cell, index) => {
    if (cell.prose) {
      const id = `prose.${cell.name || index}`;
      const wrote = AGENTS.find((name) => new RegExp(`^> .{0,12}\\*\\*${name}\\*\\*`).test(cell.text));
      const asks = /^@(?:team|council|master|claude|codex|antigravity|google|gemini)\b/i.test(cell.text);
      const words = cell.text.replace(/^>.*$/m, "").replace(/[#*`>]/g, "").trim().split("\n")[0] || cell.name || "Prose";
      nodes.push({ id, label: words.slice(0, 40), group: wrote ? "Answers" : asks ? "Questions" : "Prose", detail: `@cell.${cell.name}` });
      prose.push({ id, text: cell.text });
      if (wrote) {
        edges.push({ from: agent(wrote), to: id, label: "wrote" });
        if (question) {
          edges.push({ from: question, to: id, label: "answered by" });
        }
      } else {
        question = asks ? id : null;
      }
      return;
    }
    for (const item of itemsIn(cell.text)) {
      const id = `${item.kind}.${item.name}`;
      if (nodes.some((node) => node.id === id)) {
        continue;
      }
      nodes.push({ id, label: item.name, group: GROUPS[item.kind], detail: item.text.split("\n").find((line) => HEADER.test(line)).replace(/:$/, "").slice(0, 80) });
      code.push({ ...item, id, body: codeOnly(item.text) });
      if (cell.author && item.kind === "cell") {
        edges.push({ from: agent(cell.author), to: id, label: "wrote" });
      }
    }
  });
  const word = (name) => new RegExp(`(?<![\\w.@])${name.replace(/[^\w]/g, "\\$&")}\\b`);
  const link = (from, to, label) => {
    if (from !== to && !edges.some((edge) => edge.from === from && edge.to === to)) {
      edges.push({ from, to, label });
    }
  };
  const made = new Map();
  for (const item of code) {
    for (const other of code) {
      const carried = other.kind === "data" || other.kind === "blob";
      if (carried ? item.text.includes(`"@${other.kind}.${other.name}"`) : other.kind !== "cell" && word(other.name).test(item.body)) {
        link(item.id, other.id, "uses");
      }
    }
    if (item.kind === "cell") {
      // Cells share a session: a binding is read by the cells after it.
      const read = new Map();
      for (const [name, from] of made) {
        if (word(name).test(item.body.replace(new RegExp(`^ {4}let ${name}\\b`, "m"), ""))) {
          read.set(from, [...(read.get(from) || []), name]);
        }
      }
      read.forEach((names, from) => link(item.id, from, `reads ${names.join(", ")} from`));
      for (const match of item.body.matchAll(/^ {4}let (\w+)/gm)) {
        made.set(match[1], item.id);
      }
    }
  }
  for (const { id, text } of prose) {
    for (const match of text.matchAll(/@(cell|data|blob|function|fn)\.(\w+)/g)) {
      const kind = match[1] === "function" ? "fn" : match[1];
      const target = [`${kind}.${match[2]}`, `prose.${match[2]}`].find((one) => nodes.some((node) => node.id === one));
      if (target) {
        link(id, target, "mentions");
      }
    }
  }
  return { nodes, edges };
}

module.exports = { notebookGraph };
