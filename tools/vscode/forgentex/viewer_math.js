// LaTeX for the notebook viewer: math as MathML, which browsers set
// themselves, and the everyday structure of a document around it. It reads
// the common commands, not all of TeX; one it does not know is shown as it
// was written, marked, rather than dropped.

const MATHML = "http://www.w3.org/1998/Math/MathML";

const SYMBOLS = {
  alpha: "α", beta: "β", gamma: "γ", delta: "δ", epsilon: "ϵ", varepsilon: "ε", zeta: "ζ", eta: "η", theta: "θ", vartheta: "ϑ",
  iota: "ι", kappa: "κ", lambda: "λ", mu: "μ", nu: "ν", xi: "ξ", pi: "π", varpi: "ϖ", rho: "ρ", varrho: "ϱ", sigma: "σ", varsigma: "ς",
  tau: "τ", upsilon: "υ", phi: "ϕ", varphi: "φ", chi: "χ", psi: "ψ", omega: "ω", Gamma: "Γ", Delta: "Δ", Theta: "Θ", Lambda: "Λ",
  Xi: "Ξ", Pi: "Π", Sigma: "Σ", Upsilon: "Υ", Phi: "Φ", Psi: "Ψ", Omega: "Ω", infty: "∞", partial: "∂", nabla: "∇", hbar: "ℏ", ell: "ℓ",
  Re: "ℜ", Im: "ℑ", aleph: "ℵ", emptyset: "∅", varnothing: "∅", angle: "∠", degree: "°", ldots: "…", dots: "…", top: "⊤", bot: "⊥",
  square: "□", triangle: "△", star: "⋆", prime: "′"
};
const OPERATORS = {
  cdot: "⋅", times: "×", div: "÷", pm: "±", mp: "∓", ast: "∗", circ: "∘", bullet: "•", oplus: "⊕", otimes: "⊗", odot: "⊙", wedge: "∧",
  vee: "∨", land: "∧", lor: "∨", neg: "¬", lnot: "¬", cap: "∩", cup: "∪", setminus: "∖", le: "≤", leq: "≤", ge: "≥", geq: "≥", ne: "≠",
  neq: "≠", equiv: "≡", approx: "≈", sim: "∼", simeq: "≃", cong: "≅", propto: "∝", ll: "≪", gg: "≫", prec: "≺", succ: "≻", in: "∈",
  notin: "∉", ni: "∋", subset: "⊂", subseteq: "⊆", supset: "⊃", supseteq: "⊇", forall: "∀", exists: "∃", nexists: "∄", to: "→",
  rightarrow: "→", leftarrow: "←", gets: "←", leftrightarrow: "↔", Rightarrow: "⇒", Leftarrow: "⇐", Leftrightarrow: "⇔", implies: "⟹",
  iff: "⟺", mapsto: "↦", uparrow: "↑", downarrow: "↓", longrightarrow: "⟶", perp: "⊥", parallel: "∥", mid: "∣", vdash: "⊢", models: "⊨",
  cdots: "⋯", vdots: "⋮", ddots: "⋱", colon: ":", langle: "⟨", rangle: "⟩", lfloor: "⌊", rfloor: "⌋", lceil: "⌈", rceil: "⌉", lvert: "|",
  rvert: "|", lVert: "‖", rVert: "‖", Vert: "‖", vert: "|", "{": "{", "}": "}", "|": "‖", backslash: "\\"
};
const LARGE = {
  sum: "∑", prod: "∏", coprod: "∐", bigcup: "⋃", bigcap: "⋂", bigoplus: "⨁", bigotimes: "⨂", bigvee: "⋁", bigwedge: "⋀",
  int: "∫", iint: "∬", iiint: "∭", oint: "∮"
};
const NAMES = "sin cos tan cot sec csc arcsin arccos arctan sinh cosh tanh exp log ln lg det dim ker deg gcd hom arg Pr".split(" ");
const LIMIT_NAMES = "lim limsup liminf max min sup inf argmax argmin".split(" ");
const ACCENTS = { hat: "^", widehat: "^", bar: "¯", overline: "¯", vec: "→", dot: "˙", ddot: "¨", tilde: "~", widetilde: "~", check: "ˇ", breve: "˘", overrightarrow: "→", overbrace: "⏞" };
const UNDER = { underline: "_", underbrace: "⏟" };
const SPACES = { ",": 0.167, ":": 0.222, ">": 0.222, ";": 0.278, "!": -0.167, " ": 0.25, quad: 1, qquad: 2, enspace: 0.5, thinspace: 0.167 };
const FENCES = { matrix: ["", ""], pmatrix: ["(", ")"], bmatrix: ["[", "]"], Bmatrix: ["{", "}"], vmatrix: ["|", "|"], Vmatrix: ["‖", "‖"], smallmatrix: ["", ""], cases: ["{", ""], array: ["", ""] };
const ALIGNED = ["aligned", "align", "align*", "split", "gathered", "gather", "gather*", "equation", "equation*", "multline", "multline*", "eqnarray", "eqnarray*", "displaymath"];
const DOUBLE_STRUCK = { C: "ℂ", H: "ℍ", N: "ℕ", P: "ℙ", Q: "ℚ", R: "ℝ", Z: "ℤ" };
const SCRIPT = { B: "ℬ", E: "ℰ", F: "ℱ", H: "ℋ", I: "ℐ", L: "ℒ", M: "ℳ", R: "ℛ", e: "ℯ", g: "ℊ", o: "ℴ" };

function m(tag, content, attributes = {}) {
  const node = document.createElementNS(MATHML, tag);
  for (const [name, value] of Object.entries(attributes)) {
    node.setAttribute(name, value);
  }
  if (typeof content === "string") {
    node.textContent = content;
  } else if (content) {
    node.append(...content);
  }
  return node;
}

function row(nodes) {
  return nodes.length === 1 ? nodes[0] : m("mrow", nodes);
}

/** A letter in another alphabet of Unicode's mathematical ones. */
function styled(text, style) {
  return Array.from(text, (letter) => {
    const upper = /[A-Z]/.test(letter);
    const lower = /[a-z]/.test(letter);
    const digit = /[0-9]/.test(letter);
    const offset = upper ? letter.charCodeAt(0) - 65 : lower ? letter.charCodeAt(0) - 97 + 26 : 0;
    if (style === "bold" && (upper || lower)) {
      return String.fromCodePoint(0x1d400 + offset);
    }
    if (style === "bold" && digit) {
      return String.fromCodePoint(0x1d7ce + Number(letter));
    }
    if (style === "double" && (upper || lower)) {
      return DOUBLE_STRUCK[letter] || String.fromCodePoint(0x1d538 + offset);
    }
    if (style === "script" && (upper || lower)) {
      return SCRIPT[letter] || String.fromCodePoint(0x1d49c + offset);
    }
    return letter;
  }).join("");
}

const STYLES = { mathbf: "bold", boldsymbol: "bold", bm: "bold", mathbb: "double", mathcal: "script", mathscr: "script" };
const UPRIGHT = ["mathrm", "mathit", "mathsf", "mathtt", "operatorname", "operatorname*", "text", "textrm", "textit", "textbf", "mbox"];

/** The tokens of a formula: `\name`, `\,`, or one character. */
function tokenize(source) {
  return source.replace(/(^|[^\\])%.*$/gm, "$1").match(/\\[a-zA-Z]+\*?|\\[\s\S]|\s+|[\s\S]/gu) || [];
}

class Formula {
  constructor(source) {
    this.tokens = tokenize(source);
    this.at = 0;
  }

  skipSpace() {
    while (this.at < this.tokens.length && /^\s+$/.test(this.tokens[this.at])) {
      this.at += 1;
    }
  }

  peek() {
    this.skipSpace();
    return this.tokens[this.at];
  }

  next() {
    this.skipSpace();
    return this.tokens[this.at++];
  }

  /** The raw text of the next `{...}`, as `\text` and `\begin` take it. */
  rawGroup() {
    if (this.peek() !== "{") {
      return this.next() || "";
    }
    this.next();
    let depth = 1;
    let text = "";
    while (this.at < this.tokens.length) {
      const token = this.tokens[this.at++];
      depth += token === "{" ? 1 : token === "}" ? -1 : 0;
      if (depth === 0) {
        break;
      }
      text += token;
    }
    return text;
  }

  /** An argument: a `{...}` group, or the one thing that comes next. */
  argument() {
    if (this.peek() === "{") {
      this.next();
      return row(this.until((token) => token === "}", true));
    }
    return this.atom() || m("mrow", []);
  }

  /** Atoms with their scripts up to a token `ends` accepts, taking it if `eat`. */
  until(ends, eat) {
    const nodes = [];
    while (this.peek() !== undefined && !ends(this.peek())) {
      const before = this.at;
      const node = this.scripted();
      if (node) {
        nodes.push(node);
      } else if (this.at === before) {
        this.at += 1;
      }
    }
    if (eat) {
      this.next();
    }
    return nodes;
  }

  /** An atom with its scripts, and the space a function's name wants after it. */
  scripted() {
    const node = this.withScripts();
    return node && node.fgxFunction && !["(", "[", "\\left", "^", "_", undefined].includes(this.peek())
      ? m("mrow", [node, m("mspace", "", { width: "0.167em" })])
      : node;
  }

  withScripts() {
    const base = ["^", "_"].includes(this.peek()) ? m("mrow", []) : this.atom();
    if (!base) {
      return null;
    }
    let under = null;
    let over = null;
    for (;;) {
      const token = this.peek();
      if (token === "_") {
        this.next();
        under = this.argument();
      } else if (token === "^") {
        this.next();
        over = this.argument();
      } else if (token === "'") {
        let primes = "";
        while (this.peek() === "'") {
          this.next();
          primes += "′";
        }
        over = over ? row([m("mo", primes), over]) : m("mo", primes);
      } else {
        break;
      }
    }
    const limits = base.fgxLimits;
    let node = base;
    if (under && over) {
      node = m(limits ? "munderover" : "msubsup", [base, under, over]);
    } else if (under) {
      node = m(limits ? "munder" : "msub", [base, under]);
    } else if (over) {
      node = m(limits ? "mover" : "msup", [base, over]);
    }
    node.fgxFunction = base.fgxFunction;
    return node;
  }

  delimiter() {
    const token = this.next() || ".";
    return token === "." ? "" : token.startsWith("\\") ? OPERATORS[token.slice(1)] || token.slice(1) : token;
  }

  atom() {
    const token = this.next();
    if (token === undefined || token === "}" || token === "&") {
      return null;
    }
    if (token === "{") {
      return row(this.until((end) => end === "}", true));
    }
    if (/^[0-9]$/.test(token)) {
      let number = token;
      while (/^[0-9.]$/.test(this.tokens[this.at] || "")) {
        number += this.tokens[this.at++];
      }
      return m("mn", number);
    }
    if (/^\p{L}$/u.test(token)) {
      return m("mi", token);
    }
    if (!token.startsWith("\\")) {
      return m("mo", { "-": "−", "*": "∗" }[token] || token, token === "|" ? { stretchy: "false", lspace: "0", rspace: "0" } : "([{)]}".includes(token) ? { stretchy: "false" } : {});
    }
    return this.command(token.slice(1));
  }

  command(name) {
    if (Object.hasOwn(SPACES, name)) {
      return m("mspace", "", { width: `${SPACES[name]}em` });
    }
    if (Object.hasOwn(SYMBOLS, name)) {
      return m("mi", SYMBOLS[name]);
    }
    if (Object.hasOwn(OPERATORS, name)) {
      return m("mo", OPERATORS[name], { stretchy: "false" });
    }
    if (Object.hasOwn(LARGE, name)) {
      const node = m("mo", LARGE[name], { largeop: "true" });
      node.fgxLimits = !name.includes("int");
      return node;
    }
    if (NAMES.includes(name) || LIMIT_NAMES.includes(name)) {
      const node = m("mi", name, { mathvariant: "normal" });
      node.fgxLimits = LIMIT_NAMES.includes(name);
      node.fgxFunction = true;
      return node;
    }
    if (Object.hasOwn(ACCENTS, name)) {
      const node = m("mover", [this.argument(), m("mo", ACCENTS[name], { stretchy: String(/over|wide/.test(name)) })], { accent: "true" });
      node.fgxLimits = name === "overbrace";
      return node;
    }
    if (Object.hasOwn(UNDER, name)) {
      const node = m("munder", [this.argument(), m("mo", UNDER[name], { stretchy: "true" })]);
      node.fgxLimits = name === "underbrace";
      return node;
    }
    if (Object.hasOwn(STYLES, name)) {
      return m("mi", styled(this.rawGroup(), STYLES[name]), { mathvariant: "normal" });
    }
    if (UPRIGHT.includes(name)) {
      const node = /^operatorname/.test(name) ? m("mi", this.rawGroup(), { mathvariant: "normal" }) : m("mtext", this.rawGroup().replace(/^ | $/g, "\u00a0"));
      node.fgxLimits = name === "operatorname*";
      return node;
    }
    switch (name) {
      case "frac":
      case "dfrac":
      case "tfrac":
      case "cfrac":
        return m("mfrac", [this.argument(), this.argument()]);
      case "binom":
        return row([m("mo", "("), m("mfrac", [this.argument(), this.argument()], { linethickness: "0" }), m("mo", ")")]);
      case "sqrt": {
        if (this.peek() === "[") {
          this.next();
          const degree = row(this.until((token) => token === "]", true));
          return m("mroot", [this.argument(), degree]);
        }
        return m("msqrt", [this.argument()]);
      }
      case "overset":
      case "stackrel": {
        const over = this.argument();
        return m("mover", [this.argument(), over]);
      }
      case "underset": {
        const under = this.argument();
        return m("munder", [this.argument(), under]);
      }
      case "left": {
        const open = this.delimiter();
        const inside = this.until((token) => token === "\\right", true);
        return m("mrow", [m("mo", open, { stretchy: "true", form: "prefix" }), ...inside, m("mo", this.delimiter(), { stretchy: "true", form: "postfix" })]);
      }
      case "middle":
        return m("mo", this.delimiter(), { stretchy: "true" });
      case "begin":
        return this.environment(this.rawGroup());
      case "boxed":
        return m("mrow", [this.argument()], { style: "border: 1px solid; padding: 0.2em 0.4em" });
      case "not":
        return m("mo", `${{ "=": "=", "\\in": "∈" }[this.peek()] ? { "=": "=", "\\in": "∈" }[this.next()] : ""}\u0338`);
      case "tag":
      case "label":
        return name === "tag" ? m("mtext", `\u2003(${this.rawGroup()})`) : (this.rawGroup(), null);
      case "displaystyle":
      case "textstyle":
      case "limits":
      case "nolimits":
      case "nonumber":
      case "notag":
      case "big": case "Big": case "bigg": case "Bigg": case "bigl": case "bigr": case "Bigl": case "Bigr":
        return null;
      case "\\":
        return m("mspace", "", { linebreak: "newline" });
      case "$": case "%": case "#": case "&": case "_":
        return m("mo", name);
      default:
        return m("mtext", `\\${name}`, { class: "unknown", title: "This viewer does not know this command" });
    }
  }

  environment(name) {
    if (name === "array") {
      this.rawGroup();
    }
    const rows = [[]];
    let cell = [];
    for (;;) {
      const token = this.peek();
      if (token === undefined) {
        break;
      }
      if (token === "\\end") {
        this.next();
        this.rawGroup();
        break;
      }
      if (token === "&") {
        this.next();
        rows[rows.length - 1].push(cell);
        cell = [];
      } else if (token === "\\\\") {
        this.next();
        if (this.peek() === "[") {
          this.until((end) => end === "]", true);
        }
        rows[rows.length - 1].push(cell);
        cell = [];
        rows.push([]);
      } else if (token === "\\hline") {
        this.next();
      } else {
        const before = this.at;
        const node = this.scripted();
        if (node) {
          cell.push(node);
        } else if (this.at === before) {
          this.at += 1;
        }
      }
    }
    if (cell.length > 0 || rows[rows.length - 1].length > 0) {
      rows[rows.length - 1].push(cell);
    } else if (rows.length > 1) {
      rows.pop();
    }
    const aligned = ALIGNED.includes(name);
    const table = m("mtable", rows.map((cells) =>
      m("mtr", cells.map((nodes, index) => m("mtd", nodes, {
        style: `text-align: ${aligned ? (cells.length > 1 ? (index % 2 === 0 ? "right" : "left") : "center") : name === "cases" ? "left" : "center"}; padding: 0.25em ${aligned ? "0.1em" : "0.5em"}`
      })))), aligned ? { displaystyle: "true" } : {});
    const [open, close] = FENCES[name] || ["", ""];
    return open || close
      ? m("mrow", [m("mo", open, { stretchy: "true", form: "prefix" }), table, m("mo", close, { stretchy: "true", form: "postfix" })])
      : table;
  }
}

/** A formula as a `<math>` element. */
export function mathNode(source, display) {
  const formula = new Formula(source);
  return m("math", [m("mrow", formula.until(() => false, false))], display ? { display: "block" } : {});
}

// ---------------------------------------------------------------- documents

const INLINE = /\$\$([\s\S]+?)\$\$|\$((?:\\.|[^$\\])+)\$|\\\(([\s\S]+?)\\\)|\\(textbf|textit|emph|texttt|underline|href|url|footnote)\{|\\(?:cite|ref|eqref|label)\{([^}]*)\}|\\([%$#&_{}])|\\\\(?:\[[^\]]*\])?|~|---?|``|''/;

function closing(text, from) {
  let depth = 1;
  for (let i = from; i < text.length; i += 1) {
    depth += text[i] === "\\" ? ((i += 1), 0) : text[i] === "{" ? 1 : text[i] === "}" ? -1 : 0;
    if (depth === 0) {
      return i;
    }
  }
  return text.length;
}

function prose(host, text) {
  let rest = text;
  for (;;) {
    const found = INLINE.exec(rest);
    if (!found) {
      break;
    }
    host.append(rest.slice(0, found.index));
    let end = found.index + found[0].length;
    const formula = found[1] || found[2] || found[3];
    if (formula) {
      host.append(mathNode(formula, Boolean(found[1])));
    } else if (found[4]) {
      const close = closing(rest, end);
      let inside = rest.slice(end, close);
      end = close + 1;
      if (found[4] === "href" && rest[end] === "{") {
        const label = closing(rest, end + 1);
        inside = rest.slice(end + 1, label);
        end = label + 1;
      }
      const tag = { textbf: "strong", textit: "em", emph: "em", texttt: "code", underline: "u", url: "code", footnote: "small" }[found[4]] || "span";
      const node = document.createElement(tag);
      prose(node, found[4] === "footnote" ? ` (${inside})` : inside);
      host.append(node);
    } else if (found[5] !== undefined) {
      host.append(found[0].startsWith("\\label") ? "" : `[${found[5]}]`);
    } else if (found[6]) {
      host.append(found[6]);
    } else if (found[0].startsWith("\\\\")) {
      host.append(document.createElement("br"));
    } else {
      host.append({ "~": "\u00a0", "--": "–", "---": "—", "``": "“", "''": "”" }[found[0]]);
    }
    rest = rest.slice(end);
  }
  host.append(rest);
}

const BLOCK = /\\\[([\s\S]+?)\\\]|\\begin\{(equation\*?|align\*?|gather\*?|multline\*?|eqnarray\*?|displaymath)\}([\s\S]+?)\\end\{\2\}|\\begin\{(itemize|enumerate|verbatim|quote|center|abstract|figure|table|theorem|proof|lemma|definition)\}(?:\[[^\]]*\])?([\s\S]*?)\\end\{\4\}|\\(part|chapter|section|subsection|subsubsection|paragraph)\*?\{/;

function blocks(host, text) {
  const paragraphs = (part) => {
    for (const paragraph of part.split(/\n\s*\n/)) {
      if (paragraph.trim()) {
        const node = document.createElement("p");
        prose(node, paragraph.trim());
        host.append(node);
      }
    }
  };
  let rest = text;
  for (;;) {
    const found = BLOCK.exec(rest);
    if (!found) {
      break;
    }
    paragraphs(rest.slice(0, found.index));
    let end = found.index + found[0].length;
    if (found[1]) {
      host.append(mathNode(found[1], true));
    } else if (found[2]) {
      host.append(mathNode(`\\begin{${found[2]}}${found[3]}\\end{${found[2]}}`, true));
    } else if (found[4] === "itemize" || found[4] === "enumerate") {
      const list = document.createElement(found[4] === "itemize" ? "ul" : "ol");
      for (const entry of found[5].split(/\\item\b(?:\[[^\]]*\])?/).slice(1)) {
        const item = document.createElement("li");
        prose(item, entry.trim());
        list.append(item);
      }
      host.append(list);
    } else if (found[4] === "verbatim") {
      const node = document.createElement("pre");
      node.textContent = found[5].replace(/^\n/, "");
      host.append(node);
    } else if (found[4]) {
      const node = document.createElement(found[4] === "quote" ? "blockquote" : "div");
      if (/theorem|proof|lemma|definition|abstract/.test(found[4])) {
        const title = document.createElement("strong");
        title.textContent = `${found[4][0].toUpperCase()}${found[4].slice(1)}. `;
        node.append(title);
      }
      blocks(node, found[5]);
      host.append(node);
    } else {
      const close = closing(rest, end);
      const level = { part: 2, chapter: 2, section: 3, subsection: 4 }[found[6]] || 5;
      const node = document.createElement(`h${level}`);
      prose(node, rest.slice(end, close));
      host.append(node);
      end = close + 1;
    }
    rest = rest.slice(end);
  }
  paragraphs(rest);
}

/**
 * LaTeX source shown in `host`: a document or marked-up prose with its
 * structure, or a bare formula set on its own line.
 */
export function showLatex(host, source) {
  const text = source.replace(/\r\n?/g, "\n");
  const isDocument = /\\begin\{document\}|\\(?:sub)*section\*?\{|\\item\b|\$|\\\(|\\\[/.test(text) || /\n\s*\n/.test(text.trim());
  if (!isDocument) {
    host.append(mathNode(text.trim(), true));
    return;
  }
  const clean = text.replace(/(^|[^\\])%.*$/gm, "$1");
  const group = (name) => {
    const at = clean.indexOf(`\\${name}{`);
    return at < 0 ? "" : clean.slice(at + name.length + 2, closing(clean, at + name.length + 2));
  };
  const inside = /\\begin\{document\}([\s\S]*?)(?:\\end\{document\}|$)/.exec(clean);
  for (const [tag, name] of [["h2", "title"], ["p", "author"]]) {
    if (group(name)) {
      const node = document.createElement(tag);
      prose(node, group(name));
      host.append(node);
    }
  }
  const body = (inside ? inside[1] : clean).replace(/\\(?:maketitle|tableofcontents|newpage|clearpage|centering|noindent|bigskip|medskip|smallskip)\b/g, "");
  blocks(host, body);
}
