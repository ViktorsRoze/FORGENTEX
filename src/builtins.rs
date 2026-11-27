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
        &[reads(
            "fn to_json[T](value: T) -> str",
            "The value as compact JSON: a struct an object with its fields in declared order, a list an array, a map with text keys an object, `None` null and `Some(x)` x, `Ok(x)` `{\"ok\":x}` and `Err(e)` `{\"err\":e}`, an enum variant its name or `{\"Name\":x}`. Traps on a value JSON cannot hold: a function, a float that is not finite, a map with other keys.",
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
    "map_get",
    "map_has",
    "map_remove",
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
