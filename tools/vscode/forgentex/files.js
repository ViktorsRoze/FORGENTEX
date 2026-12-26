"use strict";

// Files kept in a notebook: a `blob` or `data` section as the bytes and the
// type a viewer needs, a file from disk as a section, and a notebook's text
// with its payloads left out, for an agent that reads the rest.

const crypto = require("crypto");
const fs = require("fs");
const os = require("os");
const path = require("path");

// What each shape of data section is, for the viewer.
const SHAPES = {
  csv: "text/csv",
  tsv: "text/tab-separated-values",
  json: "application/json",
  svg: "image/svg+xml",
  html: "text/html",
  obj: "model/obj",
  stl: "model/stl",
  tex: "text/x-latex",
  latex: "text/x-latex",
  md: "text/markdown",
  graph: "application/vnd.forgentex.graph+json",
  chart: "application/vnd.forgentex.chart+json"
};

/** The lines under `    key:` in a section, without their indentation. */
function under(text, key) {
  const lines = text.split("\n");
  const from = lines.indexOf(`    ${key}:`);
  if (from < 0) {
    return null;
  }
  const body = [];
  for (const line of lines.slice(from + 1)) {
    if (line.trim() !== "" && !line.startsWith("        ")) {
      break;
    }
    body.push(line.slice(8));
  }
  while (body.length > 0 && body[body.length - 1] === "") {
    body.pop();
  }
  return body;
}

/**
 * The file a cell's section holds: `{ title, mime, data }`, or `null` if the
 * cell is not a section. A large blob's bytes are in the store beside the
 * notebook, in `folder`. Bytes that are not the ones declared are refused.
 */
function sectionFile(text, folder) {
  const header = /^(data|blob)\s+(\S+)\s+([^\s:]+):/m.exec(text);
  if (!header || /^(?:cell|fn|foreign)\s/m.test(text.slice(0, header.index))) {
    return null;
  }
  const [, kind, name, type] = header;
  if (kind === "data") {
    const lines = under(text, "content") || [];
    return { title: name, mime: SHAPES[type] || "text/plain", data: Buffer.from(lines.map((line) => `${line}\n`).join(""), "utf8") };
  }
  const inline = under(text, "inline");
  const store = /^ {4}store "(\.fgstore\/[0-9a-f]{2}\/[0-9a-f]{62})"$/m.exec(text);
  let data;
  if (inline) {
    data = Buffer.from(inline.join(""), "base64");
  } else if (store) {
    const file = path.join(folder, ...store[1].split("/"));
    if (!fs.existsSync(file)) {
      throw new Error(`its bytes are not beside the notebook, in ${store[1]}`);
    }
    data = fs.readFileSync(file);
  } else {
    throw new Error("it names no bytes");
  }
  const size = /^ {4}bytes (\d+)$/m.exec(text);
  const hash = /^ {4}sha256 "([0-9a-f]{64})"$/m.exec(text);
  if ((size && Number(size[1]) !== data.length) || (hash && crypto.createHash("sha256").update(data).digest("hex") !== hash[1])) {
    throw new Error("its bytes are not the ones the section declares");
  }
  return { title: name, mime: type, data };
}

/**
 * A file from disk as a section's text, named `name`. `fgx fs add` writes it,
 * in a folder of its own: it lays out a whole file, and the notebook's own
 * layout and comments are not its to change. A large file's bytes then go
 * into the store beside the notebook.
 */
async function sectionFromFile(runFgx, file, name, folder, author) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "forgentex-file-"));
  try {
    const project = path.join(dir, "one.fgx");
    fs.writeFileSync(project, "cell x effects []:\n    show(1)\n");
    const added = await runFgx(
      ["fs", "add", project, "--from", file, "--tag", name, ...(author ? ["--by", author] : [])], dir
    );
    if (added.code !== 0) {
      throw new Error((added.stderr || added.stdout).trim().split("\n")[0]);
    }
    const whole = fs.readFileSync(project, "utf8").replace(/\r\n/g, "\n");
    const text = whole.slice(whole.search(/^(?:data|blob) /m)).replace(/\s+$/, "");
    const store = path.join(dir, ".fgstore");
    if (fs.existsSync(store)) {
      fs.cpSync(store, path.join(folder, ".fgstore"), { recursive: true });
    }
    return text;
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

const MOST_DATA = 6000;

/**
 * A notebook's text for an agent: a blob's base64 says nothing to it and
 * could be most of the prompt, so it is left out, and a long data section
 * keeps its start.
 */
function withoutPayloads(source) {
  const out = [];
  let block = null;
  const close = () => {
    if (block) {
      const text = block.lines.join("\n");
      if (block.key === "inline") {
        out.push("        (base64 left out)");
      } else if (text.length > MOST_DATA) {
        out.push(text.slice(0, MOST_DATA), `        (${text.length - MOST_DATA} more characters left out)`);
      } else {
        out.push(...block.lines);
      }
    }
    block = null;
  };
  let section = false;
  for (const line of source.split("\n")) {
    if (block && (line === "" || line.startsWith("        "))) {
      block.lines.push(line);
      continue;
    }
    close();
    if (/^\S/.test(line)) {
      section = /^(?:data|blob)\s/.test(line);
    }
    out.push(line);
    const key = section && /^ {4}(inline|content):$/.exec(line);
    if (key) {
      block = { key: key[1], lines: [] };
    }
  }
  close();
  return out.join("\n");
}

module.exports = { sectionFile, sectionFromFile, withoutPayloads };
