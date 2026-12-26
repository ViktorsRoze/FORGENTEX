# Built-in Functions and Methods

The built-ins are the everyday library: the console, numbers, text, lists,
maps, `Option` and `Result`. Each is an ordinary function, `str_trim(text)`,
and each can be called as a method on the value it works on, `text.trim()`.
`fgx builtins` lists them, and `fgx builtins <word>` lists the ones whose name
or group contains a word.

## Methods on built-in types

A method call is the call it spells with the receiver first: `a.f(b)` is
`f(a, b)`. When no function value held in a local, no built-in, constructor,
capsule, or function of the program is named `f`, the receiver's type supplies
a prefix, and the call reaches the built-in of that name:

| Receiver type | Prefix | Example | Same call as |
| --- | --- | --- | --- |
| `str` | `str_` | `line.split(",")` | `str_split(line, ",")` |
| `Vec[T]`, `[T; N]`, `&[T]` | `vec_` | `scores.sort()` | `vec_sort(scores)` |
| `Map[K, V]` | `map_` | `counts.keys()` | `map_keys(counts)` |
| an integer | `int_` | `n.to_str()`, `n.pow(2)` | `int_to_str(n)`, `int_pow(n, 2)` |
| a float | `float_` | `x.to_str()` | `float_to_str(x)` |
| `bool` | `bool_` | `flag.to_str()` | `bool_to_str(flag)` |
| `Option[T]` | `option_` | `found.unwrap()` | `option_unwrap(found)` |
| `Result[T, E]` | `result_` | `parsed.map_err(f)` | `result_map_err(parsed, f)` |

Failing that, a trait that requires a method of that name answers it; see
[the human grammar](grammar_human_fgx.md). A program's own function of the
same name is found first, as it is for any call. A local variable takes a
method call only when it holds a function: after
`let first: Option[i64] = xs.first()`, `ys.first()` is still the method.

A built-in that changes its receiver — `push`, `pop`, `sort`, `insert`,
`map_set`, and the others marked *in place* below — changes the place it was
called on: a variable, a field, or an element, as in `bag.items.sort()` and
`grid[row].push(x)`. The checker holds it to that: the receiver must be a
place (`changed_argument_not_a_place`), and one this code may change
(`immutable_write`), so a list lent for reading is never reordered or grown.
An index in the receiver is evaluated once. A receiver that is not a place,
such as `make().trim()`, is evaluated once, before the built-in is chosen,
and the arguments after it are evaluated once each, in order.

A built-in reads its arguments: it moves nothing out of its caller.

When a name is not known, the checker says what was meant where it can:

```text
unknown function 'append', called as a method; did you mean `push`?
unknown function 'length', called as a method; did you mean `.len`, a property read without parentheses?
unknown function 'sqroot'; did you mean `sqrt`?
```

It knows the names other languages use (`length`, `strip`, `includes`,
`toString`, …) and otherwise offers the nearest name the call could have
reached.

## Declared built-ins

The built-ins in this section are declared in `src/builtins.rs` as function
headers in Forgentex's own syntax, and the checker reads those headers. A call
to one is checked, its effects counted, and its arguments moved or lent exactly
as for a function a program declares. `fgx builtins [<filter>]` prints the same
table, and `--json` gives it as `forgentex.builtins.v1`.

A program's own function, struct, or capsule of the same name is found first:
a built-in never takes a name away from a program. In method form, so is a
method one of the program's traits requires.

A built-in's type parameter may be bound by one of three closed sets of
built-in types: `Show` (an integer, a float, a bool, or a string), `Ord` (an
integer, a float, or a string), and `Num` (an integer or a float). `Eq` is any
type whose values compare with `==`.

A built-in is lent a list in whatever form its caller holds it. Where a header
reads a `&[T]`, the argument may be a `Vec[T]`, a fixed `[T; N]`, or a slice;
where it changes a `&mut [T]` in place, it may be an owned `Vec[T]` or array
as well, since the built-in holds the list only for the call. A header that
takes a `Vec[T]` grows or shrinks the list, so it needs one.

A function passed to a built-in declared here is pure: `Fn[T, U]` carries no
effects. The older list functions, `map`, `filter`, `any`, `all`, `find`, and
`fold`, take an effectful function and perform its effects.

`abs`, `sum`, and `int_pow` compute in 64 bits; a result that fits `i64` but
not a narrower declared type is not trapped here, as arithmetic written with
operators is.

<!-- builtins:begin -->

### Console

| Built-in | What it does |
| --- | --- |
| `print[T: Show](value: T) -> void effects [io.write]` | Writes a value to standard output, as a format string renders it. |
| `println[T: Show](value: T) -> void effects [io.write]` | Writes a value and a newline to standard output. |
| `eprint[T: Show](value: T) -> void effects [io.write]` | Writes a value to standard error. |
| `eprintln[T: Show](value: T) -> void effects [io.write]` | Writes a value and a newline to standard error. |
| `read_line() -> Option[str] effects [io.read]` | The next line of standard input without its line ending, or `None` at the end. |
| `read_input() -> str effects [io.read]` | Everything left on standard input. |

### Clock, environment, and random numbers

| Built-in | What it does |
| --- | --- |
| `time_now_ms() -> i64 effects [clock.read]` | Milliseconds since the Unix epoch. A plain run's clock counts from 0, one per read, so a run repeats; `--live` reads the real one. |
| `time_monotonic_ns() -> i64 effects [clock.read]` | Nanoseconds since the run started, on a clock that only moves forward, for measuring how long something takes. Counts like `time_now_ms` in a plain run. |
| `time_format(ms: i64, layout: str) -> str` | An instant, in milliseconds since 1970 UTC, as text: `%Y-%m-%d %H:%M:%S` and `%L` milliseconds, `%a %A` weekday, `%b %B` month, `%j` day of the year, `%s` seconds since 1970, `%%`. |
| `time_parse(text: str, layout: str) -> Option[i64]` | The instant a text names, read by the same layout, in UTC; `None` if it does not fit or is no real date. |
| `time_sleep_ms(ms: i64) -> void effects [clock.read]` | Waits. A plain run does not: its clock moves on by `ms`. |
| `env_get(name: str) -> Option[str] effects [env.read]` | The environment variable `name`, or `None` if it is unset. Only a `--live` run reads one, and only one it was granted, `--grant-env NAME`; any other traps. |
| `random_int(low: i64, high: i64) -> i64 effects [random]` | A number from `low` up to, not including, `high`. The generator starts at seed 0, or the run's `--seed N`, so a run repeats. |
| `random_float() -> f64 effects [random]` | A number from 0 up to, not including, 1. |
| `random_seed(seed: i64) -> void effects [random]` | Restarts the generator at `seed`. |

### Files

| Built-in | What it does |
| --- | --- |
| `read_file(path: str) -> Result[str, str] effects [fs.read]` | A file's text, or why it cannot be read, as `notes.txt: not found`. A run reaches files only when it is given them, `--allow fs.read` or `--allow fs.read:data`; without that the call stops it. |
| `read_bytes(path: str) -> Result[Vec[u8], str] effects [fs.read, alloc]` | A file's bytes, or why it cannot be read. |
| `write_file(path: str, text: str) -> Result[void, str] effects [fs.write]` | Writes a file, in place of what it held. Needs `--allow fs.write`. |
| `write_bytes(path: str, bytes: &[u8]) -> Result[void, str] effects [fs.write]` | Writes a file's bytes, in place of what it held. |
| `append_file(path: str, text: str) -> Result[void, str] effects [fs.write]` | Adds text at the end of a file, made if it is not there. |
| `list_dir(path: str) -> Result[Vec[str], str] effects [fs.read, alloc]` | The names in a folder, sorted. |
| `file_exists(path: str) -> bool effects [fs.read]` | Whether there is a file at `path`. |
| `dir_exists(path: str) -> bool effects [fs.read]` | Whether there is a folder at `path`. |
| `make_dir(path: str) -> Result[void, str] effects [fs.write]` | Makes a folder, and those above it. One that is there already is no error. |
| `remove_file(path: str) -> Result[void, str] effects [fs.write]` | Removes a file; never a folder. |

### HTTP and programs

| Built-in | What it does |
| --- | --- |
| `http_exchange(method: str, url: str, headers: Map[str, str], body: str) -> Result[Vec[str], str] effects [network.http, alloc]` | What `import std.http` is made of; use its `http_get`, `http_post_json`, and `http_request`. One request and its response, `[status, body, name, value, ...]`, following redirects. Needs `--allow net:HOST` for every host it reaches. |
| `program_exchange(program: str, arguments: Vec[str], input: str) -> Result[Vec[str], str] effects [process.run, alloc]` | What `import std.process` is made of; use its `run_program`. Runs a program to its end: `[exit status, output, error output]`. No shell reads the arguments. Needs `--allow run:PROGRAM`; the program is given no environment variable that this run was not. |

### Numbers

| Built-in | What it does |
| --- | --- |
| `abs[T: Num](value: T) -> T` | The absolute value. Traps on the most negative integer, which has none. |
| `min[T: Ord](a: T, b: T) -> T` | The smaller of two numbers or strings. |
| `max[T: Ord](a: T, b: T) -> T` | The larger of two numbers or strings. |
| `clamp[T: Ord](value: T, low: T, high: T) -> T` | `value` kept between `low` and `high`. Traps if `low` is above `high`. |
| `sqrt(value: f64) -> f64` | The square root. Traps on a negative number. |
| `pow(base: f64, exponent: f64) -> f64` | `base` raised to `exponent`. Traps if the result is not a number. |
| `pi() -> f64` | The ratio of a circle's circumference to its diameter, 3.141592653589793. |
| `sin(radians: f64) -> f64` | The sine of an angle in radians. |
| `cos(radians: f64) -> f64` | The cosine of an angle in radians. |
| `tan(radians: f64) -> f64` | The tangent of an angle in radians. |
| `asin(value: f64) -> f64` | The angle whose sine is `value`, from -pi/2 to pi/2. Traps outside -1 to 1. |
| `acos(value: f64) -> f64` | The angle whose cosine is `value`, from 0 to pi. Traps outside -1 to 1. |
| `atan(value: f64) -> f64` | The angle whose tangent is `value`, from -pi/2 to pi/2. |
| `atan2(y: f64, x: f64) -> f64` | The angle of the point (`x`, `y`) from the x axis, from -pi to pi, in the right quadrant. `y` comes first. |
| `sinh(value: f64) -> f64` | The hyperbolic sine. |
| `cosh(value: f64) -> f64` | The hyperbolic cosine. |
| `tanh(value: f64) -> f64` | The hyperbolic tangent. |
| `to_radians(degrees: f64) -> f64` | Degrees as radians. |
| `to_degrees(radians: f64) -> f64` | Radians as degrees. |
| `exp(value: f64) -> f64` | e raised to `value`; `exp(1.0)` is e. |
| `log(value: f64) -> f64` | The natural logarithm, in base e. Traps on zero or a negative number. |
| `log2(value: f64) -> f64` | The logarithm in base 2. Traps on zero or a negative number. |
| `log10(value: f64) -> f64` | The logarithm in base 10. Traps on zero or a negative number. |
| `cbrt(value: f64) -> f64` | The cube root, of a negative number too. |
| `hypot(a: f64, b: f64) -> f64` | The length of the hypotenuse, `sqrt(a*a + b*b)` without overflow on the way. |
| `floor(value: f64) -> f64` | The nearest whole number at or below `value`. |
| `ceil(value: f64) -> f64` | The nearest whole number at or above `value`. |
| `round(value: f64) -> f64` | The nearest whole number, halves away from zero. |
| `trunc(value: f64) -> f64` | `value` without its fraction. |
| `int_pow(base: i64, exponent: i64) -> i64` | `base` raised to a whole power, checked: `n.pow(2)`. Traps on overflow or a negative exponent. |
| `float_to_str(value: f64) -> str` | A float as its literal is written, `2.0`: `x.to_str()`. |
| `bool_to_str(value: bool) -> str` | `true` or `false` as text: `flag.to_str()`. |

### Text

| Built-in | What it does |
| --- | --- |
| `str_chars(text: str) -> Vec[str] effects [alloc]` | Each character as a string of its own. |
| `str_bytes(text: str) -> Vec[u8] effects [alloc]` | The UTF-8 bytes. |
| `str_lines(text: str) -> Vec[str] effects [alloc]` | The lines, without their line endings. A final line break adds no empty line. |
| `str_repeat(text: str, count: usize) -> str` | `text` written `count` times. |
| `str_reverse(text: str) -> str` | The characters in reverse order. |
| `str_pad_left(text: str, width: usize, fill: str) -> str` | `text` with `fill` added on the left until it is `width` characters. `fill` is one character. |
| `str_pad_right(text: str, width: usize, fill: str) -> str` | `text` with `fill` added on the right until it is `width` characters. `fill` is one character. |
| `str_trim_start(text: str) -> str` | `text` without leading whitespace. |
| `str_trim_end(text: str) -> str` | `text` without trailing whitespace. |
| `str_is_empty(text: str) -> bool` | Whether `text` has no characters. |
| `str_count(text: str, part: str) -> usize` | How many times `part` occurs, without overlap. Traps on an empty `part`. |
| `str_char_count(text: str) -> usize` | The number of characters; `.len` is the number of bytes. |
| `str_code_point(text: str) -> Option[u32]` | The code point of the first character, or `None` for an empty string. |
| `str_from_code_point(code: u32) -> Option[str]` | The one-character string for a code point, or `None` if it names no character. |
| `str_from_bytes(bytes: &[u8]) -> Option[str]` | Text from UTF-8 bytes, or `None` if they are not UTF-8. |
| `str_matches(text: str, pattern: str) -> bool` | Whether a regular expression matches anywhere in the text; `^` and `$` hold it to the ends. Write a backslash twice: `\\d+`. Takes time in proportion to the text, whatever the pattern. |
| `str_match_first(text: str, pattern: str) -> Option[str]` | The first match. |
| `str_match_all(text: str, pattern: str) -> Vec[str] effects [alloc]` | Every match, in order. |
| `str_match_groups(text: str, pattern: str) -> Option[Vec[str]] effects [alloc]` | The first match and then each `( )` group in it, empty for one that took no part. |
| `str_match_replace(text: str, pattern: str, with: str) -> str` | The text with every match replaced; in `with`, `$1` is a group, `$0` the match, `$$` a dollar sign. |

### Lists

| Built-in | What it does |
| --- | --- |
| `vec_sort[T: Ord](list: &mut [T]) -> void` | Sorts in place, smallest first. |
| `vec_sort_by[T](list: &mut [T], before: Fn[T, T, bool]) -> void` | Sorts in place by `before(a, b)`, which says whether `a` goes before `b`. Elements neither before the other keep their order. |
| `vec_reverse[T](list: &mut [T]) -> void` | Reverses in place. |
| `vec_swap[T](list: &mut [T], a: usize, b: usize) -> void` | Exchanges two elements. Traps out of range. |
| `vec_insert[T](list: Vec[T], index: usize, value: T) -> void effects [alloc]` | Inserts `value` before `index`; `index` may be the length. Traps past it. |
| `vec_remove[T](list: Vec[T], index: usize) -> T` | Removes and returns the element at `index`. Traps out of range. |
| `vec_clear[T](list: Vec[T]) -> void` | Removes every element. |
| `vec_extend[T](list: Vec[T], more: &[T]) -> void effects [alloc]` | Appends every element of `more`. |
| `vec_concat[T](list: &[T], more: &[T]) -> Vec[T] effects [alloc]` | A new list: `list` followed by `more`. |
| `vec_zip[A, B](list: &[A], other: &[B]) -> Vec[(A, B)] effects [alloc]` | Each element with the one at its position in `other`, `for (name, age) in names.zip(ages):`. Traps if the lists differ in length. |
| `vec_to_vec[T](list: &[T]) -> Vec[T] effects [alloc]` | A new list with the same elements: `xs[1 .. 3].to_vec()` copies a slice. |
| `vec_sorted[T: Ord](list: &[T]) -> Vec[T] effects [alloc]` | A new list, sorted smallest first. |
| `vec_reversed[T](list: &[T]) -> Vec[T] effects [alloc]` | A new list, in reverse order. |
| `vec_first[T](list: &[T]) -> Option[T]` | The first element, or `None` for an empty list. |
| `vec_last[T](list: &[T]) -> Option[T]` | The last element, or `None` for an empty list. |
| `vec_get[T](list: &[T], index: usize) -> Option[T]` | The element at `index`, or `None` out of range, where `list[index]` would trap. |
| `vec_index_of[T: Eq](list: &[T], value: T) -> Option[usize]` | Where `value` first occurs. |
| `vec_is_empty[T](list: &[T]) -> bool` | Whether the list has no elements. |
| `vec_sum[T: Num](list: &[T]) -> T` | The sum of the elements; zero for an empty list. Traps on integer overflow. |
| `vec_min[T: Ord](list: &[T]) -> Option[T]` | The smallest element, or `None` for an empty list. |
| `vec_max[T: Ord](list: &[T]) -> Option[T]` | The largest element, or `None` for an empty list. |
| `vec_count[T](list: &[T], test: Fn[T, bool]) -> usize` | How many elements `test` accepts. |
| `vec_of[T](value: T, count: usize) -> Vec[T] effects [alloc]` | A list of `count` copies of `value`: `vec_of(0, 10)`. |
| `range(start: i64, end: i64) -> Vec[i64] effects [alloc]` | The integers from `start` up to but not including `end`. |

### Maps

| Built-in | What it does |
| --- | --- |
| `map_of[K, V](keys: Vec[K], values: Vec[V]) -> Map[K, V] effects [alloc]` | A map from each key to the value at its position, as the literal `{k: v, ...}` writes it; a key given again takes the later value. Traps if the lists differ in length. |
| `map_keys[K, V](map: Map[K, V]) -> Vec[K] effects [alloc]` | The keys, in the order they were first set. |
| `map_values[K, V](map: Map[K, V]) -> Vec[V] effects [alloc]` | The values, in the order their keys were first set. |
| `map_entries[K, V](map: Map[K, V]) -> Vec[(K, V)] effects [alloc]` | Each key with its value, in the order the keys were first set: a list, to sort or filter. `for k, v in map:` walks them without one. |
| `map_get[K, V](map: Map[K, V], key: K) -> Option[V]` | The value for `key`, or `None` if it has none. |
| `map_has[K, V](map: Map[K, V], key: K) -> bool` | Whether the map has an entry for `key`. |
| `map_remove[K, V](map: Map[K, V], key: K) -> Option[V]` | Takes the entry for `key` out, and gives its value back, or `None` if there was none. |
| `map_is_empty[K, V](map: Map[K, V]) -> bool` | Whether the map has no entries. |
| `map_get_or[K, V](map: Map[K, V], key: K, fallback: V) -> V` | The value for `key`, or `fallback` if it has none. |
| `map_clear[K, V](map: Map[K, V]) -> void` | Removes every entry. |

### JSON

| Built-in | What it does |
| --- | --- |
| `to_json[T](value: T) -> str` | The value as compact JSON: a struct an object with its fields in declared order, a list an array, a map with text keys an object, `None` null and `Some(x)` x, `Ok(x)` `{"ok":x}` and `Err(e)` `{"err":e}`, an enum variant its name or `{"Name":x}`. Traps on a value JSON cannot hold: a function, a float that is not finite, a map with other keys. |
| `from_json[T](text: str) -> Result[T, str]` | JSON as a `T`, written with the type, `from_json[User](text)`: what `to_json` writes, read back. An unknown field is passed over, a missing one is `None` if the field is an `Option`. An `Err` says where: `items[2].price: expected a number, found "x"`. |
| `json_get(text: str, path: str) -> Option[str]` | What stands at a path in JSON text, `user.roles[0].name`, for picking out one thing: text as itself, anything else as JSON. |

### Asking an AI

| Built-in | What it does |
| --- | --- |
| `ask[T](prompt: str) -> Result[T, str] effects [ai, alloc]` | An AI's answer as a `T`, written with the type, `ask[Invoice](f"Read this invoice: {text}")`. The type tells it what to answer, and an answer that does not fit goes back once with why. `ask[str]` takes the answer as it is. The run says who is asked, `--allow ai:claude`; `--ai-replies FILE` keeps the answers and gives them again. |
| `ask_all[T](prompts: &[str]) -> Vec[Result[T, str]] effects [ai, alloc]` | The answer to each prompt, in order, asked a few at a time. |

### Notebook media

| Built-in | What it does |
| --- | --- |
| `show_media(title: str, mime: str, bytes: &[u8]) -> void` | Shows a file's bytes in a notebook as what `mime` names: a picture (`image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp`, `image/svg+xml`), sound (`audio/wav`, `audio/mpeg`, `audio/ogg`), video (`video/mp4`, `video/webm`), a 3D model to turn (`model/stl`, `model/obj`, `model/gltf-binary`), a document (`application/pdf`, `text/csv`, `text/tab-separated-values`, `application/json`, `text/plain`, `text/x-latex`, and Word, Excel, and PowerPoint by their full types), a graph of nodes and edges (`application/vnd.forgentex.graph+json`), or a page (`text/html`). Traps on another type, on bytes that are not of the type, and past 8 MB. `str_bytes(text)` gives the bytes of SVG, OBJ, or HTML written as text. |

### Option and Result

| Built-in | What it does |
| --- | --- |
| `option_unwrap[T](option: Option[T]) -> T` | The value inside. Traps on `None`; use `unwrap_or` or `?` where `None` is expected. |
| `option_expect[T](option: Option[T], message: str) -> T` | The value inside, or a trap that says `message`. |
| `option_map[T, U](option: Option[T], f: Fn[T, U]) -> Option[U]` | `f` applied to the value inside; `None` stays `None`. |
| `result_unwrap[T, E](result: Result[T, E]) -> T` | The `Ok` value. Traps on an `Err`; use `unwrap_or` or `?` where an error is expected. |
| `result_expect[T, E](result: Result[T, E], message: str) -> T` | The `Ok` value, or a trap that says `message`. |
| `result_map[T, U, E](result: Result[T, E], f: Fn[T, U]) -> Result[U, E]` | `f` applied to the `Ok` value; an `Err` stays as it is. |
| `result_map_err[T, E, F](result: Result[T, E], f: Fn[E, F]) -> Result[T, F]` | `f` applied to the error; an `Ok` stays as it is. |
| `result_ok[T, E](result: Result[T, E]) -> Option[T]` | The `Ok` value as an `Option`, dropping an error. |

### Program

| Built-in | What it does |
| --- | --- |
| `assert(condition: bool, message: str) -> void` | Traps with `message` when `condition` is false. |
| `panic(message: str) -> void` | Stops the program with `message`. |

## Built-ins typed by hand

The older built-ins below are typed inside the checker rather than declared
in the table; they behave the same way and are being moved to it.

### Text

| Function | Result | Notes |
| --- | --- | --- |
| `str_len(text)` | `usize` | Length in bytes. |
| `str_concat(a, b)` | `str` | |
| `str_slice(text, start, end)` | `str` | Byte offsets; traps off a character boundary. |
| `str_find(text, part)` | `Option[usize]` | Byte offset of the first match. |
| `str_contains(text, part)` | `bool` | |
| `str_starts_with(text, prefix)` | `bool` | |
| `str_ends_with(text, suffix)` | `bool` | |
| `str_split(text, separator)` | `Vec[str]` | Traps on an empty separator. |
| `str_trim(text)` | `str` | Removes leading and trailing whitespace. |
| `str_replace(text, from, to)` | `str` | Every occurrence; traps on an empty pattern. |
| `str_to_upper(text)`, `str_to_lower(text)` | `str` | Unicode case mapping; the length in bytes may change. |
| `str_to_int(text)` | `Option[i64]` | Optional sign, then digits; no surrounding whitespace. Out of range is `None`. |
| `str_to_float(text)` | `Option[f64]` | Decimal or exponent form; `inf` and `NaN` are `None`. |
| `int_to_str(value)` | `str` | |
| `vec_join(parts, separator)` | `str` | `parts` is a list of strings. |

Parsing answers with an `Option` rather than trapping, since text that is not
a number is an ordinary outcome. `ok_or` turns the `None` into a reason a `?`
can return:

```text
let count: i64 = field.trim().to_int().ok_or(f"not a number: {field}")?
```

To show values in text, a [format string](grammar_human_fgx.md),
`f"{count} items"`, is usually clearer than joining pieces.

### Option and Result

| Function | Result |
| --- | --- |
| `Some(value)`, `None` | an `Option` of what it holds |
| `Ok(value)`, `Ok()`, `Err(error)` | a `Result`; `Ok()` is a void success |
| `is_some(option)`, `is_none(option)` | `bool` |
| `is_ok(result)`, `is_err(result)` | `bool` |
| `unwrap_or(option_or_result, fallback)` | the payload, or `fallback` |
| `ok_or(option, error)` | `Result`: `Ok` with the payload, or `Err(error)` |

### Notebook output

| Function | Result | Notes |
| --- | --- | --- |
| `show(value)` | `void` | Displays a value: text, a table for records, lists, and maps, or JSON. See [notebooks](notebooks.md). |
| `markdown(text)` | `void` | Displays prose. |
| `bar_chart(title, labels, values)` | `void` | Displays one series of numbers as bars from zero. |
| `line_chart(title, labels, series)` | `void` | Displays one series, or a `Map[str, ...]` of up to eight, as lines. |

### Copies

| Function | Result | Notes |
| --- | --- | --- |
| `clone(value)` | the same type | A copy of an owned value; the original stays usable. Carries `alloc` when the value owns a list or a map. See [the ownership model](ownership_model.md). |

### Collections

| Function | Result | Notes |
| --- | --- | --- |
| `vec_new()` | `Vec[T]` | Prefer a list literal, `[]`, with a typed binding. |
| `push(list, value)` | `void` | Appends; changes the list. |
| `pop(list)` | `Option[T]` | Removes the last element. |
| `map_new()` | `Map[K, V]` | |
| `map_set(map, key, value)` | `void` | Inserts or replaces; changes the map. |

### Lists and functions

Each takes a list (`Vec[T]`, `[T; N]`, or `&[T]`) and calls the function it is
given — a function's name or a closure — once per element, in order:

| Function | Result | Notes |
| --- | --- | --- |
| `vec_map(list, f)` | `Vec[U]` | `f` is `Fn[T, U]`. Allocates. |
| `vec_filter(list, keep)` | `Vec[T]` | `keep` is `Fn[T, bool]`. Allocates. |
| `vec_any(list, test)` | `bool` | Stops at the first `true`. |
| `vec_all(list, test)` | `bool` | Stops at the first `false`. |
| `vec_find(list, test)` | `Option[T]` | The first element `test` accepts. |
| `vec_fold(list, initial, f)` | the accumulator | `f` takes the accumulator and an element and returns the accumulator. |
| `vec_contains(list, value)` | `bool` | |

```text
let high: Vec[i64] = scores.filter(|s: i64| s > limit).map(double)
let total: i64 = high.fold(0, |acc: i64, s: i64| acc + s)
```

A list function performs its function's effects: mapping a closure that reads
a file reads a file. `vec_map` and `vec_filter` grow a new list, so they carry
`alloc`, as `push` does. A closure captures what it uses by value and cannot
capture a mutable borrow.

## Native code

These run in the interpreter, the reference semantics. The C and Zig backends
lower only a bounded subset of text and collections; a program using the rest
is refused with a named `intrinsic:` blocker rather than lowered with a
different meaning.
