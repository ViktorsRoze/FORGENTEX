# Forgentex for VS Code

[Forgentex](https://github.com/ViktorsRoze/FORGENTEX) is a statically typed language with two syntaxes for one
program: `.fgx`, for people to read, and `.fgai`, a dense form for AI agents.
This extension adds highlighting, live checks, formatting, and notebooks that
can run Python, TypeScript, Rust, and C++ beside Forgentex.

This is a preview: the language and the extension are both at 0.1.

## Install `fgx` first

The extension uses the Forgentex command-line tool, `fgx`, for everything but
highlighting and snippets. It is not included, and for now you build it from
source, with [Rust](https://rustup.rs) and Git installed:

```
cargo install --git https://github.com/ViktorsRoze/FORGENTEX forgentex --bin fgx
```

Then open a new terminal, check that `fgx --version` works, and restart VS
Code. If `fgx` is not on your `PATH`, give its full path in the setting
`forgentex.fgxPath`.

Windows on x86-64 is the tested platform. Linux and macOS are expected to
build, but are not tested yet.

## Try it

Save this as `hello.fgx`:

```
cell hello effects [alloc]:
    let cities: Vec[str] = ["Riga", "Lisbon", "Cairo"]
    show(cities)
```

Choose **Open as Notebook** on the title bar or status bar, and run the cell.
Two larger examples are
[a tour of the language](https://github.com/ViktorsRoze/FORGENTEX/blob/main/examples/tour/tour.fgx) and
[a notebook in five languages](https://github.com/ViktorsRoze/FORGENTEX/blob/main/examples/notebooks/polyglot.fgx).

## Features

- **Editing:** highlighting, snippets, completion, hovers, an outline, checks
  as you type, and formatting that keeps your comments.
- **Two views of one program:** *Show Human/Agent Views* opens `.fgx` and
  `.fgai` side by side.
- **Files in notebooks:** add pictures, sound (waveform and spectrogram), video,
  PDF, Word, Excel, PowerPoint, CSV, JSON, LaTeX, 3D models, or pages, and see
  them in place.
- **Notebooks:** any `.fgx` file opens as a notebook, with tables and charts
  under the cells, and saves back as plain `.fgx`. Each cell is tagged with
  its language, and the toolbar switches every cell between the two syntaxes.
- **Other languages:** a `foreign` block holds code in another language. Turn
  on `forgentex.notebookLive` to run it from a notebook, using the Python,
  Node.js, Rust, or C++ installed on your machine.
- **Project filesystem:** a view of the data, files, and notes a Forgentex
  file carries.
- **Patch review:** review a semantic patch (`.fgp`) before applying it.
- **Architecture review:** list a file's unsafe, assembly, ABI, x86-64,
  ARM/AArch64, and RISC-V code.
- **Asking an AI from a cell:** `ask[Review](prompt)` gives an AI's answer as
  one of your own types. Name who is asked in `forgentex.notebookAllow`
  (`ai:claude/opus`); replies are kept beside the notebook and not paid for
  twice.
- **Debugging:** run a function under the debugger.
- **Spelling:** with Code Spell Checker installed, Forgentex's own words are
  not flagged, and neither is the foreign code in a file.

## A team of AI accounts in one notebook

Connect the AI accounts you already have in VS Code (**Claude Code**,
**OpenAI Codex**, and **Google Antigravity**), make one the master, and let
the others work for it. Questions and answers are cells of the notebook, so
every agent can read what the others wrote, and so can you, in the file and in
a diff.

**Set Up AI Team** in the Agents view picks the master, its model, and the
workers. Then use **Ask** on the notebook's toolbar, or write a text cell that
starts with a name and press its send button:

| Start with | What happens |
|---|---|
| `@team` | The master splits the work, the workers do the parts at the same time, and the master writes the answer from their results. |
| `@council` | Every worker answers alone. The master judges the answers without being told who wrote which. |
| `@codex`, `@claude`, `@google` | That agent answers. Name several to ask them all. |
| *(no name)* | The master answers. |

- **Code is checked, not trusted.** A cell an agent writes goes through
  `fgx check` where it will stand, and back once with the errors. The master is
  told the compiler's verdict, and each agent's first-try rate so far.
- **Second opinion** on a code cell has another agent review it, never the one
  that wrote it.
- **Generate** asks one or several agents for a cell, to compare.
- **Watch them work.** A cell under the question shows what each AI is doing and
  its words as they arrive; stopping the cell stops them.
- **They can ask you.** An agent that needs a decision asks under your question,
  with buttons for likely answers.
- **Pictures, charts, graphs, 3D models, and pages** in an answer are drawn in
  the notebook.
- **Knowledge graph:** see what the notebook is made of, what uses what, and
  which AI wrote or answered what.
- **The Agents view** shows who is signed in, each account's model, what each
  is working on, and the tokens used this session.

Agents get no tools: they answer with text, and only this extension changes
the notebook. Asking an agent sends the notebook's whole text to its provider
under your own account, and counts toward its limits. One `@team` question
makes up to six requests, and more when a cell is sent back. Some models need extra credits on some plans;
Forgentex then asks before using another model.

Nothing is sent until you ask.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `forgentex.fgxPath` | `fgx` | Path to `fgx`. |
| `forgentex.notebookLive` | `false` | Run foreign code called from notebook cells. This runs real programs on your machine, so turn it on only for notebooks you trust. |
| `forgentex.notebookAllow` | *(empty)* | What notebook cells may reach: `fs.read:data,net:api.example.com,run:git`. |
| `forgentex.checkOnType` | `true` | Check while typing. |
| `forgentex.checkDelayMs` | `400` | Delay before a check while typing, at least `200`. |
| `forgentex.languageServiceMode` | `cli` | `disabled` turns off checks and formatting. |
| `forgentex.defaultDeps` | `types,effects,tests` | What *Open Symbol Context* includes. |
| `forgentex.agents.master` | *(empty)* | The AI account that leads the team. |
| `forgentex.agents.workers` | `[]` | The accounts the master may give work to. |
| `forgentex.agents.models` | `{}` | The model each account uses, for example `{"claude": "fable"}`. |
| `forgentex.author` | *(empty)* | Who to record when you add a section to a file. |

The extension runs `fgx`, so it stays off in workspaces you have not trusted.

## Help

Report problems on [GitHub](https://github.com/ViktorsRoze/FORGENTEX/issues). The
[extension guide](https://github.com/ViktorsRoze/FORGENTEX/blob/main/docs/vscode_extension.md) has the details, including how
to work on the extension itself.

Licensed under MIT or Apache-2.0, at your option.
