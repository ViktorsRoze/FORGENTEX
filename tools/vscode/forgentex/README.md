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
  as you type, and formatting. Formatting leaves a file with comments as it
  is, because `fgx fmt` does not keep comments yet.
- **Two views of one program:** *Show Human/Agent Views* opens `.fgx` and
  `.fgai` side by side.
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
- **Debugging:** run a function under the debugger.
- **Spelling:** with Code Spell Checker installed, Forgentex's own words are
  not flagged, and neither is the foreign code in a file.

## Generate cells with coding agents

**Generate** on a notebook's toolbar asks an agent you already have in VS Code
to write a cell. The **Agents** view shows each request as it runs.

- **Claude Code** and **Codex** run in the background. Each cell is checked
  with `fgx check`, and sent back once with the errors if it does not pass.
- **Google Antigravity** opens a new conversation, with the request on your
  clipboard to paste.

A request includes the whole notebook's text, which goes to that agent's
provider under your own account and counts toward its limits. Nothing is sent
until you use Generate.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `forgentex.fgxPath` | `fgx` | Path to `fgx`. |
| `forgentex.notebookLive` | `false` | Run foreign code called from notebook cells. This runs real programs on your machine, so turn it on only for notebooks you trust. |
| `forgentex.checkOnType` | `true` | Check while typing. |
| `forgentex.checkDelayMs` | `400` | Delay before a check while typing, at least `200`. |
| `forgentex.languageServiceMode` | `cli` | `disabled` turns off checks and formatting. |
| `forgentex.defaultDeps` | `types,effects,tests` | What *Open Symbol Context* includes. |
| `forgentex.author` | *(empty)* | Who to record when you add a section to a file. |

The extension runs `fgx`, so it stays off in workspaces you have not trusted.

## Help

Report problems on [GitHub](https://github.com/ViktorsRoze/FORGENTEX/issues). The
[extension guide](https://github.com/ViktorsRoze/FORGENTEX/blob/main/docs/vscode_extension.md) has the details, including how
to work on the extension itself.

Licensed under MIT or Apache-2.0, at your option.
