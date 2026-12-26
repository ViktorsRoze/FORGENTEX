# Ready for real projects

What Forgentex needs before an ordinary program is comfortable to write in it,
in the order it is being built. Started 2026-12-26, from about 50 small programs
tried against the compiler of that day.

The goal of steps 1 and 2 is one program, `examples/real/`: three files that
read a config, call a web API, turn its JSON into structs, handle what goes
wrong, and write a report, with tests.

Each row is ticked when it is committed with its tests; **Progress** says what
happened, newest first.

## Step 1: a checker that can be trusted

| | Item | How it was found |
|---|---|---|
| [x] | A call to a function that does not exist is always refused | `read_file`, `http_get`, `net_recv`, and any name starting `net_`, `crypto_`, or `alloc_` checked, then trapped at run time |
| [x] | `match m.get(k)` and `if let Some(x) = m.get(k)` work | `map_get` had no type, so its `x` was unknown |
| [x] | An enum variant with two values is refused where it is declared, until tuples (step 3) make it work | It could be declared and never matched |
| [x] | `import` works in `fgx check`, `run`, and `test` on a file, and in the editor | Only `--project` commands read it |
| [x] | `fgx fmt` keeps `module`, `import`, `pub`, and `export` | It deleted them |

## Step 2: the outside world

| | Item |
|---|---|
| [x] | Files: read, write, append, list, exists, make, remove, each a `Result` |
| [x] | HTTP and HTTPS requests to the hosts a run allows, with status, headers, and body |
| [x] | `from_json[T](text)`: JSON into a program's own types, or an error that says where |
| [x] | Running another program, with its status and output |
| [x] | Dates: format and parse a time |
| [x] | Patterns: match, find, capture, and replace with regular expressions, in linear time |
| [x] | One option, `--allow`, for what a run may reach, and refusals that name the option to add |
| [x] | The example program: [examples/real/weather](../examples/real/weather) |

## Step 3: comfortable structs

| | Item |
|---|---|
| [x] | `&T` and `&mut T` parameters, for structs and every other type: [lending](ownership_model.md#lending) |
| [x] | A slice as a struct field is refused, as the charter decided: [what a struct holds](ownership_model.md#what-a-struct-holds) |
| [x] | Methods on a struct: any function whose first parameter is the struct, `order.total()` |
| [x] | [Generic structs](type_system_v1.md#generic-structs) |
| [x] | [Tuples](type_system_v1.md#tuples), and enum variants with several values |
| [x] | `fgx fmt` keeps comments, in either view |

## Step 4: speed

| | Item |
|---|---|
| [x] | The interpreter repeats no work: a call, a read, and a change cost the same whatever the size of the data |
| [ ] | The interpreter finds a variable by its place, not by its name: what is left of the gap to Python is spread over every step |
| [x] | Loops over lists, lent parameters, tuples, and generic structs in native builds |
| [x] | Lists, maps, and text in native builds: `fgx build app.fgx --exe` |
| [x] | Built programs reach files, web services, other programs, and the environment, each named when they are built |

## Step 5: typed AI calls

| | Item |
|---|---|
| [x] | [`ask[T](prompt)`](asking_ai.md): a checked `T` or an error, with an `ai` effect, a token budget, and recorded replies for tests |
| [x] | `ask_all[T](prompts)`: several at once |
| [x] | The example program: [examples/real/reviews](../examples/real/reviews) |

## Progress

- 2026-12-26: a built program reads and writes files, asks web services, starts
  other programs, reads JSON into the program's types, and has dates and
  patterns, so [examples/real/weather](../examples/real/weather) is an
  executable of 154 KB. What it may reach is said when it is built. Tested
  against the run on random JSON, patterns, and dates, and with some 1,700 ways
  to reach past a folder's limit; one, `list_dir("C:")`, did, and is closed. The
  checker now refuses a function named like a built-in that answers every call,
  such as `clone`: it could not be reached, and nothing said so.
- 2026-12-26: `fgx build app.fgx --exe` ([built_programs.md](built_programs.md)):
  a whole program as an executable, with text, lists, maps, closures, traits,
  and everything else but the outside world. It is held to doing exactly what a
  run does, which found more in the run than in the build. A whole number given
  to a float stayed whole, so `half(7)` was 3; an inner `let x` changed the `x`
  outside it; `p.x + 1` did not overflow at the width of `x`; sums past `i64`
  stopped in a `u64`; a closure could not call a function it had captured; and
  in `touch(r, touch(r, 1))` the inner change was lost. All are fixed, in
  `src/settle.rs` for the most part. The checker let `push(xs, "a")` into a
  `Vec[i64]`, and took a name used again in a block for the one outside it.
- 2026-12-26: native builds take loops over lists, `&T` and `&mut T`, tuples,
  generic structs, and variants with several values (`src/native_shapes.rs`).
  A test builds one program that uses them all in C and in Zig, runs both, and
  compares them with the interpreter. That found older faults, now fixed: a
  slice of a struct did not compile in C, and in Zig neither did signed
  division, a conversion of `i + 1`, or naming a struct that an exported
  function takes. Lists, maps, and text need a runtime of their own underneath
  and are the next piece.
- 2026-12-26: a struct, a variant, a tuple, and what a generic struct is filled
  in with may not hold a slice, which finishes step 3. Three examples hold a
  `Vec` now, and the native media project holds a length and a position while
  its functions take the slice.
- 2026-12-26: `ask[T]` and `ask_all[T]`. The type is spelled out for the AI,
  its answer is read by the rules of `from_json`, and one that does not fit
  goes back once with why. Tried with Claude Code, Codex, and Antigravity: all
  three gave the same right answer to the first try. Writing the example found
  two faults in the borrow checker, now fixed: a value bound by `case` in a
  loop could be reported as moved the time before, and one pushed to a list
  twice was not reported.
- 2026-12-26: the interpreter. Measured first (`tools/bench/run.py`, eight
  small programs against CPython), which showed that finding variables by name
  was not the trouble: every call parsed its function's body again, reading
  `xs[i].x` or passing a list copied the list, and a map looked at every key.
  A body is now prepared once; lists, maps, structs, and strings are shared
  until one is changed; and a map has an index. Reading a struct from a list of
  2,000 through a function went from 5,900 ms to 14, recursion from 955 to 66,
  a loop from 902 to 268. All eight are now 3 to 7 times as slow as Python,
  where they were 12 to 2,900.
- 2026-12-26: `fgx fmt` writes a line of the human view that would be longer
  than 100 columns with one entry per line.
- 2026-12-26: generic structs, tuples, and enum variants that hold several
  values. A tuple is a struct every program has, so most passes needed nothing
  new; `let (a, b)`, `for (a, b) in`, and `case Shape::Rect(w, h):` take one
  apart. New built-ins: `zip` and `entries`. Also fixed: `Some(300)` was
  accepted for an `Option[i8]`, and in the agent view the lines of an `else`, a
  `match`, and everything after them were unknown to diagnostics. Native builds
  refuse tuples and generic structs by name; laying them out is part of step 4.
- 2026-12-26: `fgx fmt` keeps comments, in either view and across the two
  (`src/comments.rs`); so do the language server's formatting and the commands
  that add a section to a file. The agent view writes a struct or enum with one
  field per line when a field has a comment. Tested by putting a comment above,
  beside, and after every line of every example. That found three bugs, now
  fixed: a comment or a blank line inside a trait, an impl, or a capsule's
  header was a syntax error, and formatting turned a trait method's
  `self: &Self` into `self: Self`.
- 2026-12-26: a parameter can be lent its argument, `&Order` or `&mut Order`.
  Methods on a struct turned out to need nothing new: `order.total()` already
  calls `total(order)`, and with lending it no longer takes the order away.
- 2026-12-26: step 2 done, described in [outside_world.md](outside_world.md).
  `std.http` and `std.process` are modules written in Forgentex over one
  built-in each. Found and fixed on the way: a `#` or an escape in text inside
  a format string's `{ }` was misread by the lexer.
- 2026-12-26: step 1 done. `src/imports.rs` follows imports for one file, with
  `--at` for an editor's scratch copy; tests that had stood on functions that
  do not exist now use real ones.
- 2026-12-26: started.
