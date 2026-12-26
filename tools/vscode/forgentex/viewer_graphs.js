// Charts to explore, graphs of what is connected to what, and the picture of
// a team at work, for the notebook viewer.
//
// The hues and their order are chart.rs's, chosen so neighbours stay apart
// under colour-vision deficiency; every colour also has a name beside it.

const SVG = "http://www.w3.org/2000/svg";
const LIGHT_HUES = ["#2a78d6", "#eb6834", "#1baf7a", "#eda100", "#e87ba4", "#008300", "#6250d6", "#e34948"];
const DARK_HUES = ["#3987e5", "#d95926", "#199e70", "#c98500", "#d55181", "#008300", "#9085e9", "#e66767"];
const REST_HUE = "#8a8a86";

export const GRAPH_STYLE = `
.fgx-chart2, .fgx-graph { position: relative; max-width: 760px; font-size: 12px; }
.fgx-chart2 svg, .fgx-graph svg, .fgx-flow svg { display: block; width: 100%; overflow: visible; }
.fgx-chart2 svg:focus-visible, .fgx-graph svg:focus-visible { outline: 2px solid #2a78d6; outline-offset: 2px; }
.fgx-chart2 text, .fgx-graph text, .fgx-flow text { fill: currentColor; font: 11px system-ui, "Segoe UI", sans-serif; }
.fgx-chart2 .title { font-weight: 600; font-size: 13px; margin-bottom: 4px; }
.fgx-chart2 .tools, .fgx-graph .tools { display: flex; flex-wrap: wrap; gap: 4px 8px; align-items: center; margin-bottom: 6px; }
.fgx-chart2 button, .fgx-graph button, .fgx-ask button { font: inherit; color: inherit; background: transparent; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; padding: 1px 8px; cursor: pointer; }
.fgx-chart2 button[aria-pressed="false"], .fgx-graph button[aria-pressed="false"] { opacity: .45; text-decoration: line-through; }
.fgx-chart2 button:focus-visible, .fgx-graph button:focus-visible, .fgx-ask button:focus-visible { outline: 2px solid #2a78d6; outline-offset: 1px; }
.fgx-chart2 .swatch, .fgx-graph .swatch { display: inline-block; width: 10px; height: 10px; border-radius: 3px; margin-right: 6px; vertical-align: -1px; }
.fgx-tip { position: absolute; pointer-events: none; z-index: 2; padding: 6px 9px; border-radius: 4px; border: 1px solid rgba(128,128,128,.45); background: var(--vscode-editorHoverWidget-background, var(--surface, Canvas)); color: inherit; font-size: 12px; box-shadow: 0 2px 8px rgba(0,0,0,.25); max-width: 260px; }
.fgx-tip b { display: block; }
.fgx-tip .value { font-variant-numeric: tabular-nums; font-weight: 600; margin-left: 8px; }
.fgx-chart2 table { border-collapse: collapse; }
.fgx-chart2 td, .fgx-chart2 th { padding: 2px 10px; border-bottom: 1px solid rgba(128,128,128,.25); text-align: right; font-variant-numeric: tabular-nums; }
.fgx-chart2 td:first-child, .fgx-chart2 th:first-child { text-align: left; }
.fgx-chart2 .data, .fgx-graph .links { max-height: 320px; overflow: auto; }
.fgx-graph svg { height: 420px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; cursor: grab; touch-action: none; }
.fgx-graph input { font: inherit; color: inherit; background: transparent; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; padding: 2px 8px; }
.fgx-graph .node { cursor: pointer; }
.fgx-graph .faded { opacity: .14; }
.fgx-graph .about { min-height: 1.5em; margin-top: 4px; }
.fgx-flow { max-width: 760px; margin: 2px 0 8px; }
.fgx-flow .active-line { stroke-dasharray: 5 5; }
@media (prefers-reduced-motion: no-preference) {
  .fgx-flow .active-line { animation: fgx-run .7s linear infinite; }
  @keyframes fgx-run { to { stroke-dashoffset: -10; } }
}
.fgx-ask { border: 1px solid #2a78d6; border-radius: 6px; padding: 10px 12px; margin: 8px 0; max-width: 760px; }
.fgx-ask fieldset { border: 0; margin: 0 0 8px; padding: 0; }
.fgx-ask legend { font-weight: 600; padding: 0; margin-bottom: 4px; }
.fgx-ask .options { display: flex; flex-wrap: wrap; gap: 6px; }
.fgx-ask .options button[aria-pressed="true"] { background: rgba(42,120,214,.3); border-color: #2a78d6; }
.fgx-ask input { font: inherit; color: inherit; background: transparent; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; padding: 3px 8px; margin-top: 6px; width: min(100%, 420px); box-sizing: border-box; }
.fgx-ask .send { background: #2a78d6; border-color: #2a78d6; color: #fff; padding: 3px 14px; }
`;

function svg(tag, attributes = {}, text) {
  const node = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) {
    node.setAttribute(name, value);
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function html(tag, className, text) {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function isDark(host) {
  // By the text's own colour: light ink means a dark surface, in any theme.
  const [r, g, b] = (getComputedStyle(host).color.match(/[\d.]+/g) || [0, 0, 0]).map(Number);
  return r * 0.299 + g * 0.587 + b * 0.114 > 128;
}

function press(label, pressed, act) {
  const button = html("button", "", label);
  if (pressed !== null) {
    button.setAttribute("aria-pressed", String(pressed));
  }
  button.addEventListener("click", act);
  return button;
}

function clip(text, length) {
  const letters = [...String(text)];
  return letters.length > length ? `${letters.slice(0, length - 1).join("")}…` : String(text);
}

// ---------------------------------------------------------------- charts

/** Round values from about `low` to `high` to put gridlines at. */
export function ticks(low, high, count = 5, whole = false) {
  const span = high - low || Math.abs(high) || 1;
  const rough = span / count;
  const power = 10 ** Math.floor(Math.log10(rough));
  const nice = [1, 2, 2.5, 5, 10].find((size) => size * power >= rough) * power;
  const step = whole ? Math.max(1, Math.ceil(nice)) : nice;
  const found = [];
  for (let i = Math.floor(low / step); i <= Math.ceil(high / step - 1e-9); i += 1) {
    found.push(Number((i * step).toPrecision(12)));
  }
  return found;
}

const number = (value) => value.toLocaleString("en-US", { maximumSignificantDigits: 6 });

/**
 * A chart to read values off, hide series in, and zoom into: the display
 * `{ kind, title, labels, series: [{ name, values }] }`.
 */
export function showChart(host, chart) {
  const root = html("div", "fgx-chart2");
  const hues = isDark(host) ? DARK_HUES : LIGHT_HUES;
  const shown = chart.series.map(() => true);
  let range = [0, chart.labels.length];
  let table = false;
  let at = null;
  const tools = html("div", "tools");
  const area = html("div");
  const tip = html("div", "fgx-tip");
  tip.hidden = true;
  tip.style.display = "none";
  root.append(html("div", "title", chart.title), tools, area, tip);
  host.append(root);

  const [width, height, left, right, top, bottom] = [640, 300, 48, 12, 10, 40];
  const drawTable = () => {
    const box = html("div", "data");
    const grid = html("table");
    const head = html("tr");
    head.append(html("th", "", ""), ...chart.series.map((series) => html("th", "", series.name)));
    grid.append(head, ...chart.labels.map((label, index) => {
      const line = html("tr");
      line.append(html("td", "", label), ...chart.series.map((series) => html("td", "", number(series.values[index]))));
      return line;
    }));
    box.append(grid);
    area.replaceChildren(box);
  };
  const drawTools = () => {
    tools.replaceChildren();
    if (chart.series.length > 1) {
      chart.series.forEach((series, index) => {
        const button = press("", shown[index], () => {
          shown[index] = !shown[index];
          if (!shown.some(Boolean)) {
            shown.fill(true);
          }
          draw();
        });
        const swatch = html("span", "swatch");
        swatch.style.background = hues[index];
        button.append(swatch, series.name);
        button.title = "Show or hide this series";
        tools.append(button);
      });
    }
    tools.append(press(table ? "Chart" : "Table", null, () => {
      table = !table;
      draw();
    }));
    if (range[1] - range[0] < chart.labels.length) {
      tools.append(press("Whole range", null, () => {
        range = [0, chart.labels.length];
        draw();
      }));
    }
  };
  function draw() {
    tip.style.display = "none";
    at = null;
    drawTools();
    if (table) {
      drawTable();
      return;
    }
    const [from, to] = range;
    const labels = chart.labels.slice(from, to);
    const lines = chart.series.map((series, index) => ({ ...series, index, values: series.values.slice(from, to) })).filter((line) => shown[line.index]);
    const values = lines.flatMap((line) => line.values);
    const bars = chart.kind === "bar";
    let low = Math.min(...values, ...(bars ? [0] : []));
    let high = Math.max(...values, ...(bars ? [0] : []));
    if (low === high) {
      [low, high] = [low - 1, high + 1];
    }
    // Counts have no halves to mark.
    const marks = ticks(low, high, 5, values.every(Number.isInteger));
    [low, high] = [Math.min(low, marks[0]), Math.max(high, marks[marks.length - 1])];
    const plot = svg("svg", {
      viewBox: `0 0 ${width} ${height}`, tabindex: "0", role: "img",
      "aria-label": `${chart.title}: a ${chart.kind} chart of ${labels.length} values. Arrow keys read them out.`
    });
    const slot = (width - left - right) / Math.max(1, labels.length);
    const x = (index) => left + slot * (index + 0.5);
    const y = (value) => top + (1 - (value - low) / (high - low)) * (height - top - bottom);
    for (const mark of marks) {
      plot.append(
        svg("line", { x1: left, x2: width - right, y1: y(mark), y2: y(mark), stroke: "currentColor", "stroke-opacity": mark === 0 ? 0.45 : 0.14 }),
        svg("text", { x: left - 6, y: y(mark) + 4, "text-anchor": "end", "fill-opacity": 0.75 }, number(mark))
      );
    }
    const room = Math.max(1, Math.ceil((Math.max(...labels.map((label) => label.length), 1) * 6.4 + 8) / slot));
    const every = room > 1 ? Math.min(room, Math.ceil(70 / slot)) : 1;
    labels.forEach((label, index) => {
      if (index % every === 0) {
        plot.append(svg("text", { x: x(index), y: height - bottom + 16, "text-anchor": "middle", "fill-opacity": 0.75 }, clip(label, Math.max(3, Math.floor((slot * every) / 6.4)))));
      }
    });
    const cursor = svg("line", { y1: top, y2: height - bottom, stroke: "currentColor", "stroke-opacity": 0.5, "stroke-dasharray": "3 3", visibility: "hidden" });
    plot.append(cursor);
    const dots = [];
    for (const line of lines) {
      const hue = hues[line.index];
      if (bars) {
        const wide = Math.min(24, slot * 0.7);
        line.values.forEach((value, index) => {
          const [end, base] = [y(value), y(0)];
          plot.append(svg("rect", { x: x(index) - wide / 2, y: Math.min(end, base), width: wide, height: Math.max(1, Math.abs(base - end)), rx: Math.min(4, wide / 2), fill: hue, class: `bar b${index}` }));
        });
      } else {
        plot.append(svg("polyline", {
          points: line.values.map((value, index) => `${x(index)},${y(value)}`).join(" "), fill: "none", stroke: hue, "stroke-width": 2, "stroke-linejoin": "round", "stroke-linecap": "round"
        }));
        const dot = svg("circle", { r: 4.5, fill: hue, stroke: "Canvas", "stroke-width": 2, visibility: "hidden" });
        dots.push({ dot, line });
        plot.append(dot);
      }
    }
    const band = svg("rect", { y: top, height: height - top - bottom, fill: "#2a78d6", "fill-opacity": 0.18, visibility: "hidden" });
    plot.append(band);
    area.replaceChildren(plot);
    const point = (index) => {
      at = Math.max(0, Math.min(labels.length - 1, index));
      if (!bars) {
        cursor.setAttribute("x1", x(at));
        cursor.setAttribute("x2", x(at));
        cursor.setAttribute("visibility", "visible");
        for (const { dot, line } of dots) {
          dot.setAttribute("cx", x(at));
          dot.setAttribute("cy", y(line.values[at]));
          dot.setAttribute("visibility", "visible");
        }
      }
      plot.querySelectorAll(".bar").forEach((bar) => bar.setAttribute("fill-opacity", bar.classList.contains(`b${at}`) ? 1 : 0.45));
      tip.replaceChildren(html("b", "", labels[at]), ...lines.map((line) => {
        const row = html("div");
        const swatch = html("span", "swatch");
        swatch.style.background = hues[line.index];
        row.append(swatch, lines.length > 1 || chart.series.length > 1 ? line.name : "", html("span", "value", number(line.values[at])));
        return row;
      }));
      tip.style.display = "";
      tip.hidden = false;
      const scale = plot.clientWidth / width || 1;
      const place = x(at) * scale;
      const box = tip.offsetWidth;
      tip.style.left = `${place + box + 14 > root.clientWidth ? Math.max(0, place - box - 10) : place + 10}px`;
      tip.style.top = `${area.offsetTop + 14}px`;
    };
    const leave = () => {
      tip.style.display = "none";
      cursor.setAttribute("visibility", "hidden");
      dots.forEach(({ dot }) => dot.setAttribute("visibility", "hidden"));
      plot.querySelectorAll(".bar").forEach((bar) => bar.removeAttribute("fill-opacity"));
    };
    const indexAt = (event) => {
      const box = plot.getBoundingClientRect();
      return Math.max(0, Math.min(labels.length - 1, Math.floor((((event.clientX - box.left) / box.width) * width - left) / slot)));
    };
    let start = null;
    plot.addEventListener("pointerdown", (event) => {
      start = indexAt(event);
      plot.setPointerCapture(event.pointerId);
    });
    plot.addEventListener("pointermove", (event) => {
      const index = indexAt(event);
      point(index);
      if (start !== null && index !== start) {
        const [a, b] = [Math.min(start, index), Math.max(start, index)];
        band.setAttribute("x", left + slot * a);
        band.setAttribute("width", slot * (b - a + 1));
        band.setAttribute("visibility", "visible");
      }
    });
    plot.addEventListener("pointerup", (event) => {
      const end = indexAt(event);
      if (start !== null && Math.abs(end - start) >= 1 && labels.length > 2) {
        range = [from + Math.min(start, end), from + Math.max(start, end) + 1];
        draw();
      }
      start = null;
    });
    plot.addEventListener("pointerleave", leave);
    plot.addEventListener("blur", leave);
    plot.addEventListener("keydown", (event) => {
      const step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
      if (step) {
        event.preventDefault();
        event.stopPropagation();
        point(at === null ? (step > 0 ? 0 : labels.length - 1) : at + step);
      }
    });
  }
  draw();
}

// ---------------------------------------------------------------- graphs

const MOST_NODES = 400;

/**
 * Where a graph's nodes stand: pushed apart from one another, held together
 * by their links, with those that have none in rows along the bottom. The
 * same graph always gets the same picture.
 */
export function layOut(nodes, edges, width, height) {
  const linked = new Set(edges.flat());
  if (linked.size > 0 && linked.size < nodes.length) {
    const inside = [...linked].sort((a, b) => a - b);
    const loners = nodes.map((_, i) => i).filter((i) => !linked.has(i));
    const perRow = Math.max(1, Math.floor((width - 40) / 130));
    const rows = Math.min(4, Math.ceil(loners.length / perRow));
    const each = Math.ceil(loners.length / rows);
    const above = layOut(inside.map((i) => nodes[i]), edges.map(([from, to]) => [inside.indexOf(from), inside.indexOf(to)]), width, height - rows * 40);
    const places = [];
    inside.forEach((i, at) => {
      places[i] = above[at];
    });
    loners.forEach((i, at) => {
      const line = Math.floor(at / each);
      const count = Math.min(each, loners.length - line * each);
      places[i] = { x: (width / count) * ((at % each) + 0.5), y: height - rows * 40 + line * 40 + 12 };
    });
    return places;
  }
  const golden = Math.PI * (3 - Math.sqrt(5));
  const spread = Math.min(width, height) * 0.45;
  const places = nodes.map((_, i) => {
    const far = Math.sqrt((i + 0.5) / nodes.length) * spread;
    return { x: width / 2 + far * Math.cos(i * golden), y: height / 2 + far * Math.sin(i * golden) };
  });
  const ideal = Math.min(150, Math.sqrt((width * height) / Math.max(1, nodes.length)) * 0.72);
  const rounds = nodes.length > 150 ? 120 : 320;
  for (let round = 0; round < rounds; round += 1) {
    const moves = places.map(() => ({ x: 0, y: 0 }));
    for (let i = 0; i < places.length; i += 1) {
      for (let j = i + 1; j < places.length; j += 1) {
        const [dx, dy] = [places[i].x - places[j].x || 0.01, places[i].y - places[j].y || 0.01];
        const push = (ideal * ideal) / (dx * dx + dy * dy);
        moves[i].x += dx * push;
        moves[i].y += dy * push;
        moves[j].x -= dx * push;
        moves[j].y -= dy * push;
      }
      // A gentle pull inward keeps parts that share no link in view.
      moves[i].x += (width / 2 - places[i].x) * 0.1;
      moves[i].y += (height / 2 - places[i].y) * 0.16;
    }
    for (const [from, to] of edges) {
      const [dx, dy] = [places[to].x - places[from].x, places[to].y - places[from].y];
      const pull = Math.hypot(dx, dy) / ideal;
      moves[from].x += dx * pull * 0.5;
      moves[from].y += dy * pull * 0.5;
      moves[to].x -= dx * pull * 0.5;
      moves[to].y -= dy * pull * 0.5;
    }
    const most = (1 - round / rounds) * ideal * 0.5 + 0.5;
    moves.forEach((move, i) => {
      const length = Math.hypot(move.x, move.y) || 1;
      const step = Math.min(length, most) / length;
      places[i].x += move.x * step;
      places[i].y += move.y * step;
    });
  }
  // Settled freely, then fitted to the frame: walls to run into would pile
  // up whatever has no links to hold it.
  const span = (key) => {
    const values = places.map((place) => place[key]);
    return [Math.min(...values), Math.max(...values)];
  };
  const [[left, right], [high, low]] = [span("x"), span("y")];
  const across = (width - 96) / Math.max(1, right - left);
  const down = (height - 52) / Math.max(1, low - high);
  // The wide way may stretch a little further, as the frame is wide.
  const scale = Math.min(1.1, across, down);
  const wide = Math.min(across, scale * 1.35);
  places.forEach((place) => {
    place.x = width / 2 + (place.x - (left + right) / 2) * wide;
    place.y = height / 2 - 4 + (place.y - (high + low) / 2) * scale;
  });
  return places;
}

/**
 * A graph to explore: `{ nodes: [{ id, label, group, detail }], edges:
 * [{ from, to, label }] }`. A node an edge names without listing is added.
 */
export function showGraph(host, graph) {
  if (!graph || !(Array.isArray(graph.nodes) || Array.isArray(graph.edges))) {
    throw new Error("a graph has a list of nodes and a list of edges");
  }
  const byId = new Map();
  for (const node of graph.nodes || []) {
    byId.set(String(node.id), { ...node, id: String(node.id) });
  }
  const links = (graph.edges || []).map((edge) => ({ from: String(edge.from), to: String(edge.to), label: edge.label || "" }));
  for (const link of links) {
    for (const id of [link.from, link.to]) {
      if (!byId.has(id)) {
        byId.set(id, { id });
      }
    }
  }
  const every = [...byId.values()];
  const nodes = every.slice(0, MOST_NODES);
  const order = new Map(nodes.map((node, index) => [node.id, index]));
  const edges = links.filter((link) => order.has(link.from) && order.has(link.to));
  const groups = [...new Set(nodes.map((node) => node.group || ""))];
  const hues = isDark(host) ? DARK_HUES : LIGHT_HUES;
  const hueOf = (group) => (group === "" ? REST_HUE : hues[groups.filter(Boolean).indexOf(group)] || REST_HUE);
  const [width, height] = [760, 420];
  const places = layOut(nodes, edges.map((edge) => [order.get(edge.from), order.get(edge.to)]), width, height);
  const degree = nodes.map((node) => edges.filter((edge) => edge.from === node.id || edge.to === node.id).length);

  const root = html("div", "fgx-graph");
  const tools = html("div", "tools");
  const about = html("div", "about", `${every.length} things, ${links.length} links${every.length > nodes.length ? `; the first ${nodes.length} are drawn` : ""}. Point at one to see what it touches.`);
  const plain = about.textContent;
  const search = html("input");
  search.type = "search";
  search.placeholder = "Find";
  search.setAttribute("aria-label", "Find in the graph");
  const picture = svg("svg", { viewBox: `0 0 ${width} ${height}`, role: "group", "aria-label": "Graph" });
  const mark = `fgx-arrow-${Math.random().toString(36).slice(2)}`;
  const defs = svg("defs");
  const arrow = svg("marker", { id: mark, viewBox: "0 0 8 8", refX: 7, refY: 4, markerWidth: 7, markerHeight: 7, orient: "auto-start-reverse" });
  arrow.append(svg("path", { d: "M0 0L8 4L0 8z", fill: "currentColor", "fill-opacity": 0.55 }));
  defs.append(arrow);
  const world = svg("g");
  picture.append(defs, world);
  const hidden = new Set();
  const size = (index) => 6 + Math.min(8, Math.sqrt(degree[index]) * 2.2);
  const lines = edges.map((edge) => {
    const group = svg("g");
    const line = svg("line", { stroke: "currentColor", "stroke-opacity": 0.35, "marker-end": `url(#${mark})` });
    const label = svg("text", { "text-anchor": "middle", "fill-opacity": 0.75, visibility: "hidden", "font-size": "10" }, clip(edge.label, 28));
    group.append(line, label);
    world.append(group);
    return { edge, group, line, label };
  });
  const marks = nodes.map((node, index) => {
    const name = node.label || node.id;
    const group = svg("g", { class: "node", tabindex: "0", role: "button", "aria-label": `${name}${node.group ? `, ${node.group}` : ""}, ${degree[index]} links` });
    group.append(
      svg("circle", { r: size(index), fill: hueOf(node.group || ""), stroke: "Canvas", "stroke-width": 1.5 }),
      svg("text", { y: size(index) + 12, "text-anchor": "middle" }, clip(name, 22))
    );
    world.append(group);
    return group;
  });
  const place = () => {
    marks.forEach((group, i) => group.setAttribute("transform", `translate(${places[i].x} ${places[i].y})`));
    for (const { edge, line, label } of lines) {
      const [a, b] = [places[order.get(edge.from)], places[order.get(edge.to)]];
      const length = Math.hypot(b.x - a.x, b.y - a.y) || 1;
      const trim = (index) => (size(index) + 2) / length;
      const [s, e] = [trim(order.get(edge.from)), 1 - trim(order.get(edge.to))];
      line.setAttribute("x1", a.x + (b.x - a.x) * s);
      line.setAttribute("y1", a.y + (b.y - a.y) * s);
      line.setAttribute("x2", a.x + (b.x - a.x) * e);
      line.setAttribute("y2", a.y + (b.y - a.y) * e);
      label.setAttribute("x", (a.x + b.x) / 2);
      label.setAttribute("y", (a.y + b.y) / 2 - 4);
    }
  };
  let pinned = null;
  const focus = (index) => {
    const wanted = search.value.trim().toLowerCase();
    const near = new Set(index === null ? [] : [nodes[index].id]);
    if (index !== null) {
      edges.forEach((edge) => {
        if (edge.from === nodes[index].id || edge.to === nodes[index].id) {
          near.add(edge.from);
          near.add(edge.to);
        }
      });
    }
    marks.forEach((group, i) => {
      const node = nodes[i];
      const gone = hidden.has(node.group || "");
      group.style.display = gone ? "none" : "";
      const matches = !wanted || `${node.label || ""} ${node.id} ${node.detail || ""}`.toLowerCase().includes(wanted);
      group.classList.toggle("faded", index !== null ? !near.has(node.id) : !matches);
    });
    for (const { edge, group, label } of lines) {
      const touching = index !== null && (edge.from === nodes[index].id || edge.to === nodes[index].id);
      const gone = [edge.from, edge.to].some((id) => hidden.has(nodes[order.get(id)].group || ""));
      group.style.display = gone ? "none" : "";
      group.classList.toggle("faded", index !== null ? !touching : Boolean(wanted));
      label.setAttribute("visibility", touching && edge.label ? "visible" : "hidden");
    }
    if (index === null) {
      about.textContent = plain;
    } else {
      const node = nodes[index];
      const out = edges.filter((edge) => edge.from === node.id).map((edge) => `${edge.label || "→"} ${(byId.get(edge.to).label || edge.to)}`);
      const into = edges.filter((edge) => edge.to === node.id).map((edge) => `${(byId.get(edge.from).label || edge.from)} ${edge.label || "→ it"}`);
      about.replaceChildren(html("b", "", node.label || node.id), ` ${[node.group, node.detail].filter(Boolean).join(" · ")}${out.length + into.length > 0 ? " — " : ""}${clip([...out, ...into].join("; "), 260)}`);
    }
  };
  let view = { x: 0, y: 0, scale: 1 };
  const move = () => world.setAttribute("transform", `translate(${view.x} ${view.y}) scale(${view.scale})`);
  const zoom = (factor, cx = width / 2, cy = height / 2) => {
    const scale = Math.max(0.3, Math.min(5, view.scale * factor));
    view = { scale, x: cx - ((cx - view.x) / view.scale) * scale, y: cy - ((cy - view.y) / view.scale) * scale };
    move();
  };
  const inPicture = (event) => {
    const box = picture.getBoundingClientRect();
    const scale = Math.min(box.width / width, box.height / height);
    return { x: (event.clientX - box.left - (box.width - width * scale) / 2) / scale, y: (event.clientY - box.top - (box.height - height * scale) / 2) / scale };
  };
  let drag = null;
  picture.addEventListener("pointerdown", (event) => {
    const index = marks.findIndex((group) => group.contains(event.target));
    drag = { index, from: inPicture(event), moved: false };
    picture.setPointerCapture(event.pointerId);
  });
  picture.addEventListener("pointermove", (event) => {
    if (!drag) {
      if (pinned === null) {
        const index = marks.findIndex((group) => group.contains(event.target));
        focus(index < 0 ? null : index);
      }
      return;
    }
    const now = inPicture(event);
    const [dx, dy] = [now.x - drag.from.x, now.y - drag.from.y];
    drag.moved = drag.moved || Math.hypot(dx, dy) > 3;
    if (!drag.moved) {
      return;
    }
    drag.from = now;
    if (drag.index >= 0) {
      places[drag.index].x += dx / view.scale;
      places[drag.index].y += dy / view.scale;
      place();
    } else {
      view.x += dx;
      view.y += dy;
      move();
    }
  });
  picture.addEventListener("pointerup", () => {
    if (drag && !drag.moved) {
      pinned = drag.index >= 0 && drag.index !== pinned ? drag.index : null;
      focus(pinned);
    }
    drag = null;
  });
  picture.addEventListener("wheel", (event) => {
    if (event.ctrlKey || event.metaKey) {
      event.preventDefault();
      const { x, y } = inPicture(event);
      zoom(event.deltaY > 0 ? 0.9 : 1.1, x, y);
    }
  }, { passive: false });
  marks.forEach((group, index) => {
    group.addEventListener("focus", () => focus(index));
    group.addEventListener("blur", () => focus(pinned));
  });
  search.addEventListener("input", () => {
    pinned = null;
    focus(null);
  });
  const list = html("div", "links");
  list.style.display = "none";
  const listing = press("List", null, () => {
    const open = list.style.display === "none";
    list.style.display = open ? "" : "none";
    picture.style.display = open ? "none" : "";
    listing.textContent = open ? "Picture" : "List";
  });
  for (const link of links) {
    list.append(html("div", "", `${byId.get(link.from).label || link.from} — ${link.label || "→"} — ${byId.get(link.to).label || link.to}`));
  }
  tools.append(search, press("+", null, () => zoom(1.25)), press("−", null, () => zoom(0.8)), press("Reset", null, () => {
    view = { x: 0, y: 0, scale: 1 };
    move();
  }), listing);
  for (const group of groups.filter(Boolean)) {
    const button = press("", true, () => {
      if (!hidden.delete(group)) {
        hidden.add(group);
      }
      button.setAttribute("aria-pressed", String(!hidden.has(group)));
      focus(pinned);
    });
    const swatch = html("span", "swatch");
    swatch.style.background = hueOf(group);
    button.append(swatch, group);
    tools.append(button);
  }
  root.append(tools, picture, list, about);
  host.append(root);
  place();
  focus(null);
}

// ---------------------------------------------------------------- the team

const TONES = { active: "#2a78d6", good: "#0ca30c", warn: "#d98a00", bad: "#d03b3b" };

/**
 * A team's work as a picture: who asked, who planned, who does which part at
 * the same time, and where the results come together.
 */
export function showFlow(host, board) {
  const kind = (row) => row.kind || "answer";
  const first = board.rows.filter((row) => kind(row) === "plan");
  const last = board.rows.filter((row) => row.last);
  const parts = board.rows.filter((row) => !first.includes(row) && !last.includes(row));
  const columns = [[{ who: "You", state: "", tone: "good" }], first, parts, last].filter((column) => column.length > 0);
  if (columns.length < 3 && parts.length < 2) {
    return;
  }
  const tall = Math.max(...columns.map((column) => column.length));
  const [width, row, boxHeight] = [760, 46, 34];
  const height = tall * row + 6;
  const boxWidth = Math.min(200, (width - (columns.length - 1) * 36) / columns.length);
  const gap = columns.length > 1 ? (width - boxWidth * columns.length) / (columns.length - 1) : 0;
  const picture = svg("svg", { viewBox: `0 0 ${width} ${height}`, role: "img", "aria-label": board.rows.map((one) => `${one.who}: ${one.state}`).join("; ") });
  const spot = (column, index) => ({
    x: column * (boxWidth + gap),
    y: height / 2 + (index - (columns[column].length - 1) / 2) * row
  });
  columns.forEach((column, at) => {
    if (at === 0) {
      return;
    }
    column.forEach((one, index) => {
      const to = spot(at, index);
      columns[at - 1].forEach((_, before) => {
        const from = spot(at - 1, before);
        const [x1, x2] = [from.x + boxWidth, to.x];
        const middle = (x1 + x2) / 2;
        picture.append(svg("path", {
          d: `M${x1} ${from.y}C${middle} ${from.y} ${middle} ${to.y} ${x2} ${to.y}`, fill: "none", "stroke-width": 1.8,
          stroke: TONES[one.tone] || "currentColor", "stroke-opacity": one.tone === "active" ? 0.95 : 0.5, class: one.tone === "active" ? "active-line" : ""
        }));
      });
    });
  });
  columns.forEach((column, at) => column.forEach((one, index) => {
    const { x, y } = spot(at, index);
    const letters = Math.floor((boxWidth - 16) / 6.6);
    picture.append(
      svg("rect", { x, y: y - boxHeight / 2, width: boxWidth, height: boxHeight, rx: 6, fill: "currentColor", "fill-opacity": 0.05, stroke: TONES[one.tone] || "currentColor", "stroke-width": one.tone === "active" ? 2 : 1.2 }),
      svg("text", { x: x + 8, y: one.state ? y - 2 : y + 4, "font-weight": "600" }, clip(one.who, letters)),
      ...(one.state ? [svg("text", { x: x + 8, y: y + 11, "fill-opacity": 0.75 }, clip(one.state, letters))] : [])
    );
  }));
  const box = html("div", "fgx-flow");
  box.append(picture);
  host.append(box);
}

/**
 * Questions an agent has for the person, with the answers it offers and room
 * for another. `send(answers)` gets one text per question.
 */
export function showQuestions(host, { who, items }, send) {
  const form = html("form", "fgx-ask");
  form.append(html("div", "", `${who} needs to know:`));
  const answers = items.map(() => "");
  items.forEach((item, index) => {
    const set = html("fieldset");
    set.append(html("legend", "", item.text));
    const options = html("div", "options");
    const other = html("input");
    other.type = "text";
    other.placeholder = item.options.length > 0 ? "or something else" : "Your answer";
    other.setAttribute("aria-label", `${item.text} Another answer`);
    const buttons = item.options.map((option) => {
      const button = press(option, false, () => {
        answers[index] = option;
        other.value = "";
        buttons.forEach((one) => one.setAttribute("aria-pressed", String(one === button)));
        if (items.length === 1) {
          finish();
        }
      });
      button.type = "button";
      return button;
    });
    other.addEventListener("input", () => {
      answers[index] = other.value.trim();
      buttons.forEach((one) => one.setAttribute("aria-pressed", "false"));
    });
    options.append(...buttons);
    set.append(options, other);
    form.append(set);
  });
  const finish = () => {
    form.querySelectorAll("button, input").forEach((one) => {
      one.disabled = true;
    });
    send(answers);
  };
  const sender = html("button", "send", "Send");
  sender.type = "submit";
  form.append(sender);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    finish();
  });
  host.append(form);
}
