# Built programs

`fgx build` makes an executable of a program with a `main`:

```text
$ fgx build examples/programs/leaderboard.fgx --exe --out leaderboard
built leaderboard.exe (86 KB) with gcc.exe (GCC) 15.2.0
$ ./leaderboard
1. Ada     55
2. Grace   45
from 10 to 55 points
```

It runs on a machine without Forgentex. It prints what `fgx run` prints, reads
its arguments and its input the same way, stops with the same messages, and
ends with the same status.

| Option | Meaning |
| --- | --- |
| `--out <path>` | Where the program goes; `build/<name>` if it is not given. |
| `--emit c` | Write the C it would be built from, one file, and stop there. |

Building needs a C compiler: the one in `CC`, or `cc`, `clang`, `gcc`, or
`zig` from the `PATH`. The C uses GNU's extensions, which all four have.

## How fast

`python tools/bench/run.py` times eight small programs three ways. On the
machine this was written on, a built program took a fifteenth of the time
Python did or less, and `fgx run` two to seven times as long as Python. The
programs are small, so the numbers are rough.

## What a program can use

The whole language, but for capsules, assembly, and tasks: numbers, text,
lists, maps, structs, tuples, enums, generic functions and structs, traits,
closures, `Option` and `Result` with `?`, lending, and imported modules. Of the
built-ins, the console, the clock, random numbers, and those on numbers, text,
lists, maps, `Option`, and `Result`, with `to_json`.

What it cannot use yet is refused by name, and nothing is built:

```text
this program uses what a built program does not have yet; `fgx run` runs it:
  - the built-in `from_json[User]` (in load)
  - the built-in `read_file` (in load)
```

Those are files, the web, other programs, the environment, `from_json`, `ask`,
text patterns, dates, and what a notebook shows. `fgx run` reaches files and
the web only as far as `--allow` says; a built program has nobody to ask, so
how it is given that is still to be decided.

## Where it differs from a run

- **The clock is the real one.** A plain `fgx run` counts from 0 so that it
  repeats. Random numbers start at seed 0 in both, and are the same.
- **`while` may go on.** A run stops a `while` after ten million turns.
- **The last digit** of `sin`, `log`, and others like them is the C library's,
  which may be another one than the run's.

## How it works

`src/program/` generates one C file: the runtime (`runtime.c`), then the types
of the program (`shapes.rs`), then a C function for each function `main`
reaches, once for each set of types it is called with.

- **Values share until they change**, as in a run. Text, lists, maps, and
  closures count their owners; the last one to let go frees the memory, and a
  change first makes sure nobody else has the value. There is no garbage
  collector and no pause.
- **A function owns what it is given** and lets go of it. A variable that is
  not read again gives its value away instead of sharing it, so a list handed
  from call to call is changed in place.
- **What is lent stays the caller's.** `&T` and `&[T]` are read, and `&mut T`
  is a pointer to the caller's place.
- **Order is as written.** An operand is put in a variable of its own when a
  later one does more than read, because C promises no order.

Three kinds of test hold it to that. `tests/built/` has a program for each part
of the language, and `stops.fgx`, which stops in more than fifty ways;
`tests/built_programs.rs` runs each both ways and compares. The same tests
build the runtime with its memory check, which overwrites what is let go of,
stops at a second letting go, and counts what is left. And
`tools/fuzz/programs.py` writes random programs and compares those.
