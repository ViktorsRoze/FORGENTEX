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
| [ ] | A slice as a struct field is refused, as the charter decided; five examples hold one and need another shape first |
| [x] | Methods on a struct: any function whose first parameter is the struct, `order.total()` |
| [ ] | Generic structs |
| [ ] | Tuples, and enum variants with several values |
| [ ] | `fgx fmt` keeps comments |

## Step 4: speed

| | Item |
|---|---|
| [ ] | The interpreter finds a variable by its place, not by its name |
| [ ] | Lists, maps, and text in native builds |

## Step 5: typed AI calls

| | Item |
|---|---|
| [ ] | `ask[T](prompt)`: a checked `T` or an error, with an `ai` effect, a token budget, and recorded replies for tests |

## Progress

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
