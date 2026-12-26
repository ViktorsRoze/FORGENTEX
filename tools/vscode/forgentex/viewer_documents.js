// Documents for the notebook viewer: tables (CSV, TSV, Excel), JSON, text,
// Word, PowerPoint, and PDF. Everything is built as nodes and text, never as
// markup from the file, so a document cannot add a script or load anything.
//
// Office files are zips of XML, read here directly: their text, structure,
// tables, and pictures, not their exact layout.

import { showLatex } from "./viewer_math.js";

const PAGE_ROWS = 200;

function make(tag, className, text) {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

// ---------------------------------------------------------------- tables

/** The rows of delimited text, quotes and line breaks inside them included. */
export function parseDelimited(text, separator) {
  const rows = [];
  let cells = [];
  let cell = "";
  let quoted = false;
  const source = text.replace(/^\ufeff/, "").replace(/\r\n?/g, "\n");
  for (let i = 0; i < source.length; i += 1) {
    const letter = source[i];
    if (quoted) {
      if (letter === '"' && source[i + 1] === '"') {
        cell += '"';
        i += 1;
      } else if (letter === '"') {
        quoted = false;
      } else {
        cell += letter;
      }
    } else if (letter === '"' && cell === "") {
      quoted = true;
    } else if (letter === separator || letter === "\n") {
      cells.push(cell);
      cell = "";
      if (letter === "\n") {
        rows.push(cells);
        cells = [];
      }
    } else {
      cell += letter;
    }
  }
  if (cell !== "" || cells.length > 0) {
    rows.push([...cells, cell]);
  }
  return rows.filter((row) => row.length > 1 || row[0] !== "");
}

const isNumber = (text) => /^\s*[-+]?(\d[\d,]*\.?\d*|\.\d+)(e[-+]?\d+)?\s*%?\s*$/i.test(text);
const numberOf = (text) => parseFloat(text.replace(/,/g, ""));

/** A table to sort by a click on a heading and to filter by typing. */
export function showTable(host, rows, note) {
  const [head = [], ...body] = rows;
  const width = rows.reduce((most, row) => Math.max(most, row.length), 0);
  const numeric = Array.from({ length: width }, (_, column) => {
    const filled = body.map((row) => row[column] || "").filter((text) => text.trim() !== "");
    return filled.length > 0 && filled.every(isNumber);
  });
  const bar = make("div", "bar");
  const search = make("input");
  search.type = "search";
  search.placeholder = "Filter rows";
  search.setAttribute("aria-label", "Filter rows");
  const count = make("span");
  bar.append(search, count);
  const box = make("div", "sheet");
  const table = make("table");
  const thead = make("thead");
  const tbody = make("tbody");
  table.append(thead, tbody);
  box.append(table);
  const more = make("button", "", "");
  let sorted = { column: -1, down: false };
  let limit = PAGE_ROWS;
  const draw = () => {
    const wanted = search.value.trim().toLowerCase();
    let shown = wanted ? body.filter((row) => row.some((text) => text.toLowerCase().includes(wanted))) : [...body];
    if (sorted.column >= 0) {
      const { column, down } = sorted;
      const key = (row) => row[column] || "";
      const order = numeric[column]
        ? (a, b) => (numberOf(key(a)) || 0) - (numberOf(key(b)) || 0)
        : (a, b) => key(a).localeCompare(key(b));
      shown.sort((a, b) => (down ? -order(a, b) : order(a, b)));
    }
    const line = make("tr");
    for (let column = 0; column < width; column += 1) {
      const cell = make("th", numeric[column] ? "num" : "");
      const button = make("button", "", `${head[column] || ""}${sorted.column === column ? (sorted.down ? " ↓" : " ↑") : ""}`);
      button.title = "Sort by this column";
      button.addEventListener("click", () => {
        sorted = { column, down: sorted.column === column && !sorted.down };
        draw();
      });
      cell.scope = "col";
      cell.setAttribute("aria-sort", sorted.column === column ? (sorted.down ? "descending" : "ascending") : "none");
      cell.append(button);
      line.append(cell);
    }
    thead.replaceChildren(line);
    tbody.replaceChildren(...shown.slice(0, limit).map((row) => {
      const item = make("tr");
      for (let column = 0; column < width; column += 1) {
        item.append(make("td", numeric[column] ? "num" : "", row[column] || ""));
      }
      return item;
    }));
    count.textContent = `${shown.length === body.length ? "" : `${shown.length} of `}${body.length} rows · ${width} columns`;
    more.hidden = shown.length <= limit;
    more.textContent = `Show ${Math.min(PAGE_ROWS * 5, shown.length - limit)} more rows`;
  };
  search.addEventListener("input", () => {
    limit = PAGE_ROWS;
    draw();
  });
  more.addEventListener("click", () => {
    limit += PAGE_ROWS * 5;
    draw();
  });
  draw();
  host.append(bar, box, more);
  if (note) {
    host.append(make("p", "", note));
  }
}

// ---------------------------------------------------------------- JSON

/** A JSON value as a tree that opens a level at a time. */
function jsonNode(name, value, depth) {
  const label = make("span", "key", name === null ? "" : `${name}: `);
  if (value === null || typeof value !== "object") {
    const line = make("div", "leaf");
    line.append(label, make("span", typeof value, JSON.stringify(value)));
    return line;
  }
  const entries = Array.isArray(value) ? value.map((item, index) => [index, item]) : Object.entries(value);
  const node = make("details");
  const summary = make("summary");
  summary.append(label, make("span", "count", Array.isArray(value) ? `[ ${entries.length} ]` : `{ ${entries.length} }`));
  node.append(summary);
  let filled = false;
  const fill = () => {
    if (!filled) {
      filled = true;
      node.append(...entries.slice(0, 500).map(([key, item]) => jsonNode(key, item, depth + 1)));
      if (entries.length > 500) {
        node.append(make("div", "leaf", `… and ${entries.length - 500} more`));
      }
    }
  };
  // A branch is built when it opens, so a large file costs what is looked at.
  node.addEventListener("toggle", fill);
  if (depth < 1) {
    fill();
    node.open = true;
  }
  return node;
}

// ---------------------------------------------------------------- zip and XML

/** The files in a zip, each read when asked: `{ names, bytes(name), text(name) }`. */
export async function openZip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let end = bytes.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) {
    end -= 1;
  }
  if (end < 0) {
    throw new Error("it is not a complete zip file");
  }
  const files = new Map();
  let at = view.getUint32(end + 16, true);
  for (let i = view.getUint16(end + 10, true); i > 0; i -= 1) {
    const nameLength = view.getUint16(at + 28, true);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + nameLength));
    files.set(name, { method: view.getUint16(at + 10, true), size: view.getUint32(at + 20, true), from: view.getUint32(at + 42, true) });
    at += 46 + nameLength + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
  }
  const read = async (name) => {
    const file = files.get(name);
    if (!file) {
      return null;
    }
    const start = file.from + 30 + view.getUint16(file.from + 26, true) + view.getUint16(file.from + 28, true);
    const packed = bytes.subarray(start, start + file.size);
    if (file.method === 0) {
      return packed;
    }
    const stream = new Blob([packed]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
    return new Uint8Array(await new Response(stream).arrayBuffer());
  };
  return {
    names: [...files.keys()],
    bytes: read,
    text: async (name) => {
      const data = await read(name);
      return data && new TextDecoder().decode(data);
    }
  };
}

const parseXml = (text) => new DOMParser().parseFromString(text || "<none/>", "application/xml");
const all = (node, name) => (node ? [...node.getElementsByTagNameNS("*", name)] : []);
const first = (node, name) => all(node, name)[0];
const child = (node, name) => (node ? [...node.children].find((one) => one.localName === name) : undefined);
const attribute = (node, name) => {
  const found = node && [...node.attributes].find((one) => one.localName === name);
  return found ? found.value : null;
};

/** The parts a part refers to, by id: `rId4` to `ppt/slides/slide1.xml`. */
async function relations(zip, part) {
  const slash = part.lastIndexOf("/");
  const folder = part.slice(0, slash);
  const listed = parseXml(await zip.text(`${folder}/_rels/${part.slice(slash + 1)}.rels`));
  return new Map(all(listed, "Relationship").map((one) => {
    const target = one.getAttribute("Target") || "";
    const path = [];
    for (const step of (target.startsWith("/") ? target.slice(1) : `${folder}/${target}`).split("/")) {
      if (step === "..") {
        path.pop();
      } else if (step !== ".") {
        path.push(step);
      }
    }
    return [one.getAttribute("Id"), path.join("/")];
  }));
}

const PICTURES = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", bmp: "image/bmp", svg: "image/svg+xml", webp: "image/webp" };

async function picture(zip, name, urls) {
  const type = PICTURES[(name || "").split(".").pop().toLowerCase()];
  const data = type && (await zip.bytes(name));
  if (!data) {
    return make("span", "missing", "[a picture this viewer does not read]");
  }
  const image = make("img");
  image.alt = "";
  image.src = URL.createObjectURL(new Blob([data], { type }));
  urls.push(image.src);
  return image;
}

// ---------------------------------------------------------------- Word

async function wordParagraph(zip, paragraph, links, urls) {
  const properties = child(paragraph, "pPr");
  const style = attribute(first(properties, "pStyle"), "val") || "";
  const heading = /^(?:heading|title)\s*(\d?)/i.exec(style);
  const node = make(heading ? `h${Math.min(6, /^title/i.test(style) ? 2 : (Number(heading[1]) || 1) + 2)}` : first(properties, "numPr") || /^List/.test(style) ? "li" : "p");
  for (const run of all(paragraph, "r")) {
    const format = child(run, "rPr");
    const on = (name) => {
      const mark = child(format, name);
      return mark && !["0", "false", "none"].includes(attribute(mark, "val"));
    };
    let host = node;
    for (const [name, tag] of [["b", "strong"], ["i", "em"], ["u", "u"], ["strike", "s"]]) {
      if (on(name)) {
        const inner = make(tag);
        host.append(inner);
        host = inner;
      }
    }
    for (const part of run.children) {
      if (part.localName === "t") {
        host.append(part.textContent);
      } else if (part.localName === "tab") {
        host.append("\u2003");
      } else if (part.localName === "br") {
        host.append(make("br"));
      } else if (part.localName === "drawing" || part.localName === "pict") {
        const id = attribute(first(part, "blip") || first(part, "imagedata"), "embed") || attribute(first(part, "imagedata"), "id");
        if (id) {
          host.append(await picture(zip, links.get(id), urls));
        }
      }
    }
  }
  return node;
}

async function showWord(host, bytes, urls) {
  const zip = await openZip(bytes);
  const body = first(parseXml(await zip.text("word/document.xml")), "body");
  if (!body) {
    throw new Error("it has no document in it");
  }
  const links = await relations(zip, "word/document.xml");
  const page = make("div", "paper");
  const walk = async (parent, target) => {
    let list = null;
    for (const node of parent.children) {
      if (node.localName === "p") {
        const line = await wordParagraph(zip, node, links, urls);
        if (line.tagName === "LI") {
          if (!list) {
            list = make("ul");
            target.append(list);
          }
          list.append(line);
        } else {
          list = null;
          target.append(line);
        }
      } else if (node.localName === "tbl") {
        list = null;
        const table = make("table");
        for (const line of [...node.children].filter((one) => one.localName === "tr")) {
          const item = make("tr");
          for (const cell of [...line.children].filter((one) => one.localName === "tc")) {
            const box = make("td");
            const span = Number(attribute(first(child(cell, "tcPr"), "gridSpan"), "val"));
            if (span > 1) {
              box.colSpan = span;
            }
            await walk(cell, box);
            item.append(box);
          }
          table.append(item);
        }
        target.append(table);
      } else if (node.localName === "sdt") {
        await walk(child(node, "sdtContent") || node, target);
      }
    }
  };
  await walk(body, page);
  host.append(page);
}

// ---------------------------------------------------------------- Excel

function columnOf(reference) {
  let column = 0;
  for (const letter of /^[A-Z]+/.exec(reference)[0]) {
    column = column * 26 + letter.charCodeAt(0) - 64;
  }
  return column - 1;
}

async function showExcel(host, bytes) {
  const zip = await openZip(bytes);
  const links = await relations(zip, "xl/workbook.xml");
  const sheets = all(parseXml(await zip.text("xl/workbook.xml")), "sheet")
    .map((sheet) => ({ name: sheet.getAttribute("name"), part: links.get(attribute(sheet, "id")) }))
    .filter((sheet) => sheet.part && sheet.part.includes("worksheets/"));
  if (sheets.length === 0) {
    throw new Error("it has no sheets in it");
  }
  const shared = all(parseXml(await zip.text("xl/sharedStrings.xml")), "si").map((item) =>
    all(item, "t").filter((text) => text.parentNode.localName !== "rPh").map((text) => text.textContent).join(""));
  // Which cell styles are dates: Excel keeps a date as a count of days.
  const styles = parseXml(await zip.text("xl/styles.xml"));
  const custom = new Map(all(styles, "numFmt").map((format) => [format.getAttribute("numFmtId"), format.getAttribute("formatCode") || ""]));
  const dates = all(first(styles, "cellXfs"), "xf").map((format) => {
    const id = format.getAttribute("numFmtId");
    return (Number(id) >= 14 && Number(id) <= 22) || /[dmy]{2,}/i.test((custom.get(id) || "").replace(/\[[^\]]*\]|"[^"]*"/g, ""));
  });
  const tabs = make("div", "bar");
  const area = make("div");
  const open = async (sheet, button) => {
    [...tabs.children].forEach((one) => one.setAttribute("aria-pressed", String(one === button)));
    const rows = [];
    for (const cell of all(parseXml(await zip.text(sheet.part)), "c")) {
      const reference = cell.getAttribute("r") || "A1";
      const line = Number(/\d+$/.exec(reference)[0]) - 1;
      const type = cell.getAttribute("t");
      const raw = type === "inlineStr" ? all(cell, "t").map((text) => text.textContent).join("") : (child(cell, "v") || {}).textContent || "";
      let value = raw;
      if (type === "s") {
        value = shared[Number(raw)] || "";
      } else if (type === "b") {
        value = raw === "1" ? "TRUE" : "FALSE";
      } else if ((!type || type === "n") && raw !== "" && dates[Number(cell.getAttribute("s"))]) {
        const day = new Date(Math.round((Number(raw) - 25569) * 86400000));
        value = Number(raw) % 1 === 0 ? day.toISOString().slice(0, 10) : day.toISOString().slice(0, 16).replace("T", " ");
      }
      while (rows.length <= line) {
        rows.push([]);
      }
      rows[line][columnOf(reference)] = value;
    }
    const filled = rows.map((row) => Array.from(row, (value) => value || ""));
    area.replaceChildren();
    showTable(area, filled.filter((row, index) => index === 0 || row.length > 0));
  };
  for (const sheet of sheets) {
    const button = make("button", "", sheet.name);
    button.addEventListener("click", () => open(sheet, button));
    tabs.append(button);
  }
  host.append(tabs, area);
  await open(sheets[0], tabs.children[0]);
}

// ---------------------------------------------------------------- PowerPoint

async function showSlides(host, bytes, urls) {
  const zip = await openZip(bytes);
  const deck = parseXml(await zip.text("ppt/presentation.xml"));
  const links = await relations(zip, "ppt/presentation.xml");
  const size = first(deck, "sldSz");
  const [width, height] = size ? [Number(size.getAttribute("cx")), Number(size.getAttribute("cy"))] : [9144000, 6858000];
  const slides = all(deck, "sldId").map((slide) => links.get(slide.getAttributeNS("http://schemas.openxmlformats.org/officeDocument/2006/relationships", "id"))).filter(Boolean);
  if (slides.length === 0) {
    throw new Error("it has no slides in it");
  }
  // Where a slide's shape gives no place, its layout does.
  // Where the layout gives none either, the master they share does.
  const places = async (part) => {
    const above = part && [...(await relations(zip, part)).values()].find((target) => target.includes("slideMasters/"));
    const found = above ? await places(above) : new Map();
    if (part) {
      for (const shape of all(parseXml(await zip.text(part)), "sp")) {
        const holder = first(shape, "ph");
        const frame = first(first(shape, "spPr"), "xfrm");
        if (holder && frame) {
          const type = holder.getAttribute("type") || "body";
          found.set(type === "ctrTitle" ? "title" : type, frame);
          if (!above || holder.getAttribute("idx")) {
            found.set(`#${holder.getAttribute("idx") || type}`, frame);
          }
        }
      }
    }
    return found;
  };
  const bar = make("div", "bar");
  const back = make("button", "", "←");
  const forward = make("button", "", "→");
  const where = make("span");
  back.setAttribute("aria-label", "Previous slide");
  forward.setAttribute("aria-label", "Next slide");
  bar.append(back, where, forward);
  const stage = make("div", "slide");
  stage.style.aspectRatio = `${width} / ${height}`;
  let current = 0;
  const show = async (index) => {
    current = Math.max(0, Math.min(slides.length - 1, index));
    where.textContent = `Slide ${current + 1} of ${slides.length}`;
    const part = slides[current];
    const own = await relations(zip, part);
    const layout = await places([...own.values()].find((target) => target.includes("slideLayouts/")));
    const boxes = [];
    const drawn = parseXml(await zip.text(part));
    for (const shape of [...all(drawn, "sp"), ...all(drawn, "pic"), ...all(drawn, "graphicFrame")]) {
      const holder = first(shape, "ph");
      const kind = holder ? holder.getAttribute("type") || "body" : "";
      const frame = first(child(shape, "spPr"), "xfrm") || child(shape, "xfrm") ||
        (holder && (layout.get(`#${holder.getAttribute("idx")}`) || layout.get(kind === "ctrTitle" ? "title" : kind)));
      const box = make("div", /title/i.test(kind) ? "box title" : "box");
      if (frame && first(frame, "off")) {
        const [off, ext] = [first(frame, "off"), first(frame, "ext")];
        const percent = (value, whole) => `${(Number(value) / whole) * 100}%`;
        Object.assign(box.style, {
          left: percent(off.getAttribute("x"), width), top: percent(off.getAttribute("y"), height),
          width: percent(ext.getAttribute("cx"), width), height: percent(ext.getAttribute("cy"), height)
        });
      } else {
        box.classList.add("loose");
      }
      if (shape.localName === "pic") {
        box.append(await picture(zip, own.get(attribute(first(shape, "blip"), "embed")), urls));
      } else if (first(shape, "tbl")) {
        const table = make("table");
        for (const line of all(shape, "tr")) {
          const item = make("tr");
          item.append(...all(line, "tc").map((cell) => make("td", "", all(cell, "t").map((text) => text.textContent).join(""))));
          table.append(item);
        }
        box.append(table);
      } else {
        for (const paragraph of all(child(shape, "txBody"), "p")) {
          const line = make("div", kind === "body" || (holder && !kind) ? "point" : "");
          for (const run of all(paragraph, "r")) {
            const text = make("span", "", (child(run, "t") || {}).textContent || "");
            const points = Number(attribute(child(run, "rPr"), "sz")) / 100;
            if (points) {
              // Sized against the slide, 12700 units to a point.
              text.style.fontSize = `${((points * 12700) / width) * 100}cqw`;
            }
            if (attribute(child(run, "rPr"), "b") === "1") {
              text.style.fontWeight = "700";
            }
            line.append(text);
          }
          box.append(line);
        }
      }
      if (box.textContent.trim() || box.querySelector("img")) {
        boxes.push(box);
      }
    }
    stage.replaceChildren(...boxes);
  };
  back.addEventListener("click", () => show(current - 1));
  forward.addEventListener("click", () => show(current + 1));
  host.append(bar, stage);
  await show(0);
}

// ---------------------------------------------------------------- PDF

/**
 * A PDF drawn page by page with pdf.js where the host has it, as VS Code's
 * windows do not show one themselves; in the browser's own viewer otherwise.
 */
async function showPdf(host, bytes, urls, pdfjs) {
  if (!pdfjs) {
    const frame = make("iframe", "tall");
    frame.title = "PDF";
    frame.src = URL.createObjectURL(new Blob([bytes], { type: "application/pdf" }));
    urls.push(frame.src);
    host.append(frame);
    return () => {};
  }
  const { getDocument } = await pdfjs();
  const loading = getDocument({ data: bytes.slice(), isEvalSupported: false, useSystemFonts: true, useWasm: false });
  const file = await loading.promise;
  const bar = make("div", "bar");
  const where = make("span", "", `${file.numPages} ${file.numPages === 1 ? "page" : "pages"}`);
  const smaller = make("button", "", "−");
  const larger = make("button", "", "+");
  smaller.setAttribute("aria-label", "Smaller");
  larger.setAttribute("aria-label", "Larger");
  bar.append(smaller, larger, where);
  const pages = make("div", "pages");
  host.append(bar, pages);
  let scale = 1;
  let watcher = null;
  const draw = async (canvas, number) => {
    const page = await file.getPage(number);
    const fit = Math.max(200, pages.clientWidth - 24) / page.getViewport({ scale: 1 }).width;
    const viewport = page.getViewport({ scale: Math.min(fit, 1.5) * scale * devicePixelRatio });
    canvas.width = viewport.width;
    canvas.height = viewport.height;
    canvas.style.width = `${viewport.width / devicePixelRatio}px`;
    canvas.style.height = "auto";
    await page.render({ canvas, canvasContext: canvas.getContext("2d"), viewport }).promise;
  };
  const lay = async () => {
    if (watcher) {
      watcher.disconnect();
    }
    const shape = (await file.getPage(1)).getViewport({ scale: 1 });
    // A page is drawn when it comes near, so a long file opens at once.
    watcher = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) {
          watcher.unobserve(entry.target);
          draw(entry.target, Number(entry.target.dataset.page)).catch((error) => {
            entry.target.replaceWith(make("div", "problem", `Page ${entry.target.dataset.page} cannot be drawn: ${error.message}`));
          });
        }
      }
    }, { root: pages, rootMargin: "400px" });
    pages.replaceChildren(...Array.from({ length: file.numPages }, (_, index) => {
      const canvas = make("canvas", "page");
      canvas.dataset.page = String(index + 1);
      canvas.setAttribute("role", "img");
      canvas.setAttribute("aria-label", `Page ${index + 1}`);
      canvas.style.aspectRatio = `${shape.width} / ${shape.height}`;
      watcher.observe(canvas);
      return canvas;
    }));
  };
  const zoom = (factor) => {
    scale = Math.max(0.4, Math.min(4, scale * factor));
    lay();
  };
  smaller.addEventListener("click", () => zoom(0.8));
  larger.addEventListener("click", () => zoom(1.25));
  await lay();
  return () => {
    watcher.disconnect();
    loading.destroy();
  };
}

// ---------------------------------------------------------------- choosing

const OFFICE = "application/vnd.openxmlformats-officedocument.";

/** Whether this file shows `mime`. */
export function isDocument(mime) {
  return /^text\/(csv|tab-separated-values|plain|x-latex)$/.test(mime) || mime === "application/json" || mime === "application/pdf" || mime.startsWith(OFFICE);
}

/** Show a document in `host`; resolves to what to call when it goes away. */
export async function showDocument(host, mime, bytes, { pdfjs } = {}) {
  const urls = [];
  let close = () => {};
  const text = () => new TextDecoder().decode(bytes);
  switch (mime) {
    case "text/csv":
      showTable(host, parseDelimited(text(), (text().split("\n", 1)[0].match(/;/g) || []).length > (text().split("\n", 1)[0].match(/,/g) || []).length ? ";" : ","));
      break;
    case "text/tab-separated-values":
      showTable(host, parseDelimited(text(), "\t"));
      break;
    case "text/plain":
      host.append(make("pre", "text", text()));
      break;
    case "text/x-latex": {
      const paper = make("div", "latex");
      showLatex(paper, text());
      host.append(paper);
      break;
    }
    case "application/json": {
      const tree = make("div", "json");
      tree.append(jsonNode(null, JSON.parse(text()), 0));
      host.append(tree);
      break;
    }
    case "application/pdf":
      close = await showPdf(host, bytes, urls, pdfjs);
      break;
    case `${OFFICE}wordprocessingml.document`:
      await showWord(host, bytes, urls);
      break;
    case `${OFFICE}spreadsheetml.sheet`:
      await showExcel(host, bytes);
      break;
    case `${OFFICE}presentationml.presentation`:
      await showSlides(host, bytes, urls);
      break;
    default:
      throw new Error(`${mime} has no viewer`);
  }
  return () => {
    close();
    urls.forEach((url) => URL.revokeObjectURL(url));
  };
}
