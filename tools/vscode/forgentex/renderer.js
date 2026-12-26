// The viewer for what a notebook shows besides text, tables, and charts:
// pictures, sound, video, 3D models to turn, documents, and pages; and the
// live board of what each AI is doing.
//
// Two hosts. VS Code loads it as a notebook renderer (`activate`);
// a page made by `fgx notebook render` carries it, with the modules it
// imports, and calls `mountAll`.
// It loads nothing, from the network or otherwise. Everything a notebook
// supplies is set as text or as a data source, never as markup, and a
// `text/html` display runs in a sandboxed frame that can reach neither the
// page around it nor the network.

import { isDocument, showDocument } from "./viewer_documents.js";
import { GRAPH_STYLE, showChart, showFlow, showGraph, showQuestions } from "./viewer_graphs.js";

const MEDIA = "application/vnd.forgentex.media+json";
// A file as it is, after a line of JSON about it: no base64, for large ones.
const FILE = "application/vnd.forgentex.file";
const CHART = "application/vnd.forgentex.chart+json";
const GRAPH = "application/vnd.forgentex.graph+json";

const STYLE = `
.fgx-media { margin: 0; color: inherit; font: inherit; max-width: 100%; }
.fgx-media figcaption { display: flex; flex-wrap: wrap; gap: 4px 12px; align-items: center; font-size: 12px; margin-top: 6px; opacity: .85; }
.fgx-media figcaption b { font-weight: 600; }
.fgx-media img, .fgx-media video { display: block; max-width: 100%; max-height: 560px; border-radius: 4px; }
.fgx-media img { cursor: zoom-in; background: repeating-conic-gradient(rgba(128,128,128,.22) 0 25%, transparent 0 50%) 0 0 / 16px 16px; }
.fgx-media .zoom { overflow: auto; max-height: 80vh; }
.fgx-media .zoom.full img { max-width: none; max-height: none; cursor: zoom-out; }
.fgx-media audio { display: block; width: 100%; max-width: 640px; margin-top: 6px; }
.fgx-media canvas { display: block; width: 100%; max-width: 640px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; box-sizing: border-box; }
.fgx-media canvas.wave { height: 72px; cursor: pointer; }
.fgx-media canvas.spectrum { height: 200px; cursor: pointer; background: #06122b; }
.fgx-media .bar { display: flex; flex-wrap: wrap; gap: 6px 10px; align-items: center; margin: 0 0 6px; font-size: 12px; }
.fgx-media button[aria-pressed="true"] { background: rgba(42,120,214,.25); border-color: #2a78d6; }
.fgx-media input { font: inherit; color: inherit; background: transparent; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; padding: 2px 8px; }
.fgx-media .readout { font-size: 12px; min-height: 1.4em; opacity: .85; font-variant-numeric: tabular-nums; }
.fgx-media .sheet { overflow: auto; max-height: 420px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; }
.fgx-media table { border-collapse: collapse; font-size: 12.5px; margin: 0; }
.fgx-media td, .fgx-media th { border: 0; border-bottom: 1px solid rgba(128,128,128,.25); padding: 3px 10px; text-align: left; vertical-align: top; white-space: pre-wrap; }
.fgx-media .num { text-align: right; font-variant-numeric: tabular-nums; }
.fgx-media .sheet thead th { position: sticky; top: 0; background: var(--vscode-editor-background, var(--surface, Canvas)); }
.fgx-media th button { border: 0; padding: 0; font-weight: 600; }
.fgx-media pre.text { max-height: 420px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; margin: 0; padding: 8px 10px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; }
.fgx-media .json { font-family: var(--vscode-editor-font-family, ui-monospace, Consolas, monospace); font-size: 12.5px; max-height: 420px; overflow: auto; }
.fgx-media .json details > details, .fgx-media .json .leaf { margin-left: 18px; }
.fgx-media .json summary { cursor: pointer; }
.fgx-media .json .count { opacity: .65; }
.fgx-media .paper, .fgx-media .latex { max-width: 760px; line-height: 1.55; }
.fgx-media .paper { max-height: 600px; overflow: auto; padding: 24px 32px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; box-sizing: border-box; }
.fgx-media .paper td { border: 1px solid rgba(128,128,128,.4); }
.fgx-media .paper img, .fgx-media .slide img { background: none; cursor: default; }
/* A math font by name: only one knows how to stretch a bracket. */
.fgx-media math, .fgx-media math * { font-family: "Cambria Math", "STIX Two Math", "Latin Modern Math", "Noto Sans Math", math; }
.fgx-media math { font-size: 1.15em; }
.fgx-media math[display="block"] { margin: .7em 0; padding: 2px 0; overflow-x: auto; overflow-y: hidden; }
.fgx-media .unknown { color: #d03b3b; }
.fgx-media .slide { position: relative; container-type: inline-size; width: 100%; max-width: 760px; background: #fff; color: #1a1a1a; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; overflow: hidden; }
.fgx-media .slide .box { position: absolute; font-size: 2.6cqw; line-height: 1.25; overflow: hidden; }
.fgx-media .slide .loose { position: static; margin: 2cqw 4cqw; }
.fgx-media .slide .title { font-size: 5cqw; font-weight: 600; }
.fgx-media .slide .point:not(:empty)::before { content: "• "; }
.fgx-media .slide img { width: 100%; height: 100%; object-fit: contain; }
.fgx-media .slide table { font-size: 2.2cqw; }
.fgx-media .slide td { border: 1px solid #bbb; }
.fgx-media .pages { max-height: 640px; overflow: auto; padding: 12px; background: rgba(128,128,128,.18); border-radius: 4px; }
.fgx-media canvas.page { max-width: none; margin: 0 auto 12px; border: 0; border-radius: 0; background: #fff; box-shadow: 0 1px 4px rgba(0,0,0,.3); }
.fgx-media iframe.tall { height: 640px; }
.fgx-media canvas.model { height: 380px; cursor: grab; touch-action: none; }
.fgx-media canvas:focus-visible { outline: 2px solid #2a78d6; outline-offset: 2px; }
.fgx-media iframe { display: block; width: 100%; height: 320px; border: 1px solid rgba(128,128,128,.35); border-radius: 4px; background: #fff; box-sizing: border-box; }
.fgx-media button { font: inherit; color: inherit; background: transparent; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; padding: 1px 8px; cursor: pointer; }
.fgx-media .problem { padding: 8px 10px; border: 1px solid rgba(128,128,128,.5); border-radius: 4px; }
.fgx-board { font: inherit; font-size: 13px; max-width: 760px; }
.fgx-board .top { display: flex; flex-wrap: wrap; gap: 4px 10px; align-items: baseline; margin-bottom: 6px; }
.fgx-board .steps { font-size: 12px; opacity: .8; }
.fgx-board .steps b { font-weight: 700; text-decoration: underline; text-underline-offset: 3px; }
.fgx-board .row { border-left: 3px solid rgba(128,128,128,.45); padding: 4px 0 4px 10px; margin: 6px 0; }
.fgx-board .row.active { border-left-color: #2a78d6; }
.fgx-board .row.good { border-left-color: #0ca30c; }
.fgx-board .row.warn { border-left-color: #d98a00; }
.fgx-board .row.bad { border-left-color: #d03b3b; }
.fgx-board .line { display: flex; flex-wrap: wrap; gap: 2px 10px; align-items: baseline; }
.fgx-board .line b { font-weight: 600; }
.fgx-board .state { font-size: 12px; }
.fgx-board .nums { font-size: 12px; opacity: .75; margin-left: auto; font-variant-numeric: tabular-nums; }
.fgx-board .part { font-size: 12px; opacity: .85; overflow-wrap: anywhere; }
.fgx-board pre { margin: 4px 0 0; font-size: 12px; line-height: 1.45; max-height: 4.4em; overflow: hidden; display: flex; flex-direction: column; justify-content: flex-end; white-space: pre-wrap; overflow-wrap: anywhere; opacity: .8; }
.fgx-board .dot { display: inline-block; width: 8px; height: 8px; border-radius: 50%; background: #2a78d6; margin-right: 6px; }
@media (prefers-reduced-motion: no-preference) {
  .fgx-board .active .dot { animation: fgx-pulse 1.1s ease-in-out infinite; }
  @keyframes fgx-pulse { 50% { opacity: .25; } }
}
`;

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function addStyle(host) {
  host.append(el("style", "", STYLE + GRAPH_STYLE));
}

function toBytes(base64) {
  const text = atob(base64);
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i += 1) {
    bytes[i] = text.charCodeAt(i);
  }
  return bytes;
}

function sizeText(bytes) {
  return bytes < 1024 ? `${bytes} bytes` : bytes < 1048576 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / 1048576).toFixed(1)} MB`;
}

// ---------------------------------------------------------------- media

/**
 * Show one media display in `host`: `{ title, mime, bytes, base64 }`, or with
 * the bytes themselves as `data`. Returns what to call when it goes away.
 */
export function mountMedia(host, media, tools = {}) {
  host.replaceChildren();
  addStyle(host);
  const figure = el("figure", "fgx-media");
  const caption = el("figcaption");
  const note = el("span");
  const kind = media.mime.split("/")[0];
  const data = media.data || toBytes(media.base64);
  let uri = "";
  if (["image", "audio", "video"].includes(kind)) {
    uri = URL.createObjectURL(new Blob([data], { type: media.mime }));
  }
  let closed = false;
  let dispose = () => {};
  const problem = (error) => figure.prepend(el("div", "problem", `This ${media.mime} cannot be shown: ${error.message}`));
  try {
    if (kind === "image") {
      showImage(figure, media, uri, note);
    } else if (kind === "audio") {
      dispose = showAudio(figure, media, data, uri, note);
    } else if (kind === "video") {
      const video = el("video");
      video.controls = true;
      video.src = uri;
      video.setAttribute("aria-label", media.title);
      video.addEventListener("loadedmetadata", () => {
        note.textContent = `${video.videoWidth} × ${video.videoHeight} · ${video.duration.toFixed(1)} s`;
      });
      video.addEventListener("error", () => {
        note.textContent = "this window cannot play how it is encoded; VP8 or VP9 in WebM plays everywhere";
      });
      figure.append(video);
    } else if (kind === "model") {
      dispose = showModel(figure, caption, media, data, note);
    } else if (media.mime === "text/html") {
      dispose = showPage(figure, media, data, note);
    } else if (media.mime === GRAPH || media.mime === CHART) {
      const area = el("div");
      figure.append(area);
      // Its colours and tips go by the page, so it is drawn once it is in it.
      queueMicrotask(() => {
        try {
          (media.mime === GRAPH ? showGraph : checkedChart)(area, JSON.parse(new TextDecoder().decode(data)));
        } catch (error) {
          problem(error);
        }
      });
    } else if (isDocument(media.mime)) {
      const area = el("div");
      figure.append(area);
      showDocument(area, media.mime, data, tools).then((close) => {
        if (closed) {
          close();
        } else {
          dispose = close;
        }
      }, problem);
    } else {
      throw new Error("there is no viewer for this type");
    }
  } catch (error) {
    problem(error);
  }
  caption.prepend(el("b", "", media.title), el("span", "", `${media.mime} · ${sizeText(media.bytes)}`), note);
  figure.append(caption);
  host.append(figure);
  return () => {
    closed = true;
    dispose();
    if (uri) {
      URL.revokeObjectURL(uri);
    }
  };
}

function checkedChart(host, chart) {
  const { labels, series } = chart;
  if (!Array.isArray(labels) || !Array.isArray(series) || series.length === 0 || series.length > 8) {
    throw new Error("a chart has labels and one to eight series");
  }
  const short = series.find((one) => !Array.isArray(one.values) || one.values.length !== labels.length);
  if (short) {
    throw new Error(`series ${short.name} does not have a value for each label`);
  }
  showChart(host, { ...chart, title: chart.title || "", labels: labels.map(String) });
}

function showImage(figure, media, uri, note) {
  // An <img> never runs what an SVG holds, unlike the SVG put in the page.
  const box = el("div", "zoom");
  const image = el("img");
  image.alt = media.title;
  image.tabIndex = 0;
  image.title = "Click for full size";
  image.addEventListener("load", () => {
    note.textContent = `${image.naturalWidth} × ${image.naturalHeight}`;
  });
  image.addEventListener("error", () => {
    note.textContent = "the picture could not be read";
  });
  const zoom = () => box.classList.toggle("full");
  image.addEventListener("click", zoom);
  image.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      zoom();
    }
  });
  image.src = uri;
  box.append(image);
  figure.append(box);
}

/** The strength of each frequency in `size` samples from `from`, in decibels. */
function spectrumAt(samples, from, size, twiddles) {
  const real = new Float32Array(size);
  const imaginary = new Float32Array(size);
  for (let i = 0, j = 0; i < size; i += 1) {
    // A Hann window, and the bit-reversed order the transform starts from.
    real[j] = (samples[from + i] || 0) * (0.5 - 0.5 * Math.cos((2 * Math.PI * i) / (size - 1)));
    for (let bit = size >> 1; (j ^= bit) < bit && bit > 0; bit >>= 1);
  }
  for (let half = 1; half < size; half *= 2) {
    const step = size / (half * 2);
    for (let start = 0; start < size; start += half * 2) {
      for (let k = 0; k < half; k += 1) {
        const [c, s] = [twiddles[k * step * 2], twiddles[k * step * 2 + 1]];
        const [a, b] = [start + k, start + k + half];
        const [x, y] = [real[b] * c - imaginary[b] * s, real[b] * s + imaginary[b] * c];
        real[b] = real[a] - x;
        imaginary[b] = imaginary[a] - y;
        real[a] += x;
        imaginary[a] += y;
      }
    }
  }
  return Array.from({ length: size / 2 }, (_, i) => 20 * Math.log10(Math.hypot(real[i], imaginary[i]) / (size / 4) + 1e-9));
}

/**
 * Sound as frequencies over time: `columns` spectra, each a list of decibels
 * from 0 Hz up to half of `rate`.
 */
export function spectrogram(samples, columns, size = 1024) {
  const twiddles = new Float32Array(size);
  for (let i = 0; i < size / 2; i += 1) {
    twiddles[i * 2] = Math.cos((2 * Math.PI * i) / size);
    twiddles[i * 2 + 1] = -Math.sin((2 * Math.PI * i) / size);
  }
  const span = Math.max(0, samples.length - size);
  return Array.from({ length: columns }, (_, column) =>
    spectrumAt(samples, Math.round((column / Math.max(1, columns - 1)) * span), size, twiddles));
}

const QUIET = -90;

function showAudio(figure, media, data, uri, note) {
  const bar = el("div", "bar");
  const wave = el("canvas", "wave");
  const spectrum = el("canvas", "spectrum");
  const readout = el("div", "readout");
  const audio = el("audio");
  audio.controls = true;
  audio.src = uri;
  audio.setAttribute("aria-label", media.title);
  figure.append(bar, wave, spectrum, audio, readout);
  let peaks = null;
  let picture = null;
  let bands = null;
  let top = 0;
  let sound = null;
  const at = () => (audio.duration ? audio.currentTime / audio.duration : 0);
  const fit = (canvas) => {
    canvas.width = Math.max(1, Math.round(canvas.clientWidth * devicePixelRatio));
    canvas.height = Math.max(1, Math.round(canvas.clientHeight * devicePixelRatio));
    return canvas.getContext("2d");
  };
  const drawWave = () => {
    const pen = fit(wave);
    const { width, height } = wave;
    peaks.forEach((peak, index) => {
      const tall = Math.max(devicePixelRatio, peak * height * 0.94);
      pen.fillStyle = index / peaks.length < at() ? "#2a78d6" : "rgba(128,128,128,.75)";
      pen.fillRect((index / peaks.length) * width, (height - tall) / 2, Math.max(1, width / peaks.length - devicePixelRatio), tall);
    });
  };
  // One hue from dark to light, so louder always reads as brighter.
  const shade = (level) => {
    const stops = [[6, 18, 43], [16, 62, 124], [42, 120, 214], [140, 190, 245], [240, 247, 255]];
    const place = Math.max(0, Math.min(0.9999, level)) * (stops.length - 1);
    const [low, high] = [stops[Math.floor(place)], stops[Math.floor(place) + 1]];
    return low.map((value, i) => value + (high[i] - value) * (place % 1));
  };
  const makePicture = () => {
    const columns = 640;
    const size = sound.length > 8192 ? 1024 : 256;
    bands = spectrogram(sound.getChannelData(0), columns, size);
    // Drawn up to the highest frequency that is there, not to what the
    // decoder's own rate would allow.
    let highest = 0;
    let loudest = -Infinity;
    bands.forEach((band) => band.forEach((value) => { loudest = Math.max(loudest, value); }));
    bands.forEach((band) => band.forEach((value, i) => {
      if (value > loudest - 60 && i > highest) {
        highest = i;
      }
    }));
    const rows = Math.min(size / 2, Math.max(16, Math.ceil(highest * 1.15) + 1));
    top = (rows / (size / 2)) * (sound.sampleRate / 2);
    picture = document.createElement("canvas");
    picture.width = columns;
    picture.height = rows;
    const pen = picture.getContext("2d");
    const image = pen.createImageData(columns, rows);
    bands.forEach((band, x) => {
      for (let y = 0; y < rows; y += 1) {
        const color = shade((band[y] - loudest - QUIET) / -QUIET);
        image.data.set([color[0], color[1], color[2], 255], ((rows - 1 - y) * columns + x) * 4);
      }
    });
    pen.putImageData(image, 0, 0);
  };
  const hertz = (value) => (value >= 1000 ? `${Number((value / 1000).toPrecision(3))} kHz` : `${Math.round(value)} Hz`);
  const drawSpectrum = () => {
    if (!picture) {
      makePicture();
    }
    const pen = fit(spectrum);
    const { width, height } = spectrum;
    const size = 11 * devicePixelRatio;
    pen.imageSmoothingEnabled = true;
    pen.drawImage(picture, 0, 0, width, height);
    pen.font = `${size}px sans-serif`;
    for (const part of [0.25, 0.5, 0.75]) {
      const y = height * (1 - part);
      pen.fillStyle = "rgba(255,255,255,.28)";
      pen.fillRect(0, y, width, 1);
      pen.fillStyle = "#fff";
      pen.fillText(hertz(top * part), 4 * devicePixelRatio, y - 3 * devicePixelRatio);
    }
    pen.fillStyle = "#ffd27f";
    pen.fillRect(at() * width, 0, 2 * devicePixelRatio, height);
  };
  const views = [["Waveform", wave, drawWave], ["Spectrogram", spectrum, drawSpectrum]];
  let view = views[0];
  const draw = () => {
    if (peaks && view[1].clientWidth > 0) {
      view[2]();
    }
  };
  const choose = (chosen) => {
    view = chosen;
    views.forEach((one, index) => {
      one[1].hidden = one !== chosen;
      one[1].style.display = one === chosen ? "" : "none";
      bar.children[index].setAttribute("aria-pressed", String(one === chosen));
    });
    readout.textContent = "";
    draw();
  };
  for (const one of views) {
    const button = el("button", "", one[0]);
    button.addEventListener("click", () => choose(one));
    bar.append(button);
  }
  choose(views[0]);
  // Decoded only to draw it; the element above plays it.
  new OfflineAudioContext(1, 1, 44100).decodeAudioData(data.slice().buffer).then((decoded) => {
    sound = decoded;
    const samples = sound.getChannelData(0);
    const count = 160;
    const step = Math.max(1, Math.floor(samples.length / count));
    peaks = Array.from({ length: count }, (_, index) => {
      let peak = 0;
      const end = Math.min(samples.length, (index + 1) * step);
      for (let i = index * step; i < end; i += 1) {
        peak = Math.max(peak, Math.abs(samples[i]));
      }
      return peak;
    });
    note.textContent = `${sound.duration.toFixed(2)} s · ${sound.numberOfChannels === 1 ? "mono" : `${sound.numberOfChannels} channels`}`;
    draw();
  }).catch(() => {
    bar.remove();
    wave.remove();
    spectrum.remove();
    note.textContent = "its samples could not be read, so it is not drawn";
  });
  for (const canvas of [wave, spectrum]) {
    canvas.addEventListener("click", (event) => {
      if (audio.duration) {
        audio.currentTime = (event.offsetX / canvas.clientWidth) * audio.duration;
        draw();
      }
    });
  }
  spectrum.addEventListener("pointermove", (event) => {
    if (bands) {
      const across = Math.max(0, Math.min(0.999, event.offsetX / spectrum.clientWidth));
      const up = Math.max(0, Math.min(0.999, 1 - event.offsetY / spectrum.clientHeight));
      const band = bands[Math.floor(across * bands.length)];
      const level = band[Math.floor(up * picture.height)];
      readout.textContent = `${(across * sound.duration).toFixed(2)} s · ${hertz(up * top)} · ${level.toFixed(0)} dB`;
    }
  });
  let frame = 0;
  const follow = () => {
    draw();
    frame = audio.paused ? 0 : requestAnimationFrame(follow);
  };
  audio.addEventListener("play", follow);
  audio.addEventListener("seeked", draw);
  const watcher = new ResizeObserver(draw);
  watcher.observe(figure);
  return () => {
    watcher.disconnect();
    cancelAnimationFrame(frame);
    audio.pause();
  };
}

function showPage(figure, media, data, note) {
  const frame = el("iframe");
  frame.title = media.title;
  // Scripts run, in an origin of their own: no parent, no storage, no network.
  frame.setAttribute("sandbox", "allow-scripts");
  const policy = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:";
  const measure = "<script>addEventListener('load',()=>{const tell=()=>parent.postMessage({fgxHeight:document.documentElement.scrollHeight},'*');tell();new ResizeObserver(tell).observe(document.body)})<" + "/script>";
  const source = new TextDecoder().decode(data);
  frame.srcdoc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}">${measure}${source}`;
  const resize = (event) => {
    if (event.source === frame.contentWindow && event.data && Number.isFinite(event.data.fgxHeight)) {
      frame.style.height = `${Math.min(800, Math.max(80, event.data.fgxHeight + 2))}px`;
    }
  };
  addEventListener("message", resize);
  note.textContent = "runs on its own, without the network";
  figure.append(frame);
  return () => removeEventListener("message", resize);
}

// ---------------------------------------------------------------- models

/**
 * A model as triangles: `{ positions, colors }`, nine numbers each per
 * triangle, with y up. STL has z up, by the custom of its tools.
 */
export function parseModel(mime, bytes) {
  const mesh = mime === "model/stl" ? parseStl(bytes) : mime === "model/obj" ? parseObj(bytes) : parseGlb(bytes);
  if (mesh.positions.length === 0) {
    throw new Error("it holds no triangles");
  }
  if (!mesh.positions.every(Number.isFinite)) {
    throw new Error("a corner is not a number");
  }
  return mesh;
}

const PLAIN = [0.45, 0.62, 0.88];

function paint(count, color) {
  return Array.from({ length: count }, (_, index) => color[index % 3]);
}

function parseStl(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const positions = [];
  const add = (x, y, z) => positions.push(x, z, -y);
  if (bytes.length >= 84 && bytes.length === 84 + 50 * view.getUint32(80, true)) {
    for (let at = 84; at < bytes.length; at += 50) {
      for (let corner = 0; corner < 3; corner += 1) {
        const from = at + 12 + corner * 12;
        add(view.getFloat32(from, true), view.getFloat32(from + 4, true), view.getFloat32(from + 8, true));
      }
    }
  } else {
    for (const match of new TextDecoder().decode(bytes).matchAll(/vertex\s+(\S+)\s+(\S+)\s+(\S+)/g)) {
      add(Number(match[1]), Number(match[2]), Number(match[3]));
    }
  }
  return { positions, colors: paint(positions.length, PLAIN) };
}

function parseObj(bytes) {
  const corners = [];
  const positions = [];
  for (const line of new TextDecoder().decode(bytes).split("\n")) {
    const [key, ...rest] = line.trim().split(/\s+/);
    if (key === "v") {
      corners.push(rest.slice(0, 3).map(Number));
    } else if (key === "f") {
      const face = rest.map((part) => {
        const index = parseInt(part, 10);
        const corner = corners[index < 0 ? corners.length + index : index - 1];
        if (!corner || corner.length < 3) {
          throw new Error(`a face names corner ${part}, which is not there`);
        }
        return corner;
      });
      for (let i = 1; i + 1 < face.length; i += 1) {
        positions.push(...face[0], ...face[i], ...face[i + 1]);
      }
    }
  }
  return { positions, colors: paint(positions.length, PLAIN) };
}

/** The triangles of a binary glTF: positions, indices, transforms, base colours. */
function parseGlb(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let gltf = null;
  let data = null;
  for (let at = 12; at + 8 <= bytes.length; ) {
    const length = view.getUint32(at, true);
    const type = view.getUint32(at + 4, true);
    if (type === 0x4e4f534a) {
      gltf = JSON.parse(new TextDecoder().decode(bytes.subarray(at + 8, at + 8 + length)));
    } else if (type === 0x004e4942) {
      data = at + 8;
    }
    at += 8 + length;
  }
  if (!gltf || data === null) {
    throw new Error("its parts are missing");
  }
  const readers = { 5121: ["getUint8", 1], 5123: ["getUint16", 2], 5125: ["getUint32", 4], 5126: ["getFloat32", 4] };
  const read = (index, width) => {
    const accessor = gltf.accessors[index];
    const part = gltf.bufferViews[accessor.bufferView];
    if (!readers[accessor.componentType] || !part || accessor.sparse) {
      throw new Error("it uses a glTF feature this viewer does not read");
    }
    const [method, size] = readers[accessor.componentType];
    const start = data + (part.byteOffset || 0) + (accessor.byteOffset || 0);
    const stride = part.byteStride || size * width;
    return Array.from({ length: accessor.count * width }, (_, i) =>
      view[method](start + Math.floor(i / width) * stride + (i % width) * size, true));
  };
  const positions = [];
  const colors = [];
  const visit = (index, parent) => {
    const node = gltf.nodes[index];
    const world = multiply(parent, node.matrix || compose(node));
    if (node.mesh !== undefined) {
      for (const part of gltf.meshes[node.mesh].primitives) {
        if (part.mode !== undefined && part.mode !== 4) {
          continue;
        }
        const points = read(part.attributes.POSITION, 3);
        const order = part.indices === undefined ? points.map((_, i) => i).slice(0, points.length / 3) : read(part.indices, 1);
        const material = part.material === undefined ? null : gltf.materials[part.material].pbrMetallicRoughness;
        const color = (material && material.baseColorFactor) || PLAIN;
        for (const corner of order) {
          positions.push(...apply(world, points[corner * 3], points[corner * 3 + 1], points[corner * 3 + 2]));
          colors.push(color[0], color[1], color[2]);
        }
      }
    }
    (node.children || []).forEach((child) => visit(child, world));
  };
  const scene = gltf.scenes[gltf.scene || 0];
  scene.nodes.forEach((index) => visit(index, IDENTITY));
  return { positions, colors };
}

// Matrices are 4 by 4, column by column, as WebGL and glTF keep them.
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

function multiply(a, b) {
  return Array.from({ length: 16 }, (_, i) => {
    const row = i % 4;
    const column = i - row;
    return a[row] * b[column] + a[row + 4] * b[column + 1] + a[row + 8] * b[column + 2] + a[row + 12] * b[column + 3];
  });
}

function apply(m, x, y, z) {
  return [0, 1, 2].map((row) => m[row] * x + m[row + 4] * y + m[row + 8] * z + m[row + 12]);
}

function compose({ translation: t = [0, 0, 0], rotation: q = [0, 0, 0, 1], scale: s = [1, 1, 1] }) {
  const [x, y, z, w] = q;
  return [
    (1 - 2 * (y * y + z * z)) * s[0], 2 * (x * y + z * w) * s[0], 2 * (x * z - y * w) * s[0], 0,
    2 * (x * y - z * w) * s[1], (1 - 2 * (x * x + z * z)) * s[1], 2 * (y * z + x * w) * s[1], 0,
    2 * (x * z + y * w) * s[2], 2 * (y * z - x * w) * s[2], (1 - 2 * (x * x + y * y)) * s[2], 0,
    t[0], t[1], t[2], 1
  ];
}

function flatNormals(positions) {
  const normals = [];
  for (let i = 0; i < positions.length; i += 9) {
    const [ax, ay, az, bx, by, bz, cx, cy, cz] = positions.slice(i, i + 9);
    const [ux, uy, uz, vx, vy, vz] = [bx - ax, by - ay, bz - az, cx - ax, cy - ay, cz - az];
    const n = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
    const length = Math.hypot(...n) || 1;
    for (let corner = 0; corner < 3; corner += 1) {
      normals.push(n[0] / length, n[1] / length, n[2] / length);
    }
  }
  return normals;
}

function showModel(figure, caption, media, data, note) {
  const mesh = parseModel(media.mime, data);
  const low = [Infinity, Infinity, Infinity];
  const high = [-Infinity, -Infinity, -Infinity];
  mesh.positions.forEach((value, i) => {
    low[i % 3] = Math.min(low[i % 3], value);
    high[i % 3] = Math.max(high[i % 3], value);
  });
  const middle = low.map((value, i) => (value + high[i]) / 2);
  const radius = Math.hypot(...low.map((value, i) => high[i] - value)) / 2 || 1;
  const size = low.map((value, i) => Number((high[i] - value).toPrecision(3)));
  note.textContent = `${mesh.positions.length / 9} triangles · ${size.join(" × ")}`;

  const canvas = el("canvas", "model");
  canvas.tabIndex = 0;
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", `${media.title}, a 3D model. Drag or use the arrow keys to turn it, plus and minus to zoom.`);
  canvas.title = "Drag to turn, + and − or Ctrl+wheel to zoom";
  figure.append(canvas);
  const gl = canvas.getContext("webgl", { antialias: true, preserveDrawingBuffer: true });
  if (!gl) {
    throw new Error("this window has no WebGL");
  }
  const program = gl.createProgram();
  const shader = (type, source) => {
    const part = gl.createShader(type);
    gl.shaderSource(part, source);
    gl.compileShader(part);
    gl.attachShader(program, part);
  };
  shader(gl.VERTEX_SHADER, `attribute vec3 p, n, c; uniform mat4 view, lens; varying vec3 normal, color;
void main() { normal = (view * vec4(n, 0.0)).xyz; color = c; gl_Position = lens * view * vec4(p, 1.0); }`);
  // Lit from both sides, since not every model winds its triangles one way.
  shader(gl.FRAGMENT_SHADER, `precision mediump float; varying vec3 normal, color;
void main() { vec3 n = normalize(normal); float key = abs(dot(n, normalize(vec3(0.35, 0.55, 0.75))));
gl_FragColor = vec4(color * (0.32 + 0.68 * key), 1.0); }`);
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    throw new Error("its shaders did not compile here");
  }
  gl.useProgram(program);
  const centred = mesh.positions.map((value, i) => (value - middle[i % 3]) / radius);
  for (const [name, values] of [["p", centred], ["n", flatNormals(centred)], ["c", mesh.colors]]) {
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(values), gl.STATIC_DRAW);
    const slot = gl.getAttribLocation(program, name);
    gl.enableVertexAttribArray(slot);
    gl.vertexAttribPointer(slot, 3, gl.FLOAT, false, 0, 0);
  }
  gl.enable(gl.DEPTH_TEST);
  const START = { turn: 0.6, tilt: 0.35, away: 3 };
  let look = { ...START };
  let spinning = 0;
  const draw = () => {
    const width = Math.max(1, Math.round(canvas.clientWidth * devicePixelRatio));
    const height = Math.max(1, Math.round(canvas.clientHeight * devicePixelRatio));
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    gl.viewport(0, 0, width, height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    const [st, ct, sx, cx] = [Math.sin(look.turn), Math.cos(look.turn), Math.sin(look.tilt), Math.cos(look.tilt)];
    const view = [ct, sx * st, -cx * st, 0, 0, cx, sx, 0, st, -sx * ct, cx * ct, 0, 0, 0, -look.away, 1];
    const near = 0.05;
    const far = 40;
    const lens = 1 / Math.tan(Math.PI / 8);
    const aspect = width / height;
    // A narrow canvas is fitted by its width, so the model stays whole.
    const fit = Math.min(1, aspect);
    gl.uniformMatrix4fv(gl.getUniformLocation(program, "view"), false, view);
    gl.uniformMatrix4fv(gl.getUniformLocation(program, "lens"), false,
      [(lens * fit) / aspect, 0, 0, 0, 0, lens * fit, 0, 0, 0, 0, (far + near) / (near - far), -1, 0, 0, (2 * far * near) / (near - far), 0]);
    gl.drawArrays(gl.TRIANGLES, 0, centred.length / 3);
  };
  const turn = (dx, dy) => {
    look.turn += dx;
    look.tilt = Math.max(-1.55, Math.min(1.55, look.tilt + dy));
    draw();
  };
  const zoom = (factor) => {
    look.away = Math.max(1.2, Math.min(20, look.away * factor));
    draw();
  };
  canvas.addEventListener("pointerdown", (event) => canvas.setPointerCapture(event.pointerId));
  canvas.addEventListener("pointermove", (event) => {
    if (event.buttons & 1) {
      turn(event.movementX * 0.01, event.movementY * 0.01);
    }
  });
  // The wheel alone still scrolls the notebook past the model.
  canvas.addEventListener("wheel", (event) => {
    if (event.ctrlKey || event.metaKey) {
      event.preventDefault();
      zoom(event.deltaY > 0 ? 1.1 : 0.9);
    }
  }, { passive: false });
  const keys = {
    ArrowLeft: () => turn(-0.12, 0), ArrowRight: () => turn(0.12, 0), ArrowUp: () => turn(0, -0.12), ArrowDown: () => turn(0, 0.12),
    "+": () => zoom(0.9), "=": () => zoom(0.9), "-": () => zoom(1.1)
  };
  canvas.addEventListener("keydown", (event) => {
    if (keys[event.key]) {
      event.preventDefault();
      event.stopPropagation();
      keys[event.key]();
    }
  });
  const spin = el("button", "", "Spin");
  spin.addEventListener("click", () => {
    if (spinning) {
      cancelAnimationFrame(spinning);
      spinning = 0;
      spin.textContent = "Spin";
      return;
    }
    spin.textContent = "Stop";
    const step = () => {
      turn(0.01, 0);
      spinning = requestAnimationFrame(step);
    };
    spinning = requestAnimationFrame(step);
  });
  const reset = el("button", "", "Reset view");
  reset.addEventListener("click", () => {
    look = { ...START };
    draw();
  });
  caption.append(spin, reset);
  const watcher = new ResizeObserver(draw);
  watcher.observe(canvas);
  return () => {
    watcher.disconnect();
    cancelAnimationFrame(spinning);
    // A page has few WebGL contexts to give; this one goes back at once.
    const lose = gl.getExtension("WEBGL_lose_context");
    if (lose) {
      lose.loseContext();
    }
  };
}

// ---------------------------------------------------------------- the board

/**
 * What each AI is doing on a question: `{ title, state, steps, step, rows,
 * questions }`, a row being `{ who, kind, last, part, state, tone, time,
 * tokens, model, preview }`. An agent's questions are answered here, and
 * `send(id, answers)` takes the answers to it.
 */
export function mountBoard(host, board, send) {
  host.replaceChildren();
  addStyle(host);
  const root = el("div", "fgx-board");
  const top = el("div", "top");
  top.append(el("b", "", board.title), el("span", "state", board.state));
  if (board.steps && board.steps.length > 0) {
    const steps = el("span", "steps");
    board.steps.forEach((step, index) => {
      steps.append(index > 0 ? " → " : "", el(index === board.step ? "b" : "span", "", step));
    });
    top.append(steps);
  }
  root.append(top);
  for (const asked of board.questions || []) {
    showQuestions(root, asked, (answers) => send && send(asked.id, answers));
  }
  showFlow(root, board);
  for (const row of board.rows) {
    const box = el("div", `row ${row.tone}`);
    const line = el("div", "line");
    const who = el("b", "", row.who);
    if (row.tone === "active") {
      who.prepend(el("span", "dot"));
    }
    line.append(who, el("span", "state", row.state), el("span", "nums", [row.model, row.tokens, row.time].filter(Boolean).join(" · ")));
    box.append(line);
    if (row.part) {
      box.append(el("div", "part", row.part));
    }
    if (row.preview) {
      const text = el("pre");
      text.append(el("span", "", row.preview));
      box.append(text);
    }
    root.append(box);
  }
  host.append(root);
}

// ---------------------------------------------------------------- hosts

/** VS Code's notebook renderer. */
export function activate(context) {
  const cleanup = new Map();
  // VS Code's windows show no PDF themselves; the extension carries pdf.js.
  // Its worker module, loaded here, runs in place, so none has to be started.
  const pdfjs = async () => {
    try {
      const [library, worker] = await Promise.all([import("./vendor/pdfjs/pdf.min.mjs"), import("./vendor/pdfjs/pdf.worker.min.mjs")]);
      globalThis.pdfjsWorker = worker;
      return library;
    } catch (error) {
      throw new Error("this copy of the extension was packaged without its PDF viewer");
    }
  };
  const clear = (id) => {
    if (cleanup.has(id)) {
      cleanup.get(id)();
      cleanup.delete(id);
    }
  };
  return {
    renderOutputItem(item, element) {
      clear(item.id);
      if (item.mime === MEDIA) {
        cleanup.set(item.id, mountMedia(element, item.json(), { pdfjs }));
      } else if (item.mime === FILE) {
        const all = item.data();
        const line = all.indexOf(10);
        const about = JSON.parse(new TextDecoder().decode(all.subarray(0, line)));
        cleanup.set(item.id, mountMedia(element, { ...about, data: all.slice(line + 1) }, { pdfjs }));
      } else if (item.mime === CHART) {
        element.replaceChildren();
        addStyle(element);
        const area = el("div");
        element.append(area);
        checkedChart(area, item.json());
      } else {
        mountBoard(element, item.json(), (id, answers) => context.postMessage && context.postMessage({ type: "forgentex.answer", id, answers }));
      }
    },
    disposeOutputItem(id) {
      for (const key of id === undefined ? [...cleanup.keys()] : [id]) {
        clear(key);
      }
    }
  };
}

/** A rendered page: each `[data-fgx-media]` holds its display as JSON. */
export function mountAll() {
  for (const host of document.querySelectorAll("[data-fgx-media]")) {
    mountMedia(host, JSON.parse(host.querySelector("script").textContent));
  }
}
