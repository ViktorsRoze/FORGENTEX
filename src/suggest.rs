//! "Did you mean": the name nearest a mistyped one, and the names other
//! languages use for things this one spells differently.
//!
//! A wrong guess at a name costs an agent a whole attempt: the error, a look
//! at the reference, a second try. Saying the right name in the error saves
//! that, so every "unknown" message that can name what was meant does.

/// How many single-character edits turn one word into another: an
/// insertion, a deletion, a replacement, or two neighbours swapped, which is
/// the commonest slip of all (`lable` for `label`).
pub fn edit_distance(left: &str, right: &str) -> usize {
    let (left, right) = (
        left.chars().collect::<Vec<_>>(),
        right.chars().collect::<Vec<_>>(),
    );
    // Three rows of the usual table: the one being filled and the two above.
    let mut above = vec![0; right.len() + 1];
    let mut row = (0..=right.len()).collect::<Vec<_>>();
    for i in 0..left.len() {
        let mut next = vec![i + 1; right.len() + 1];
        for j in 0..right.len() {
            let mut best = (row[j] + usize::from(left[i] != right[j]))
                .min(row[j + 1] + 1)
                .min(next[j] + 1);
            if i > 0 && j > 0 && left[i] == right[j - 1] && left[i - 1] == right[j] {
                best = best.min(above[j - 1] + 1);
            }
            next[j + 1] = best;
        }
        above = std::mem::replace(&mut row, next);
    }
    row[right.len()]
}

/// The candidate nearest `wanted`, if one is near enough to be what was
/// meant: within two edits, and within a third of the longer name's length,
/// so a short name is not "near" every other short name.
pub fn nearest<'a>(wanted: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    candidates
        .into_iter()
        .filter(|candidate| *candidate != wanted)
        .map(|candidate| (edit_distance(wanted, candidate), candidate))
        .filter(|(distance, candidate)| {
            *distance <= (wanted.len().max(candidate.len()) / 3).clamp(1, 2)
        })
        // The nearest, and of equally near ones the first in name order, so
        // the suggestion does not depend on the order candidates were given.
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(b.1)))
        .map(|(_, candidate)| candidate)
}

/// What a name from another language is called here, as a phrase to finish
/// "did you mean …": a method, a property, or a short instruction. The
/// second field says which receivers it applies to: `"text"`, `"list"`,
/// `"map"`, or `""` for any, including a plain call.
const FOREIGN: &[(&str, &str, &str)] = &[
    // Length is a property everywhere.
    ("len", "", "`.len`, a property read without parentheses"),
    ("length", "", "`.len`, a property read without parentheses"),
    ("size", "", "`.len`, a property read without parentheses"),
    // Lists.
    ("append", "list", "`push`"),
    ("add", "list", "`push`"),
    ("push_back", "list", "`push`"),
    ("includes", "list", "`contains`"),
    ("has", "list", "`contains`"),
    ("indexOf", "list", "`index_of`"),
    ("index", "list", "`index_of`"),
    ("find_index", "list", "`index_of`"),
    ("reduce", "list", "`fold`"),
    ("some", "list", "`any`"),
    ("every", "list", "`all`"),
    ("forEach", "list", "a `for` loop"),
    ("each", "list", "a `for` loop"),
    ("delete", "list", "`remove`"),
    ("empty", "", "`is_empty`"),
    ("isEmpty", "", "`is_empty`"),
    ("slice", "list", "a range index, `list[start .. end]`"),
    ("copy", "list", "`to_vec`"),
    (
        "enumerate",
        "list",
        "`for i, x in list:`, which binds the position",
    ),
    (
        "iter",
        "list",
        "`for x in list:`, which walks the list itself",
    ),
    (
        "zip",
        "list",
        "`for i, x in list:`, reading the other list at `i`",
    ),
    // Text.
    ("strip", "text", "`trim`"),
    ("lstrip", "text", "`trim_start`"),
    ("rstrip", "text", "`trim_end`"),
    ("upper", "text", "`to_upper`"),
    ("lower", "text", "`to_lower`"),
    ("toUpperCase", "text", "`to_upper`"),
    ("toLowerCase", "text", "`to_lower`"),
    ("to_uppercase", "text", "`to_upper`"),
    ("to_lowercase", "text", "`to_lower`"),
    ("startswith", "text", "`starts_with`"),
    ("startsWith", "text", "`starts_with`"),
    ("endswith", "text", "`ends_with`"),
    ("endsWith", "text", "`ends_with`"),
    ("includes", "text", "`contains`"),
    ("indexOf", "text", "`find`"),
    ("index", "text", "`find`"),
    ("substring", "text", "`slice`"),
    ("substr", "text", "`slice`"),
    ("parseInt", "text", "`to_int`"),
    ("parse_int", "text", "`to_int`"),
    ("parseFloat", "text", "`to_float`"),
    ("splitlines", "text", "`lines`"),
    ("code", "text", "`code_point`"),
    ("char_at", "text", "`text.chars()[i]`"),
    ("charAt", "text", "`text.chars()[i]`"),
    ("ord", "text", "`code_point`"),
    ("charCodeAt", "text", "`code_point`"),
    ("codePointAt", "text", "`code_point`"),
    ("concat", "text", "`+`, which joins two strings"),
    // Maps.
    ("put", "map", "`set`"),
    ("insert", "map", "`set`"),
    ("containsKey", "map", "`has`"),
    ("contains_key", "map", "`has`"),
    ("contains", "map", "`has`"),
    ("delete", "map", "`remove`"),
    (
        "items",
        "map",
        "`for key, value in map:`, which walks the map itself",
    ),
    (
        "entries",
        "map",
        "`for key, value in map:`, which walks the map itself",
    ),
    (
        "iter",
        "map",
        "`for key, value in map:`, which walks the map itself",
    ),
    // Any value.
    ("toString", "", "`to_str`"),
    ("to_string", "", "`to_str`"),
    // Plain calls.
    ("tg", "", "`tan`"),
    ("ctg", "", "`1.0 / tan(x)`"),
    ("cot", "", "`1.0 / tan(x)`"),
    ("arcsin", "", "`asin`"),
    ("arccos", "", "`acos`"),
    ("arctan", "", "`atan`"),
    ("arctg", "", "`atan`"),
    ("arctan2", "", "`atan2`"),
    ("lg", "", "`log10`"),
    ("PI", "", "`pi()`"),
    ("radians", "", "`to_radians`"),
    ("degrees", "", "`to_degrees`"),
    (
        "int",
        "call",
        "a cast, `i64(x)`, or `text.to_int()` to read a number from text",
    ),
    (
        "float",
        "call",
        "a cast, `f64(x)`, or `text.to_float()` to read a number from text",
    ),
    (
        "string",
        "call",
        "`x.to_str()` or a format string, f\"{x}\"",
    ),
    ("printf", "call", "`println` with a format string, f\"{x}\""),
    ("puts", "call", "`println`"),
    ("echo", "call", "`println`"),
    ("input", "call", "`read_line`"),
    ("ord", "call", "`text.code_point()`"),
    ("chr", "call", "`str_from_code_point(code)`"),
    ("char_from_code", "call", "`str_from_code_point(code)`"),
    ("fromCharCode", "call", "`str_from_code_point(code)`"),
    ("readline", "call", "`read_line`"),
    ("exit", "call", "returning a status from `main`"),
    ("error", "call", "`panic`, or return an `Err`"),
    ("raise", "call", "`panic`, or return an `Err`"),
];

/// What a foreign name is called here. `receiver` is `"text"`, `"list"`, or
/// `"map"` for a method on one, `"call"` for a plain call, and `""` when the
/// receiver is something else.
pub fn foreign_name(name: &str, receiver: &str) -> Option<&'static str> {
    FOREIGN
        .iter()
        .find(|(foreign, applies, _)| {
            *foreign == name && (applies.is_empty() || *applies == receiver)
        })
        .map(|(_, _, here)| *here)
}
