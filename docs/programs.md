# Running a Program

A program is a file with a `main` function. `fgx run` checks the file, calls
`main`, and exits with the status `main` asks for.

```fgx
fn main(name: str) -> i64 effects [io.write]:
    println(f"hello, {name}")
    return 0
```

```sh
fgx run hello.fgx -- world
```

Everything after `--` belongs to the program; everything before it is for
`fgx`. A file with diagnostics is not run, and the diagnostics are listed one
per line.

## `main`

**Parameters.** `main` is declared in one of three ways:

| Declaration | What it receives |
| --- | --- |
| `fn main()` | Nothing; any argument is an error. |
| `fn main(args: Vec[str])` | Every argument, as text. |
| `fn main(name: str, count: i64, …)` | One argument per parameter, decoded by its declared type. The count must match. |

Typed parameters take `bool` (`true` or `false`), `str`, `Path`, any integer
type in decimal and in range, and `f32` or `f64`. An argument that does not
decode is reported before `main` runs, naming the parameter and what it
expected.

**Result.** What `main` returns is the program's exit status:

| Return type | Exit status |
| --- | --- |
| `void` | 0 |
| An integer type | The value, which must be 0 to 255. |
| `Result[void, E]` or `Result[<integer>, E]` | The `Ok` value as above. An `Err` is printed to standard error as `error: <value>`, and the status is 1. |

Any other return type is refused: a program shows a result by printing it.
A trap (an out-of-bounds index, a division by zero, an overflow) ends the
program with the trap on standard error and status 1.

`Ok()` is the success of a `Result[void, E]`.

## The console

| Built-in | Effect | |
| --- | --- | --- |
| `print(value)`, `println(value)` | `io.write` | Standard output. |
| `eprint(value)`, `eprintln(value)` | `io.write` | Standard error. |
| `read_line()` | `io.read` | The next line of standard input as `Option[str]`, without its line ending; `None` at the end. |
| `read_input()` | `io.read` | Everything left on standard input. |

A value printed is an integer, a float, a bool, or a string, shown as a
[format string](grammar_human_fgx.md) shows it; anything else goes through one:
`println(f"{point.x}, {point.y}")`. Output is written as it is printed, so
standard output and standard error interleave in order and nothing is lost if
the program then traps.

Printing and reading are effects like any other: a function that prints
declares `effects [io.write]`, and so does every function that calls it, so
the functions that do a program's I/O are visible in their signatures.

Where the console is connected depends on how the code runs:

| Run | Output | Input |
| --- | --- | --- |
| `fgx run <file>` (through `main`) | The process's standard output and error. | The process's standard input. |
| `fgx run <file> --entry <function>`, tests, and tools | Captured, and reported beside the result as `stdout` and `stderr`. | Empty: `read_line()` is `None`. |
| A notebook cell | Shown among the cell's displays, in order with what it `show`s. | Empty. |

## What a run may reach

A plain run is the deterministic interpreter's: it can print and
read its input, and it reaches no file, no network, no capsule, and no
environment variable. A built-in that would reach one traps
(`io_unavailable`, `net_unavailable`, `env_not_granted`) and names the flag
that grants it. Its clock counts from 0, one per read, and its random numbers
start at seed 0, so the same run gives the same output; `--seed N` starts the
generator elsewhere, in any run.

`--allow` names what a run is given, and is the way to say it:

```sh
fgx run tool.fgx --allow fs.read,fs.write:out,net:api.example.com -- input.txt
```

[Reaching outside the program](outside_world.md) lists what it takes and the
built-ins for files, web services, other programs, dates, and JSON.

`--live` is the older way, which also runs capsules' foreign code: capsule
calls reach their runtimes, and file and network built-ins run against what is
granted.

```sh
fgx run tool.fgx --live --grant-fs fs.read,fs.write --grant-net example.com:443 -- input.txt
```

| Flag | Grants |
| --- | --- |
| `--grant-fs fs.read,fs.write` | Filesystem capabilities. |
| `--grant-net host:port,…` | The endpoints the program may reach. |
| `--grant-env HOME,PATH` | The environment variables `env_get` may read; a live run reads the real clock as well. |
| `--allow-effects a,b` | The capsule effects allowed; all declared effects by default. |
| `--cold` | One process per capsule call instead of a warm worker per capsule. |
| `--trusted` | Managed capsules may run with limits the runtime cannot enforce; waived limits are named in the call's receipt. |

## Calling one function

```sh
fgx run mix.fgx --entry mix_samples --json-input args.json
```

`--entry` calls one function with arguments from JSON and prints its return
value and final bindings as `forgentex.run_result.v1`. This is how tools and
tests run code; anything the function printed is in the report's `stdout` and
`stderr`, which are absent when it printed nothing.

## Examples

- [`number_lines.fgx`](../examples/programs/number_lines.fgx) numbers the
  lines of its input, taking `read_line`'s `Option` apart with `match`.
- [`word_count.fgx`](../examples/programs/word_count.fgx) counts words in a
  map and prints the most frequent.
- [`leaderboard.fgx`](../examples/programs/leaderboard.fgx) ranks players from
  a list of events: tuples taken apart in `let` and `for`, a generic struct
  lent to a function that changes it, and an enum whose variants hold one
  value, several, or none.
- [`tour.fgx`](../examples/tour/tour.fgx) is a tour of the language in one
  program: consts, a `@copy` struct, an enum and `match`, a bounded generic
  function that borrows its list, `Result` with `if let` and `?`, closures,
  format specs, a text block, and `to_json`. Open it in VS Code first.
- [`stock_report.fgx`](../examples/programs/stock_report.fgx) parses
  `item count` lines into a struct with a `Result`, reports bad lines on
  standard error, prints a table with format specs and a text block, and
  writes the stock with `to_json`; it uses a const, a map literal, `if let`,
  and loops that name the line number and the map's keys.

## Not yet

- **Native programs.** `main` runs in the interpreter. The C and Zig backends
  refuse the console and host built-ins by name (`intrinsic:println`) rather
  than lower them with a different meaning.

For what a program can call, see [the built-ins](builtins.md), or run
`fgx builtins`.
