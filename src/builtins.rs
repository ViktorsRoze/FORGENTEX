//! The everyday built-in functions, declared in one table.
//!
//! Each built-in is a function header in Forgentex's own syntax, with its
//! type parameters, bounds, and effects, plus a line saying what it does. The
//! checker types a call from the header exactly as it types a call to a
//! function the program declares; the effects pass reads the header's effects;
//! the ownership rules read its parameter types; and `fgx builtins` and the
//! docs print the same table. A built-in added here is declared once, and
//! those readers cannot disagree about it.
//!
//! A program's own function, struct, or capsule of the same name is found
//! first: a built-in never takes a name away from a program.
//!
//! The older built-ins (`push`, `str_split`, `vec_map`, the `core_*` family)
//! are typed by hand in `typecheck.rs` and are not in this table yet.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::ast::FunctionDecl;

/// One built-in function.
#[derive(Clone, Debug)]
pub struct Builtin {
    /// The declaration the checker, effects, and ownership passes read.
    pub decl: FunctionDecl,
    /// The header as written, for listings.
    pub header: &'static str,
    /// Whether the built-in changes its first argument in place. That
    /// argument is then a place — a variable, a field, or an element — and is
    /// not moved by the call.
    pub mutates: bool,
    pub group: &'static str,
    pub doc: &'static str,
}

struct Row {
    header: &'static str,
    mutates: bool,
    doc: &'static str,
}

const fn reads(header: &'static str, doc: &'static str) -> Row {
    Row {
        header,
        mutates: false,
        doc,
    }
}

/// A built-in that changes its first argument where it is.
const fn changes(header: &'static str, doc: &'static str) -> Row {
    Row {
        header,
        mutates: true,
        doc,
    }
}

/// The table, by group. A header is what `fn` would declare; its body is
/// native code in `interp/intrinsics`.
const GROUPS: &[(&str, &[Row])] = &[
    (
        "Console",
        &[
            reads(
                "fn print[T: Show](value: T) -> void effects [io.write]",
                "Writes a value to standard output, as a format string renders it.",
            ),
            reads(
                "fn println[T: Show](value: T) -> void effects [io.write]",
                "Writes a value and a newline to standard output.",
            ),
            reads(
                "fn eprint[T: Show](value: T) -> void effects [io.write]",
                "Writes a value to standard error.",
            ),
            reads(
                "fn eprintln[T: Show](value: T) -> void effects [io.write]",
                "Writes a value and a newline to standard error.",
            ),
            reads(
                "fn read_line() -> Option[str] effects [io.read]",
                "The next line of standard input without its line ending, or `None` at the end.",
            ),
            reads(
                "fn read_input() -> str effects [io.read]",
                "Everything left on standard input.",
            ),
        ],
    ),
    (
        "Clock, environment, and random numbers",
        &[
            reads(
                "fn time_now_ms() -> i64 effects [clock.read]",
                "Milliseconds since the Unix epoch. A plain run's clock counts from 0, one per read, so a run repeats; `--live` reads the real one.",
            ),
            reads(
                "fn time_monotonic_ns() -> i64 effects [clock.read]",
                "Nanoseconds since the run started, on a clock that only moves forward, for measuring how long something takes. Counts like `time_now_ms` in a plain run.",
            ),
            reads(
                "fn time_format(ms: i64, layout: str) -> str",
                "An instant, in milliseconds since 1970 UTC, as text: `%Y-%m-%d %H:%M:%S` and `%L` milliseconds, `%a %A` weekday, `%b %B` month, `%j` day of the year, `%s` seconds since 1970, `%%`.",
            ),
            reads(
                "fn time_parse(text: str, layout: str) -> Option[i64]",
                "The instant a text names, read by the same layout, in UTC; `None` if it does not fit or is no real date.",
            ),
            reads(
                "fn time_sleep_ms(ms: i64) -> void effects [clock.read]",
                "Waits. A plain run does not: its clock moves on by `ms`.",
            ),
            reads(
                "fn env_get(name: str) -> Option[str] effects [env.read]",
                "The environment variable `name`, or `None` if it is unset. Only a `--live` run reads one, and only one it was granted, `--grant-env NAME`; any other traps.",
            ),
            reads(
                "fn random_int(low: i64, high: i64) -> i64 effects [random]",
                "A number from `low` up to, not including, `high`. The generator starts at seed 0, or the run's `--seed N`, so a run repeats.",
            ),
            reads(
                "fn random_float() -> f64 effects [random]",
                "A number from 0 up to, not including, 1.",
            ),
            reads(
                "fn random_seed(seed: i64) -> void effects [random]",
                "Restarts the generator at `seed`.",
            ),
        ],
    ),
    (
        "Files",
        &[
            reads(
                "fn read_file(path: str) -> Result[str, str] effects [fs.read]",
                "A file's text, or why it cannot be read, as `notes.txt: not found`. A run reaches files only when it is given them, `--allow fs.read` or `--allow fs.read:data`; without that the call stops it.",
            ),
            reads(
                "fn read_bytes(path: str) -> Result[Vec[u8], str] effects [fs.read, alloc]",
                "A file's bytes, or why it cannot be read.",
            ),
            reads(
                "fn write_file(path: str, text: str) -> Result[void, str] effects [fs.write]",
                "Writes a file, in place of what it held. Needs `--allow fs.write`.",
            ),
            reads(
                "fn write_bytes(path: str, bytes: &[u8]) -> Result[void, str] effects [fs.write]",
                "Writes a file's bytes, in place of what it held.",
            ),
            reads(
                "fn append_file(path: str, text: str) -> Result[void, str] effects [fs.write]",
                "Adds text at the end of a file, made if it is not there.",
            ),
            reads(
                "fn list_dir(path: str) -> Result[Vec[str], str] effects [fs.read, alloc]",
                "The names in a folder, sorted.",
            ),
            reads(
                "fn file_exists(path: str) -> bool effects [fs.read]",
                "Whether there is a file at `path`.",
            ),
            reads(
                "fn dir_exists(path: str) -> bool effects [fs.read]",
                "Whether there is a folder at `path`.",
            ),
            reads(
                "fn make_dir(path: str) -> Result[void, str] effects [fs.write]",
                "Makes a folder, and those above it. One that is there already is no error.",
            ),
            reads(
                "fn remove_file(path: str) -> Result[void, str] effects [fs.write]",
                "Removes a file; never a folder.",
            ),
        ],
    ),
    (
        "HTTP and programs",
        &[
            reads(
                "fn http_exchange(method: str, url: str, headers: Map[str, str], body: str) -> Result[Vec[str], str] effects [network.http, alloc]",
                "What `import std.http` is made of; use its `http_get`, `http_post_json`, and `http_request`. One request and its response, `[status, body, name, value, ...]`, following redirects. Needs `--allow net:HOST` for every host it reaches.",
            ),
            reads(
                "fn program_exchange(program: str, arguments: Vec[str], input: str) -> Result[Vec[str], str] effects [process.run, alloc]",
                "What `import std.process` is made of; use its `run_program`. Runs a program to its end: `[exit status, output, error output]`. No shell reads the arguments. Needs `--allow run:PROGRAM`; the program is given no environment variable that this run was not.",
            ),
        ],
    ),
    (
        "Numbers",
        &[
            reads(
                "fn abs[T: Num](value: T) -> T",
                "The absolute value. Traps on the most negative integer, which has none.",
            ),
            reads(
                "fn min[T: Ord](a: T, b: T) -> T",
                "The smaller of two numbers or strings.",
            ),
            reads(
                "fn max[T: Ord](a: T, b: T) -> T",
                "The larger of two numbers or strings.",
            ),
            reads(
                "fn clamp[T: Ord](value: T, low: T, high: T) -> T",
                "`value` kept between `low` and `high`. Traps if `low` is above `high`.",
            ),
            reads(
                "fn sqrt(value: f64) -> f64",
                "The square root. Traps on a negative number.",
            ),
            reads(
                "fn pow(base: f64, exponent: f64) -> f64",
                "`base` raised to `exponent`. Traps if the result is not a number.",
            ),
            reads(
                "fn pi() -> f64",
                "The ratio of a circle's circumference to its diameter, 3.141592653589793.",
            ),
            reads(
                "fn sin(radians: f64) -> f64",
                "The sine of an angle in radians.",
            ),
            reads(
                "fn cos(radians: f64) -> f64",
                "The cosine of an angle in radians.",
            ),
            reads(
                "fn tan(radians: f64) -> f64",
                "The tangent of an angle in radians.",
            ),
            reads(
                "fn asin(value: f64) -> f64",
                "The angle whose sine is `value`, from -pi/2 to pi/2. Traps outside -1 to 1.",
            ),
            reads(
                "fn acos(value: f64) -> f64",
                "The angle whose cosine is `value`, from 0 to pi. Traps outside -1 to 1.",
            ),
            reads(
                "fn atan(value: f64) -> f64",
                "The angle whose tangent is `value`, from -pi/2 to pi/2.",
            ),
            reads(
                "fn atan2(y: f64, x: f64) -> f64",
                "The angle of the point (`x`, `y`) from the x axis, from -pi to pi, in the right quadrant. `y` comes first.",
            ),
            reads(
                "fn sinh(value: f64) -> f64",
                "The hyperbolic sine.",
            ),
            reads(
                "fn cosh(value: f64) -> f64",
                "The hyperbolic cosine.",
            ),
            reads(
                "fn tanh(value: f64) -> f64",
                "The hyperbolic tangent.",
            ),
            reads(
                "fn to_radians(degrees: f64) -> f64",
                "Degrees as radians.",
            ),
            reads(
                "fn to_degrees(radians: f64) -> f64",
                "Radians as degrees.",
            ),
            reads(
                "fn exp(value: f64) -> f64",
                "e raised to `value`; `exp(1.0)` is e.",
            ),
            reads(
                "fn log(value: f64) -> f64",
                "The natural logarithm, in base e. Traps on zero or a negative number.",
            ),
            reads(
                "fn log2(value: f64) -> f64",
                "The logarithm in base 2. Traps on zero or a negative number.",
            ),
            reads(
                "fn log10(value: f64) -> f64",
                "The logarithm in base 10. Traps on zero or a negative number.",
            ),
            reads(
                "fn cbrt(value: f64) -> f64",
                "The cube root, of a negative number too.",
            ),
            reads(
                "fn hypot(a: f64, b: f64) -> f64",
                "The length of the hypotenuse, `sqrt(a*a + b*b)` without overflow on the way.",
            ),
            reads(
                "fn floor(value: f64) -> f64",
                "The nearest whole number at or below `value`.",
            ),
            reads(
                "fn ceil(value: f64) -> f64",
                "The nearest whole number at or above `value`.",
            ),
            reads(
                "fn round(value: f64) -> f64",
                "The nearest whole number, halves away from zero.",
            ),
            reads(
                "fn trunc(value: f64) -> f64",
                "`value` without its fraction.",
            ),
            reads(
                "fn int_pow(base: i64, exponent: i64) -> i64",
                "`base` raised to a whole power, checked: `n.pow(2)`. Traps on overflow or a negative exponent.",
            ),
            reads(
                "fn float_to_str(value: f64) -> str",
                "A float as its literal is written, `2.0`: `x.to_str()`.",
            ),
            reads(
                "fn bool_to_str(value: bool) -> str",
                "`true` or `false` as text: `flag.to_str()`.",
            ),
        ],
    ),
    (
        "Text",
        &[
            reads(
                "fn str_chars(text: str) -> Vec[str] effects [alloc]",
                "Each character as a string of its own.",
            ),
            reads(
                "fn str_bytes(text: str) -> Vec[u8] effects [alloc]",
                "The UTF-8 bytes.",
            ),
            reads(
                "fn str_lines(text: str) -> Vec[str] effects [alloc]",
                "The lines, without their line endings. A final line break adds no empty line.",
            ),
            reads(
                "fn str_repeat(text: str, count: usize) -> str",
                "`text` written `count` times.",
            ),
            reads(
                "fn str_reverse(text: str) -> str",
                "The characters in reverse order.",
            ),
            reads(
                "fn str_pad_left(text: str, width: usize, fill: str) -> str",
                "`text` with `fill` added on the left until it is `width` characters. `fill` is one character.",
            ),
            reads(
                "fn str_pad_right(text: str, width: usize, fill: str) -> str",
                "`text` with `fill` added on the right until it is `width` characters. `fill` is one character.",
            ),
            reads(
                "fn str_trim_start(text: str) -> str",
                "`text` without leading whitespace.",
            ),
            reads(
                "fn str_trim_end(text: str) -> str",
                "`text` without trailing whitespace.",
            ),
            reads(
                "fn str_is_empty(text: str) -> bool",
                "Whether `text` has no characters.",
            ),
            reads(
                "fn str_count(text: str, part: str) -> usize",
                "How many times `part` occurs, without overlap. Traps on an empty `part`.",
            ),
            reads(
                "fn str_char_count(text: str) -> usize",
                "The number of characters; `.len` is the number of bytes.",
            ),
            reads(
                "fn str_code_point(text: str) -> Option[u32]",
                "The code point of the first character, or `None` for an empty string.",
            ),
            reads(
                "fn str_from_code_point(code: u32) -> Option[str]",
                "The one-character string for a code point, or `None` if it names no character.",
            ),
            reads(
                "fn str_from_bytes(bytes: &[u8]) -> Option[str]",
                "Text from UTF-8 bytes, or `None` if they are not UTF-8.",
            ),
            reads(
                "fn str_matches(text: str, pattern: str) -> bool",
                "Whether a regular expression matches anywhere in the text; `^` and `$` hold it to the ends. Write a backslash twice: `\\\\d+`. Takes time in proportion to the text, whatever the pattern.",
            ),
            reads(
                "fn str_match_first(text: str, pattern: str) -> Option[str]",
                "The first match.",
            ),
            reads(
                "fn str_match_all(text: str, pattern: str) -> Vec[str] effects [alloc]",
                "Every match, in order.",
            ),
            reads(
                "fn str_match_groups(text: str, pattern: str) -> Option[Vec[str]] effects [alloc]",
                "The first match and then each `( )` group in it, empty for one that took no part.",
            ),
            reads(
                "fn str_match_replace(text: str, pattern: str, with: str) -> str",
                "The text with every match replaced; in `with`, `$1` is a group, `$0` the match, `$$` a dollar sign.",
            ),
        ],
    ),
    (
        "Lists",
        &[
            changes(
                "fn vec_sort[T: Ord](list: &mut [T]) -> void",
                "Sorts in place, smallest first.",
            ),
            changes(
                "fn vec_sort_by[T](list: &mut [T], before: Fn[T, T, bool]) -> void",
                "Sorts in place by `before(a, b)`, which says whether `a` goes before `b`. Elements neither before the other keep their order.",
            ),
            changes(
                "fn vec_reverse[T](list: &mut [T]) -> void",
                "Reverses in place.",
            ),
            changes(
                "fn vec_swap[T](list: &mut [T], a: usize, b: usize) -> void",
                "Exchanges two elements. Traps out of range.",
            ),
            changes(
                "fn vec_insert[T](list: Vec[T], index: usize, value: T) -> void effects [alloc]",
                "Inserts `value` before `index`; `index` may be the length. Traps past it.",
            ),
            changes(
                "fn vec_remove[T](list: Vec[T], index: usize) -> T",
                "Removes and returns the element at `index`. Traps out of range.",
            ),
            changes(
                "fn vec_clear[T](list: Vec[T]) -> void",
                "Removes every element.",
            ),
            changes(
                "fn vec_extend[T](list: Vec[T], more: &[T]) -> void effects [alloc]",
                "Appends every element of `more`.",
            ),
            reads(
                "fn vec_concat[T](list: &[T], more: &[T]) -> Vec[T] effects [alloc]",
                "A new list: `list` followed by `more`.",
            ),
            reads(
                "fn vec_zip[A, B](list: &[A], other: &[B]) -> Vec[(A, B)] effects [alloc]",
                "Each element with the one at its position in `other`, `for (name, age) in names.zip(ages):`. Traps if the lists differ in length.",
            ),
            reads(
                "fn vec_to_vec[T](list: &[T]) -> Vec[T] effects [alloc]",
                "A new list with the same elements: `xs[1 .. 3].to_vec()` copies a slice.",
            ),
            reads(
                "fn vec_sorted[T: Ord](list: &[T]) -> Vec[T] effects [alloc]",
                "A new list, sorted smallest first.",
            ),
            reads(
                "fn vec_reversed[T](list: &[T]) -> Vec[T] effects [alloc]",
                "A new list, in reverse order.",
            ),
            reads(
                "fn vec_first[T](list: &[T]) -> Option[T]",
                "The first element, or `None` for an empty list.",
            ),
            reads(
                "fn vec_last[T](list: &[T]) -> Option[T]",
                "The last element, or `None` for an empty list.",
            ),
            reads(
                "fn vec_get[T](list: &[T], index: usize) -> Option[T]",
                "The element at `index`, or `None` out of range, where `list[index]` would trap.",
            ),
            reads(
                "fn vec_index_of[T: Eq](list: &[T], value: T) -> Option[usize]",
                "Where `value` first occurs.",
            ),
            reads(
                "fn vec_is_empty[T](list: &[T]) -> bool",
                "Whether the list has no elements.",
            ),
            reads(
                "fn vec_sum[T: Num](list: &[T]) -> T",
                "The sum of the elements; zero for an empty list. Traps on integer overflow.",
            ),
            reads(
                "fn vec_min[T: Ord](list: &[T]) -> Option[T]",
                "The smallest element, or `None` for an empty list.",
            ),
            reads(
                "fn vec_max[T: Ord](list: &[T]) -> Option[T]",
                "The largest element, or `None` for an empty list.",
            ),
            reads(
                "fn vec_count[T](list: &[T], test: Fn[T, bool]) -> usize",
                "How many elements `test` accepts.",
            ),
            reads(
                "fn vec_of[T](value: T, count: usize) -> Vec[T] effects [alloc]",
                "A list of `count` copies of `value`: `vec_of(0, 10)`.",
            ),
            reads(
                "fn range(start: i64, end: i64) -> Vec[i64] effects [alloc]",
                "The integers from `start` up to but not including `end`.",
            ),
        ],
    ),
    (
        "Maps",
        &[
            reads(
                "fn map_of[K, V](keys: Vec[K], values: Vec[V]) -> Map[K, V] effects [alloc]",
                "A map from each key to the value at its position, as the literal `{k: v, ...}` writes it; a key given again takes the later value. Traps if the lists differ in length.",
            ),
            reads(
                "fn map_keys[K, V](map: Map[K, V]) -> Vec[K] effects [alloc]",
                "The keys, in the order they were first set.",
            ),
            reads(
                "fn map_values[K, V](map: Map[K, V]) -> Vec[V] effects [alloc]",
                "The values, in the order their keys were first set.",
            ),
            reads(
                "fn map_entries[K, V](map: Map[K, V]) -> Vec[(K, V)] effects [alloc]",
                "Each key with its value, in the order the keys were first set: a list, to sort or filter. `for k, v in map:` walks them without one.",
            ),
            reads(
                "fn map_get[K, V](map: Map[K, V], key: K) -> Option[V]",
                "The value for `key`, or `None` if it has none.",
            ),
            reads(
                "fn map_has[K, V](map: Map[K, V], key: K) -> bool",
                "Whether the map has an entry for `key`.",
            ),
            changes(
                "fn map_remove[K, V](map: Map[K, V], key: K) -> Option[V]",
                "Takes the entry for `key` out, and gives its value back, or `None` if there was none.",
            ),
            reads(
                "fn map_is_empty[K, V](map: Map[K, V]) -> bool",
                "Whether the map has no entries.",
            ),
            reads(
                "fn map_get_or[K, V](map: Map[K, V], key: K, fallback: V) -> V",
                "The value for `key`, or `fallback` if it has none.",
            ),
            changes(
                "fn map_clear[K, V](map: Map[K, V]) -> void",
                "Removes every entry.",
            ),
        ],
    ),
    (
        "JSON",
        &[
            reads(
            "fn to_json[T](value: T) -> str",
            "The value as compact JSON: a struct an object with its fields in declared order, a list an array, a map with text keys an object, `None` null and `Some(x)` x, `Ok(x)` `{\"ok\":x}` and `Err(e)` `{\"err\":e}`, an enum variant its name or `{\"Name\":x}`. Traps on a value JSON cannot hold: a function, a float that is not finite, a map with other keys.",
            ),
            reads(
                "fn from_json[T](text: str) -> Result[T, str]",
                "JSON as a `T`, written with the type, `from_json[User](text)`: what `to_json` writes, read back. An unknown field is passed over, a missing one is `None` if the field is an `Option`. An `Err` says where: `items[2].price: expected a number, found \"x\"`.",
            ),
            reads(
                "fn json_get(text: str, path: str) -> Option[str]",
                "What stands at a path in JSON text, `user.roles[0].name`, for picking out one thing: text as itself, anything else as JSON.",
            ),
        ],
    ),
    (
        "Asking an AI",
        &[
            reads(
                "fn ask[T](prompt: str) -> Result[T, str] effects [ai, alloc]",
                "An AI's answer as a `T`, written with the type, `ask[Invoice](f\"Read this invoice: {text}\")`. The type tells it what to answer, and an answer that does not fit goes back once with why. `ask[str]` takes the answer as it is. The run says who is asked, `--allow ai:claude`; `--ai-replies FILE` keeps the answers and gives them again.",
            ),
            reads(
                "fn ask_all[T](prompts: &[str]) -> Vec[Result[T, str]] effects [ai, alloc]",
                "The answer to each prompt, in order, asked a few at a time.",
            ),
        ],
    ),
    (
        "Notebook media",
        &[reads(
            "fn show_media(title: str, mime: str, bytes: &[u8]) -> void",
            "Shows a file's bytes in a notebook as what `mime` names: a picture (`image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp`, `image/svg+xml`), sound (`audio/wav`, `audio/mpeg`, `audio/ogg`), video (`video/mp4`, `video/webm`), a 3D model to turn (`model/stl`, `model/obj`, `model/gltf-binary`), a document (`application/pdf`, `text/csv`, `text/tab-separated-values`, `application/json`, `text/plain`, `text/x-latex`, and Word, Excel, and PowerPoint by their full types), a graph of nodes and edges (`application/vnd.forgentex.graph+json`), or a page (`text/html`). Traps on another type, on bytes that are not of the type, and past 8 MB. `str_bytes(text)` gives the bytes of SVG, OBJ, or HTML written as text.",
        )],
    ),
    (
        "Option and Result",
        &[
            reads(
                "fn option_unwrap[T](option: Option[T]) -> T",
                "The value inside. Traps on `None`; use `unwrap_or` or `?` where `None` is expected.",
            ),
            reads(
                "fn option_expect[T](option: Option[T], message: str) -> T",
                "The value inside, or a trap that says `message`.",
            ),
            reads(
                "fn option_map[T, U](option: Option[T], f: Fn[T, U]) -> Option[U]",
                "`f` applied to the value inside; `None` stays `None`.",
            ),
            reads(
                "fn result_unwrap[T, E](result: Result[T, E]) -> T",
                "The `Ok` value. Traps on an `Err`; use `unwrap_or` or `?` where an error is expected.",
            ),
            reads(
                "fn result_expect[T, E](result: Result[T, E], message: str) -> T",
                "The `Ok` value, or a trap that says `message`.",
            ),
            reads(
                "fn result_map[T, U, E](result: Result[T, E], f: Fn[T, U]) -> Result[U, E]",
                "`f` applied to the `Ok` value; an `Err` stays as it is.",
            ),
            reads(
                "fn result_map_err[T, E, F](result: Result[T, E], f: Fn[E, F]) -> Result[T, F]",
                "`f` applied to the error; an `Ok` stays as it is.",
            ),
            reads(
                "fn result_ok[T, E](result: Result[T, E]) -> Option[T]",
                "The `Ok` value as an `Option`, dropping an error.",
            ),
        ],
    ),
    (
        "Program",
        &[
            reads(
                "fn assert(condition: bool, message: str) -> void",
                "Traps with `message` when `condition` is false.",
            ),
            reads(
                "fn panic(message: str) -> void",
                "Stops the program with `message`.",
            ),
        ],
    ),
];

/// Every built-in in the table, in table order.
pub fn all() -> &'static [Builtin] {
    static TABLE: OnceLock<Vec<Builtin>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Vec::new();
        for (group, rows) in GROUPS {
            for row in *rows {
                let decl = crate::parser::parse_function_signature(row.header)
                    .unwrap_or_else(|error| panic!("built-in `{}`: {error}", row.header));
                table.push(Builtin {
                    decl,
                    header: row.header,
                    mutates: row.mutates,
                    group,
                    doc: row.doc,
                });
            }
        }
        table
    })
}

/// The built-in of this name, if the table declares one.
pub fn lookup(name: &str) -> Option<&'static Builtin> {
    static INDEX: OnceLock<HashMap<&'static str, &'static Builtin>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            all()
                .iter()
                .map(|builtin| (builtin.decl.name.as_str(), builtin))
                .collect()
        })
        .get(name)
        .copied()
}

/// A built-in called with a type written in brackets, `from_json[User]`, as
/// the call's name holds it: the built-in, and the type.
pub fn typed_call(name: &str) -> Option<(&'static str, crate::ast::Type)> {
    let (base, rest) = name.split_once('[')?;
    let base = TYPED_CALLS.iter().find(|known| **known == base)?;
    Some((base, crate::ast::Type::parse(rest.strip_suffix(']')?)))
}

/// The built-ins that are told a type rather than finding it.
pub const TYPED_CALLS: &[&str] = &["from_json", "ask", "ask_all"];

/// What a typed call takes and gives, for the type it is told.
pub fn typed_call_shape(base: &str, ty: crate::ast::Type) -> (crate::ast::Type, crate::ast::Type) {
    use crate::ast::Type;
    let text = Type::Primitive("str".to_string());
    let vec_of = |item: Type| Type::Generic {
        name: "Vec".to_string(),
        args: vec![item],
    };
    let result = Type::Generic {
        name: "Result".to_string(),
        args: vec![ty, text.clone()],
    };
    match base {
        "ask_all" => (vec_of(text), vec_of(result)),
        _ => (text, result),
    }
}

/// The everyday built-ins the checker still types by hand, for suggesting a
/// name; a test holds each to be one the checker knows.
pub const HAND_TYPED: &[&str] = &[
    "Some",
    "None",
    "Ok",
    "Err",
    "is_some",
    "is_none",
    "is_ok",
    "is_err",
    "unwrap_or",
    "ok_or",
    "clone",
    "push",
    "pop",
    "vec_new",
    "vec_join",
    "vec_map",
    "vec_filter",
    "vec_any",
    "vec_all",
    "vec_find",
    "vec_fold",
    "vec_contains",
    "map_new",
    "map_set",
    "str_len",
    "str_concat",
    "str_slice",
    "str_find",
    "str_contains",
    "str_starts_with",
    "str_ends_with",
    "str_split",
    "str_trim",
    "str_replace",
    "str_to_upper",
    "str_to_lower",
    "str_to_int",
    "str_to_float",
    "int_to_str",
    "show",
    "markdown",
    "bar_chart",
    "line_chart",
];

/// The bounds a built-in's type parameter may carry, and what each admits.
/// These are closed sets of built-in types, not traits a program implements.
pub const BOUNDS: &[(&str, &str)] = &[
    ("Show", "an integer, a float, a bool, or a string"),
    ("Ord", "an integer, a float, or a string"),
    ("Num", "an integer or a float"),
];

/// Whether `name` is one of the closed built-in bounds.
pub fn is_bound(name: &str) -> bool {
    BOUNDS.iter().any(|(bound, _)| *bound == name)
}

/// What a built-in bound admits, for a message.
pub fn bound_admits(name: &str) -> Option<&'static str> {
    BOUNDS
        .iter()
        .find(|(bound, _)| *bound == name)
        .map(|(_, admits)| *admits)
}

/// The built-ins whose name or group contains `filter`, or all of them.
pub fn matching(filter: Option<&str>) -> Vec<&'static Builtin> {
    let wanted = filter.map(str::to_ascii_lowercase);
    all()
        .iter()
        .filter(|builtin| match &wanted {
            Some(wanted) => {
                builtin.decl.name.contains(wanted.as_str())
                    || builtin.group.to_ascii_lowercase().contains(wanted.as_str())
            }
            None => true,
        })
        .collect()
}

/// A listing for a terminal: each group, then one line per built-in, its
/// header as it would be declared and what it does.
pub fn to_text(builtins: &[&Builtin]) -> String {
    let mut out = String::new();
    let mut group = "";
    for builtin in builtins {
        if builtin.group != group {
            if !group.is_empty() {
                out.push('\n');
            }
            group = builtin.group;
            out.push_str(&format!("{group}\n"));
        }
        out.push_str(&format!("  {}\n      {}\n", builtin.header, builtin.doc));
    }
    out
}

/// The listing as `forgentex.builtins.v1`.
pub fn to_json(builtins: &[&Builtin]) -> String {
    let rows = builtins
        .iter()
        .map(|builtin| {
            format!(
                "    {{\"name\": {}, \"group\": {}, \"signature\": {}, \"effects\": [{}], \"mutates_first_argument\": {}, \"doc\": {}}}",
                crate::json::string(&builtin.decl.name),
                crate::json::string(builtin.group),
                crate::json::string(builtin.header),
                builtin
                    .decl
                    .effects
                    .iter()
                    .map(|effect| crate::json::string(effect))
                    .collect::<Vec<_>>()
                    .join(", "),
                builtin.mutates,
                crate::json::string(builtin.doc)
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!("{{\n  \"schema\": \"forgentex.builtins.v1\",\n  \"builtins\": [\n{rows}\n  ]\n}}\n")
}

/// The table as the Markdown `docs/builtins.md` carries, so the reference
/// cannot drift from what the checker reads: a test compares them.
pub fn to_markdown() -> String {
    let mut out = String::new();
    let mut group = "";
    for builtin in all() {
        if builtin.group != group {
            if !group.is_empty() {
                out.push('\n');
            }
            group = builtin.group;
            out.push_str(&format!(
                "### {group}\n\n| Built-in | What it does |\n| --- | --- |\n"
            ));
        }
        out.push_str(&format!(
            "| `{}` | {} |\n",
            builtin.header.trim_start_matches("fn ").replace('|', r"\|"),
            builtin.doc
        ));
    }
    out
}
