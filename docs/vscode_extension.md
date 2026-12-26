# Stage 20: VS Code Extension

Stage 20 makes the Forgentex human/agent workflow usable from an editor without
requiring a production language server. The extension package lives at
`tools/vscode/forgentex` and is dependency-free so it can be inspected, tested,
and launched from a clean checkout.

## Installing

The extension needs no npm install or marketplace build. Package it and
install the package into VS Code:

```powershell
cargo build --release --bin fgx
python tools/vscode/package_vsix.py
code --install-extension target/vscode/forgentex-vscode-0.1.0.vsix
```

`package_vsix.py` uses the Python standard library only and leaves the tests
out of the package. The extension activates when a Forgentex file is opened,
with no window reload. Point it at the `fgx` it should use, since an older one
on `PATH` reports newer code as broken; in a checkout, the workspace's
`.vscode/settings.json` (ignored by git) can say:

```json
{ "forgentex.fgxPath": "C:\\path\\to\\Forgentex\\target\\release\\fgx.exe" }
```

`examples/tour/tour.fgx` is a demo to open first: one runnable program over
the everyday features. A diagnostic is placed on its function's header line,
since the checker reports by function.

To work on the extension itself, open `tools/vscode/forgentex` in VS Code and
press `F5`, which starts an Extension Development Host with it loaded.

## Publishing

The Marketplace page is `tools/vscode/forgentex/README.md`, so that file is
written for the extension's users; notes for its developers belong here.

1. Push first. The README installs `fgx` from the GitHub repository, so what
   is there must be as new as the extension.
2. Raise `version` in the extension's `package.json`. A published version
   cannot be uploaded again.
3. Build the package. This needs Node.js, and publishes nothing:

   ```powershell
   python tools/vscode/package_marketplace.py
   ```

4. **VS Code Marketplace:** sign in at
   <https://marketplace.visualstudio.com/manage>, create a publisher whose ID
   equals `publisher` in `package.json`, and upload the `.vsix` from
   `target/vscode/marketplace` as a new Visual Studio Code extension.
5. **Open VSX**, which several editors built on VS Code use: create an account
   and an access token at <https://open-vsx.org>, sign the publisher
   agreement, then:

   ```powershell
   npx ovsx create-namespace forgentex -p <token>   # the first time only
   npx ovsx publish target/vscode/marketplace/forgentex-vscode-0.1.0.vsix -p <token>
   ```

`package_marketplace.py` uses Microsoft's `vsce`, whose manifest carries the
repository links and the preview flag; `package_vsix.py` above is for local
installs. `.vscodeignore` keeps the tests out. Both first run `fetch_pdfjs.py`,
which gets the PDF viewer, Mozilla's pdf.js, from npm at a pinned version,
checks its hash, and puts it with its license in `vendor/pdfjs`; git ignores
that folder.

## Scope

- Syntax highlighting for `.fgx`, `.fgai`, `.fgp`, and `.fgmap`, covering the
  complete parser keyword surface (declarations, capsules, pipelines, shares,
  effects, attributes, carried sections, and the dense `.fgai` tokens).
- Carried payloads highlighted in their own language: a `data` section embeds the
  grammar its shape names (JSON, NDJSON, YAML, XML, SQL, Markdown, HTML, CSS,
  TOML, INI), a blob's base64 recedes, and a note's author, status, and Markdown
  text are scoped separately.
- A Project Filesystem view over the sections a file carries, with a blob
  preview, note threads, and add/extract commands.
- Debugging through the `fgx dap` adapter.
- Automatic `fgx check` diagnostics on open, on save, and while typing.
- Side-by-side human/agent source views.
- Semantic node ID hovers and document-symbol navigation.
- CLI-backed diagnostics using `fgx check <file> --json`.
- Document formatting through `fgx fmt <file> --to fgx|fgai`. The formatter
  does not keep comments yet, so a file that has some is not formatted: the
  extension passes `--keep-comments`, `fgx fmt` refuses with how many there
  are, and the status bar says why, rather than the edit deleting them.
- A capsule's `code:` block highlighted in its own language (Python,
  TypeScript, JavaScript, C, C++, CUDA, Rust, Go, Java, C#, Julia, shell,
  PowerShell, and Zig or MoonBit where their grammars are installed).
- Highlighting for format strings (each hole's expression, and its layout
  after a `:`), text blocks, consts, `if let`, loops that name a key, typed
  counters, `@copy`/`@exact`/`@elide(...)`, and `ELIDE`.
- Snippets for `main`, `const`, each loop form, `if let`, matching an `Option`,
  map literals, text blocks, and `@elide(let_types)`, each checked by
  `fgx check` in `snippet-check.js`.
- Context-aware completion for keywords, types, effects, and binding modes.
- Patch review WebView using `fgx review <patch> --json`.
- Patch approval preview using `fgx patch <source> <patch> --review`.
- Unsafe, assembly, ABI, x86_64, ARM/AArch64, and RISC-V slices surfaced
  through an architecture filter command.

## Commands

- `Forgentex: Show Human/Agent Views`
- `Forgentex: Agent View (.fgai)` and `Forgentex: Human View (.fgx)`: switch
  every cell of a Forgentex notebook between the two views (also on the
  notebook's toolbar)
- `Forgentex: Open as Notebook` and `Forgentex: Open as Text`: show a `.fgx`
  file in the other editor (also on the title bar, the notebook's toolbar,
  and the status bar)
- `Forgentex: Generate Cell with Agents…`: ask one or more coding agents for
  a new notebook cell (also **Generate** on the notebook's toolbar and the
  Agents view)
- `Forgentex: Ask AI Team…`: ask the master, the whole team, a council, or one
  agent (also **Ask** on the notebook's toolbar)
- `Forgentex: Set Up AI Team…` and `Forgentex: Check Sign-ins`, and on an
  account in the Agents view **Make Master**, **Add to or Remove from Team**,
  **Choose Model…**, and **Sign In…**
- on a text cell **Send This Question to Its Agents**, and on a code cell
  **Second Opinion from Another Agent**
- `Forgentex: Knowledge Graph of Notebook`: what the notebook is made of and
  what uses what (also **Graph** on the toolbar)
- `Forgentex: Answer an Agent's Question` (also on a waiting agent in the
  Agents view)
- `Forgentex: Add File to Notebook…`: a picture, sound, video, PDF, Office file,
  table, or 3D model, kept in the notebook and shown (also **Add File** on the
  toolbar)
- `Forgentex: Clear Finished Runs`, and **Stop** on a running agent or task in
  the Agents view
- `Forgentex: Open Symbol Context`
- `Forgentex: Review Semantic Patch`
- `Forgentex: Approve Patch Preview`
- `Forgentex: Run Diagnostics`
- `Forgentex: Show Unsafe Architecture Slices`
- `Forgentex: Refresh Project Filesystem`
- `Forgentex: Add File to Project…`
- `Forgentex: Extract Payloads to Folder…`
- `Forgentex: Preview Blob`
- `Forgentex: Show Notes on Section`
- `Forgentex: Reveal Section` (how the tree moves the cursor; hidden from the
  palette, since it is not something to invoke by hand)

## Configuration

- `forgentex.fgxPath`: path to the `fgx` CLI binary. Defaults to `fgx`.
- `forgentex.defaultDeps`: dependency slices for symbol context. Defaults to
  `types,effects,tests`.
- `forgentex.languageServiceMode`: currently `cli` or `disabled`.
- `forgentex.notebookLive`: run notebook cells live (`fgx notebook run
  --live`), so a cell's call to a foreign capsule runs its Python, TypeScript,
  C, or other code in that language's runtime. Default `false`.
- `forgentex.checkOnType`: re-check while typing. Default `true`.
- `forgentex.checkDelayMs`: debounce before a check-on-type run. Default `400`,
  clamped to a minimum of `200`.
- `forgentex.author`: who to record when this editor adds a section, for example
  `agent:claude-opus-5` or `human:viktor`. Empty lets the CLI record the current
  user.

## Diagnostics

`fgx check` reads a path, so a dirty or untitled buffer is mirrored into a
scratch file that keeps the original extension before being checked. Without
that mirror the editor would report diagnostics for the last saved text while
the user types. Scratch files are removed synchronously after each run.

Reports use `forgentex.diagnostics.v1`, which names the diagnostic code `error`
and carries no severity field; every entry blocks the checker and is surfaced
as an error, with `expected`/`found` appended to the message when present.

A failed check clears that file's diagnostics rather than leaving stale ones,
because neither "still clean" nor "still broken" is known after a failure.
Background checks do not raise error popups; the explicit
`Forgentex: Run Diagnostics` command does.

## Tests

`tools/vscode/forgentex/test` holds five Node suites, run from `cargo test`
via `vscode_extension_suites_pass` and skipped on hosts without Node:

- `grammar-coverage.js` asserts every parser keyword is highlighted, every
  grammar regex compiles, every manifest contribution resolves, and that
  declared commands and read configuration keys match the extension source.
- `snippet-check.js` expands every `.fgx` snippet to its placeholder defaults
  and runs `fgx check` on the result, so no snippet can insert invalid source.
- `extension-smoke.js` stubs the `vscode` module and drives the extension
  against the real `fgx` binary, covering provider registration, dirty-buffer
  diagnostics, formatting, context-sensitive completion, the disabled mode,
  scratch-file cleanup, and the project filesystem view's tree, lenses, and blob
  previews.
- `notebook-check.js` checks the notebook editor: every example file opens
  and saves byte for byte through `fgx notebook cells`, prose cells show
  without their headers and write back under them, tables become escaped HTML,
  and, through a stubbed `vscode`, running a cell runs the real notebook and
  shows its outputs, or the diagnostics that kept it from running; each
  cell's language tag, and the polyglot notebook's hello cells run live in
  Python, TypeScript, Rust, and C++ where those runtimes are installed.
- `agents-check.js` checks the AI accounts and the team: finding Claude Code,
  Codex, and Antigravity and their programs, the arguments that keep them from
  using tools, reading recorded answers of the real programs, and whole runs
  of a stand-in program (`fake-agent.js`) against the real checker: a cell
  that checks, one fixed after the diagnostics go back, one that never checks,
  a failure, a stop, two agents at once, a delegated task, a council, a model
  the plan does not cover, plans that cannot be used, a second opinion, and
  the hand-off to Antigravity's panel.

The suites resolve the newest of the release and debug builds rather than a fixed
path. They previously used a stale release binary that predated `fgx fs`, which
emptied the view and made section snippets fail to parse — a failure that looked
like an extension bug and was not one. `tests/cli.rs` passes
`CARGO_BIN_EXE_fgx`, so the Rust gate always tests the binary it just built.

## Notebooks

A `.fgx` file opens as a notebook through **Reopen Editor With… → Forgentex
Notebook** ([notebooks](notebooks.md)). Every top-level item is a cell; prose
cells render, and code cells and definitions stay editable. The extension asks
`fgx notebook cells` where items start and only slices text, so it never
parses the language itself. Running a cell runs `fgx notebook run --through`
that cell on a scratch copy in a fresh, unpredictable temporary directory,
which is removed afterwards.

Each cell's status bar names its language with an icon (🐍 Python 3.13,
🦀 Rust 2021, ⭐ Forgentex cell, 📄 Data · csv, …), read from the capsule's
header, and a cell an agent wrote names the agent. **Open as Notebook** on a
`.fgx` file's title bar and status bar, and **Open as Text** on the
notebook's toolbar and status bar, switch between the two editors, saving
first.

## Spelling

With Code Spell Checker installed, the extension gives it Forgentex's
spelling through the checker's `registerConfig`, as its dictionary
extensions do (`cspell/cspell-ext.json`). For `.fgx`, `.fgai`, `.fgp`, and
`.fgmap` files and notebook cells:

- The language's words are words: every `.fgai` keyword (`MDCELL`,
  `ENDCAP`, …), every built-in's name, types such as `usize`, attributes
  such as `repr`, and the capsule languages, runtimes, and registries
  (`cpython`, `rustc`, `pypi`, …), listed in `cspell/forgentex-words.txt`.
- A capsule's foreign code, the lines under `code:` (from `CODE n` to
  `ENDCAP` in `.fgai`), is not checked: Python's `repr` or C++'s `nullptr`
  are that language's business, not misspellings. Forgentex's prose,
  strings, and names around it still are.
- `.fgai` spells `&mut str` as `&mutstr`; such a type reads as one.

`grammar-coverage.js` checks the list against the `.fgai` keywords and
`extension-smoke.js` against `fgx builtins`, so a new keyword or built-in
cannot be flagged as a misspelling. The repository's `cspell.json` imports
the same rules for the `cspell` command and adds the words its examples
use; every example checks clean in both syntaxes.

## Agents

A notebook can use the AI accounts installed in VS Code. `accounts.js` knows
each one's program, `team.js` how they share a question, and `agents.js` runs
them against a notebook and draws the **Agents** view.

### Accounts

| Account | Program | How it is kept to text |
|---|---|---|
| Claude Code | `claude -p`, inside its extension | `--tools ""` |
| Codex | `codex exec`, inside its extension | `-s read-only --ephemeral` |
| Google Antigravity | `agy`, which its extension installs in `~/.gemini/bin` | every file, command, web, and MCP action denied by `--settings` |

Each runs in an empty folder of its own, with the prompt on standard input, and
signed in as its own program is; Forgentex holds no password or key. Codex's
sandbox stops writes, not reads. Where `agy` is not installed, a **Generate**
request opens in Antigravity's panel instead, with the prompt on the clipboard.

An account's row in the view shows its place in the team, its model, whether it
is signed in and on which plan, and the tokens used this session. **Choose
Model** lists the models the program offers.

When a plan does not cover the chosen model, as with a Claude model that needs
usage credits, the run waits and asks: use another model this time, always, or
not at all. A model is never swapped unasked.

### The team

`forgentex.agents.master` names the master and `forgentex.agents.workers` the
workers. Both are user settings that a repository cannot set, since they decide
which providers a notebook's text is sent to.

A question is a prose cell. The names it starts with say who answers:

- `@team`: the master replies with a plan of at most four parts, each for one
  worker and either prose or a code cell. The parts run at the same time. The
  master then writes the answer from the results. A plan that names an unknown
  worker, or is not a plan, goes back once.
- `@council`: every worker answers without seeing the others. The master gets
  the answers in a random order, by letter, and judges them; its cell ends by
  saying who was who.
- `@claude`, `@codex`, `@google`: those agents answer, each by itself.
- No name: the master answers.

Answers are prose cells after the question, named `codex_answer`,
`codex_answer_2`, and so on. An answer's first line names the agent, its model,
the time, and the tokens. That line is in the `.fgx` file, so it survives a save
and the next agent asked reads it.

### Questions back

An agent that needs something only you know asks, instead of guessing: up to
three questions, with likely answers as buttons and room for another, on the
board under your question. The Agents view offers **Answer** too. A
notification stays while a question is open; cancelling it lets the agent
decide, and it then says what it assumed. A master can ask before it plans.
What you were asked and said is kept under the answer it led to.

### Pictures, charts, graphs, and models in answers

An agent may answer with a fenced block marked `svg`, `chart`, `graph`, `obj`,
`stl`, or `html`.
Each becomes a data section holding it (`@data.codex_picture`) and a cell that
shows it with `show_media`, drawn at once. The file keeps it as text, so it
shows in a diff and the next agent can read or change it. A block that is not
what it says, does not check, or is over 256 KB stays in the answer as written.

### Cells

**Generate** asks one or several agents for a cell, and a `@team` part can be
one. The prompt is Forgentex's rules, the built-ins (`fgx builtins`), the
notebook's `.fgx` text with the new cell's place marked, and the request. A
file's bytes are left out of that text, and a long data section is cut. The
cell is checked with `fgx check` where it will stand. One that does not check
goes back to the same agent once with the diagnostics. It is then inserted,
tagged with the agent's name, and marked if it still does not check or clashes
with a cell added meanwhile. A cell name that is taken gets a number.

How often each agent's cells checked, and checked at the first try, is kept
between sessions. The master sees it when it plans.

**Second opinion** on a code cell asks an agent other than its author to review
it, with the request it was written for.

### Watching

While agents work on a question, a cell under it shows the team as a picture,
who planned, who works at the same time, and where the results come together,
and then each one: its part, what
it is doing (thinking, writing, fixing what the checker found), its last words
as they arrive, the model, the time, and the tokens. Codex reports a step when
it is done, so its words come at the end. The cell runs while they work, and
stopping it stops them. It is part of the view, never of the file, and the next
question replaces it.

Each `@team` or `@council` question is a tree in the Agents view: the plan, each
part with its agent, and the final answer, with status and time. A run opens
with its cell, the checker's diagnostics, and the whole answer. Stopping a
question stops every agent working on it.

## Project filesystem view

A file that carries its data, its bytes, and remarks about them is a lot to hold
in your head as plain text, so the view renders it the way the file is actually
organised: **Data**, **Bytes**, and **Notes** groups, with every remark hanging
under the section it is about. Agent remarks take a robot icon and human ones a
person icon; an open remark carries the warning colour, a resolved one recedes.
Hovering a row shows provenance — who created and last changed it, when — plus
size, storage, and hash. Clicking a row reveals that section in the editor.

Above each section, a CodeLens summarises the remarks on it (`3 notes · 1 open ·
from agents`) and offers a preview for blobs. A blob opens in a WebView as an
image, an audio or video player, text, or a hex dump, chosen by media type;
bytes that decode as none of those still show something rather than nothing.

Everything the view knows comes from `fgx fs ls --json` and `fgx fs notes
--json`. Nothing parses the file in JavaScript: a second parser would be a
second answer to "what is in this file", and the two would drift.

## Debugging

`package.json` contributes a `forgentex` debug type backed by `adapter.js`,
which speaks the Debug Adapter Protocol to `fgx dap`. Breakpoints, stepping,
stack frames, scopes, and variable inspection go through the same adapter the
CLI serves, so an editor session and a `fgx debug` run report the same state.

## Architecture Review

The extension highlights and indexes architecture-specific lines that contain:

- `unsafe`, `asm`, `ASM`, or `ABI`
- `x86_64`
- `aarch64`, `arm64`, or `armv7`
- `riscv32`, `riscv64`, or `risc-v`
- `cpu.*` or `target.*` effects

This gives reviewers a fast way to isolate unsafe code paths for x86_64,
ARM/AArch64, and RISC-V without reading the whole project.

## Deferred

- Editor commands for the project filesystem's writing verbs. `fgx fs set`,
  `rm`, `note`, and `resolve` exist in the CLI with `--expect` guards; the view
  reads and previews but does not yet offer "add note" or "resolve" actions.
- Persistent LSP server. `forgentex-lsp` exists and speaks hover,
  documentSymbol, definition, rename, formatting, codeAction, semanticTokens,
  and publishDiagnostics over stdio, but the extension still drives the `fgx`
  CLI instead of connecting to it; wiring it up needs a JSON-RPC client and a
  `lsp` value for `forgentex.languageServiceMode`.
- Marketplace packaging and publishing.
- Editor-side source mutation after patch approval.
- Rich control-flow-aware navigation.
- Inline AST diff visualization.
