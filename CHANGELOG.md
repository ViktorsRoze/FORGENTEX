# Changelog

Public releases of Forgentex. The repository's internal `v1`, `v2`, and `v3`
labels are development tracks, not versions; the per-slice ledger lives in
[docs/v3_progress.md](docs/v3_progress.md).

## 0.1.0 — unreleased

The first coherent public release: a bounded, documented, interpreter-first
language and toolchain, with every promise it makes machine-checked by
`fgx release-check --target public-0.1`.

**Requires a recorded release run before tagging.** The distribution gate closes
when [docs/public_0_1_release_proof.md](docs/public_0_1_release_proof.md)
records a green `release-artifacts` run; until then `--strict` fails by design.

### The language

- One canonical AST with two syntaxes: readable `.fgx` and dense `.fgai`, which
  round-trip byte for byte and describe the same program.
- Functions, records, enums, pattern matching, control flow, generics, traits,
  function values, and non-capturing closures, executable through the
  interpreter, which is the reference semantics for 0.1.
- List literals, `[a, b, c]`, typed by their context, and `for x in xs:` loops
  over a `Vec[T]`, a fixed `[T; N]`, or a `&[T]`. The C and Zig backends refuse
  both with a named blocker rather than lower them with a different meaning, so
  native code still builds lists with `vec_new` and walks them by index.
- Method calls: `xs.push(x)` is the call `push(xs, x)`, so built-ins and
  functions chain left to right, `origin.shifted(10).manhattan()`, and a name
  nothing else answers to calls the trait method it names:
  `model.generate(prompt)` dispatches to the receiver's implementation.
- `@copy` structs, copied where they are used rather than moved, for records
  of plain data; `clone(value)` copies anything else. A struct still moves by
  default. See [the ownership model](docs/ownership_model.md).
- List functions that take a function — map, filter, any, all, find, fold —
  typed by the function they are given, so
  `scores.filter(|s: i64| s > limit).map(double)` is a `Vec[i64]`; each
  performs its function's effects.
- Methods on built-in types, `line.split(",")` and `scores.set(name, 3)`, and
  the everyday text built-ins: trim, prefix and suffix tests, replace, case,
  joining, and parsing numbers into an `Option`, with `ok_or` to turn a
  missing value into a reason `?` returns. See
  [docs/builtins.md](docs/builtins.md).
- Conditional expressions, `-1 if n < 0 else 1`, evaluating only the chosen
  branch. The C backend lowers them to `?:` and is checked against the
  interpreter by compiling and running both.
- The `?` operator: `digit(text)?` is the payload of an `Ok` or a `Some`, or
  returns the `Err` or `None` as it is from the enclosing function. Native
  backends refuse it with a named blocker for now.
- Argument labels, `Size(width: 4, height: 3)`, checked against the parameter
  or field at their position and never used to reorder.
- Format strings, `f"{name}: {count} items"`, show integers, floats, bools,
  and strings; a plain string keeps its braces as text. Native backends refuse
  them with a named blocker for now.
- Ownership and borrowing checked by a CFG dataflow borrow checker with
  interprocedural lifetime contracts, backed by a conformance suite that
  compares the production checker against an independent reference model.
- Effects and capabilities declared in source, checked before anything runs.
- Integer semantics specified per width and per operation. Overflow, division
  by zero, `MIN / -1`, and out-of-range shifts trap, at the declared width, in
  both the interpreter and the generated C.
- `@exact` is transitive: an exact function cannot reach floating point through
  any call path.

- A program is a file with a `main`: `fgx run <file> -- <arguments>` calls it
  with typed arguments, connected to standard input, output, and error, and
  exits with the status it returns. `print`, `println`, `eprint`, `eprintln`,
  `read_line`, and `read_input` are built-ins carrying the `io.write` and
  `io.read` effects. See [docs/programs.md](docs/programs.md).
- A value is stored in any place: `point.x = 1`, `grid[row][col] = v`,
  `bag.items[0].name = n`, and `bag.items.push(x)`. Field assignment used to
  check and then trap. Nothing is stored through a shared borrow, at any depth.
- Compound assignment, `x += 1` and the other nine operators, evaluates its
  place once and is checked at the place's width.
- `&&` and `||` stop at their left operand when it settles the answer; they
  used to evaluate both, so `i < xs.len && xs[i] > 0` indexed out of bounds.
- `+` joins two strings and `<`, `>`, `<=`, `>=` order them; `^` is xor;
  integer literals may be `0x`, `0b`, or `0o` with `_` separators, floats may
  have an exponent, and a string names any character as `\u{…}`.
- `None` is written without parentheses, and `Some`, `None`, `Ok`, and `Err`
  are typed by what they hold: `return Ok("text")` from a function returning
  `Result[i64, str]` is now an error, where it used to check.
- An everyday library of about seventy built-ins, each callable as a method:
  numbers (`abs`, `min`, `max`, `clamp`, `sqrt`, `pow`, `floor`, `ceil`,
  `round`, `n.pow(2)`, `x.to_str()`), text (`chars`, `lines`, `repeat`,
  `reverse`, `pad_left`, `count`, …), lists (`sort`, `sort_by`, `reverse`,
  `insert`, `remove`, `extend`, `concat`, `sorted`, `first`, `last`, `get`,
  `index_of`, `sum`, `min`, `max`, `count`, `to_vec`, `range`, `vec_of`),
  maps (`keys`, `values`, `get_or`, `clear`), `Option` and `Result`
  (`unwrap`, `expect`, `map`, `map_err`, `ok`), and `assert` and `panic`.
  See [docs/builtins.md](docs/builtins.md).
- A built-in that changes its receiver changes the place it was called on,
  including a field or an element (`bag.items.sort()`, `record.counts.set(k,
  v)`, which used to change a copy), and the checker refuses one called on a
  temporary or on a list lent for reading. `push` onto something that is not
  a `Vec` is now a checker error rather than a trap.
- An unknown name says what was meant: `push` for `append`, `.len` for
  `length()`, `to_upper` for `upper`, and otherwise the nearest name the call
  could have reached.
- `match` takes apart an `Option` (`case Some(x):`, `case None:`), a `Result`
  (`case Ok(v):`, `case Err(e):`), a bool, and integers and strings by literal,
  as well as a program's enums, each with its own rule for covering every
  case.
- A format string lays out each value: `{price:.2}`, `{count:5}`, `{id:05}`,
  `{name:<12}`, `{mask:x}`, in the spec syntax Rust and Python share, checked
  against the value's type (`format_spec_type`).
- `for i, x in xs:` binds each element's position, and `for name, age in
  ages:` walks a map's keys and values in the order the keys were first set.
  A map is walked only with both names (`for_each_map_one_name`).
- A range loop names its counter's integer type, `for i: i64 in 1 .. n:`, and
  its bounds take that type; it counts in `usize` otherwise. A mismatch
  between two integer types writes the checked conversion in its message,
  `i64(n)`, and `enumerate`, `items`, and `zip` name the loops that do their
  work.
- A range loop's `.fgai` form parses back when its start has a space in it,
  `FOR i (a + 1) n {`; it used to fail to parse.
- The VS Code extension knows the language as it is now: format strings and
  their layouts, text blocks, consts, `if let`, the new loops, and `ELIDE`
  are highlighted, with snippets for each, and it installs from a `.vsix`
  built by `tools/vscode/package_vsix.py`. Formatting no longer deletes
  comments: `fgx fmt --keep-comments` refuses a file that has some, and the
  extension leaves the document as it is and says why. `examples/tour/tour.fgx`
  is a demo of the everyday features in one program.
  The extension carries the Forgentex logo as its icon and is published as
  `forgentex`. A capsule's `code:` block is highlighted in its own language.
- A notebook runs its foreign capsules with `fgx notebook run --live` (and
  `notebook render --live`), with the grants `fgx run --live` takes; in VS
  Code, the setting `forgentex.notebookLive`. `examples/notebooks/polyglot.fgx`
  calls a Python and a TypeScript capsule from its cells.
- A Forgentex notebook in VS Code switches every cell between the human view
  (`.fgx`) and the agent view (`.fgai`) from its toolbar; the file stays
  `.fgx`, and an unchanged cell writes back exactly as it was. Notebook cells
  are no longer checked or formatted alone, where a cell that used another
  cell's definitions would have been reported wrong.
- Coding agents write notebook cells in VS Code. **Generate** on a notebook's
  toolbar asks Claude Code, Codex, or both at once, through the programs
  their VS Code extensions carry, run with no tools and a read-only sandbox.
  Each answer is checked with `fgx check` against the notebook, goes back to
  its agent once with the diagnostics if it does not check, and is inserted
  as a new cell tagged with the agent's name. Google Antigravity, which has
  no such program, gets the request in a new conversation in its own panel.
  The **Agents** view shows each run under its agent, with its status and
  time; a run can be stopped and opened.
- Every notebook cell names its language on its status bar, with an icon:
  🐍 Python, 🔷 TypeScript, 🦀 Rust, ⚙️ C++, and the rest, with the version
  its capsule asks for. **Open as Notebook** and **Open as Text** switch a
  `.fgx` file between the two editors from the title bar, the notebook's
  toolbar, and the status bar. A cell after one that stopped the run names
  that cell and why, instead of showing nothing. `polyglot.fgx` opens with a
  hello from Python, TypeScript, Rust, and C++.
- With Code Spell Checker installed, the extension registers Forgentex's
  spelling with it: the language's keywords, built-ins, and runtime names
  are words, and a capsule's foreign code is not checked, so a polyglot
  file is not covered in false misspellings. The repository's `cspell.json`
  applies the same rules to the `cspell` command; every example checks
  clean in both syntaxes.
- The VS Code extension is ready to publish as a preview: its README is for
  its users, starting with how to install `fgx`, its manifest names the
  repository and both licenses, and `tools/vscode/package_marketplace.py`
  builds the package for the VS Code Marketplace and Open VSX.
- Opt-in elision: a file that declares `@elide(let_types)` at its top may
  write `let n = norm(p)` when the initializer's type is concrete, and the
  parser puts the type back, so every pass and the canonical form see the
  explicit program. `fgx fmt` keeps a file's declared style, `--explicit`
  writes everything, and `--elide let_types` converts a file. It pays from
  two such `let`s in a file; see docs/design_charter.md for the measurement.
- `examples/programs/stock_report.fgx`: a program that uses this release's
  everyday features together, run by the CLI tests.
- `if let Some(x) = opt:`, with an optional `else:`, takes one case of a
  value apart; it is the match of that pattern and `case _:`.
- A program's generic functions may be bound by `Show`, `Ord`, and `Num`,
  the closed bounds the built-ins use, so `fn largest[T: Ord](xs: Vec[T]) -> T`
  compares its elements and `fn total[T: Num](xs: Vec[T]) -> T` adds them.
- Top-level consts, `const LIMIT: i64 = 10` (`CONST LIMIT i64 = 10` in
  `.fgai`): a written scalar or text type, a value known before the program
  runs, read by name in any function, and a name nothing else takes. Native
  code reads each as its value.
- Text blocks: a string of several lines written as its lines, between a
  `"""` that ends a line and one that starts a line, indented with the code.
- `to_json(value)` writes any value as compact JSON: a struct as an object
  with its fields in declared order, lists, maps with text keys, `Option`,
  `Result`, and enums each with one form. It reads its value, so a struct
  stays usable after it.
- Map literals, `{"ada": 36, "bob": 41}`, shorthand for the new built-in
  `map_of(keys, values)`, which is their canonical form.
- A bracket left open goes on in the lines indented deeper, so a long list,
  map, or call is written one entry per line; a call takes a trailing comma.
- The clock, the environment, and random numbers: `time_now_ms`,
  `time_monotonic_ns`, `env_get`, `random_int`, `random_float`, and
  `random_seed`, with the effects `clock.read`, `env.read`, and `random`. A
  plain run stays deterministic: its clock counts from 0, its generator starts
  at seed 0 (or `--seed N`), and it reads no environment variable. A `--live`
  run reads the real clock and the variables granted by `--grant-env`.
- A slice range may leave out either end, `xs[.. 2]` and `xs[3 ..]`; the
  formatter writes the bound out.
- A `#` inside a string literal is text; it used to start a comment, so
  `"x#y"` did not parse.
- Built-ins are now declared as function headers in one table
  (`src/builtins.rs`) that the checker, the effects pass, and the backends
  read; `fgx builtins` lists it. A program's own name is found before a
  built-in's.

### Notebooks

- A file with `cell` items is a notebook: markdown cells for prose and code
  cells sharing one session, each declaring its effects and checked as a
  function over the session before it. `show(value)` presents values as text
  or tables and `markdown(text)` as prose; `fgx notebook run` runs the cells in
  order and prints or emits (`--json`) each cell's outputs. See
  [docs/notebooks.md](docs/notebooks.md).
- Charts in notebooks: `bar_chart` and `line_chart`, drawn once as SVG for
  every place a notebook is shown, in light and dark, with their data as a
  table beside them and a block-character rendering in the terminal.
- `fgx notebook render` writes a run as one self-contained HTML page for
  review: the outcome first, then prose, each cell's status, effects, source,
  and outputs, with charts and tables, in light and dark and at phone width.
  Markdown is rendered from a safe subset, and everything is escaped.
- The VS Code extension opens a `.fgx` file as a notebook: prose cells render,
  code and definitions stay editable, saving keeps the file byte for byte, and
  running a cell runs the notebook through it with tables shown as HTML.

### For agents

- Semantic patches target AST nodes, carry `NODE_HASH` preconditions, and
  produce machine-readable review reports, so two agents editing one file
  cannot silently overwrite each other.
- Project maps, focused context packets, diagnostic explanations, and repair
  plans, all with versioned JSON schemas and frozen diagnostic codes.
- A project filesystem in one file: `data`, `blob`, and `note` items carry the
  payloads a project reads, the bytes it ships, and an annotation graph that
  records whether an agent or a person wrote each remark. `fgx fs` navigates and
  edits it; edits are guarded by content hashes, stamped with provenance, and
  reportable as a change feed.

### Execution and interop

- A C11 backend over a bounded subset that refuses what it cannot lower with
  the same meaning, verified by compiling and running the output and comparing
  results against the interpreter.
- A Zig source backend for safe experiments.
- Polyglot capsules for Python, Node, TypeScript, Go, JVM, .NET, C, C++, Rust,
  and Zig, with typed boundaries, audit receipts, and real limits: deadlines,
  CPU, memory, output bounds, and process-tree cleanup. A limit the platform
  cannot enforce is refused rather than ignored.
- Native capsules on Windows run in a zero-capability AppContainer, with
  network and IPC denial demonstrated by adversarial tests.

### Tooling

- `fgx` CLI and a dependency-free language server, plus a VS Code extension
  with diagnostics, formatting, symbols, and a Project Filesystem view.
- Inline tests, fuzzing, backend differential testing, and a strict release gate.
- Diagnostics read as lines wherever a person or an agent sees them: `fgx check`
  and every refusal to run or build (`run`, `debug`, `notebook`, `patch`, and
  the backends) print `code node: message` with the expected and found types
  the message does not already name. Refusals used to embed the pretty JSON
  report, which cost about three times the tokens; `fgx check --json` keeps
  every field.
- `fgx read <file> --session <state>` prints a file exactly as on disk, and on
  later reads only the items that changed since that session last read it,
  with the rest named in one line per run; `--fresh` starts over.
- `tools/tokenizer/corpus.py` measures both views of every example with real
  byte-pair encoders, and CI keeps the agent view from growing against a
  measured baseline. See [docs/token_strategy.md](docs/token_strategy.md).

### Known limits

Stated in full in
[the profile](docs/public_0_1_profile.md#known-limits). In short: one verified
host (`x86_64-pc-windows-msvc`); managed capsules get limits but not filesystem
or network denial; the dense agent syntax measures about 1% *larger* than the
readable one under a real BPE tokenizer, not smaller; semantic patching is
0.94–1.83× a read-once text patch, not the larger multiples measured against
whole-file resend. A Windows native output-loss defect that long looked like a
flake is fixed, by measurement rather than by a proven mechanism.
