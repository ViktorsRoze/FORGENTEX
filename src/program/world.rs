//! What a built program reaches outside itself: files, web services, other
//! programs, the environment, dates, patterns, and reading JSON.
//!
//! What it may reach is said when it is built, with the `--allow` words of
//! `fgx run`, and is part of the program: whoever starts it cannot be asked,
//! and need not be. A program that uses something it is not given any of is
//! not built. The C for each is put in only where it is used.

use super::*;
use crate::regex::{Regex, Step as Move};

/// What a program is built to reach, each as `--allow` names it, without the
/// part before the `:`. An empty folder is every file.
#[derive(Clone, Debug, Default)]
pub struct Allowed {
    pub read: Vec<String>,
    pub write: Vec<String>,
    /// Hosts, `api.example.com` or `localhost:8080`.
    pub ask: Vec<String>,
    /// Environment variables.
    pub see: Vec<String>,
    /// Programs.
    pub run: Vec<String>,
}

impl Allowed {
    /// Each as `--allow` names it.
    pub fn words(&self) -> Vec<String> {
        let word = |name: &str, given: &str| match given {
            "" => name.to_string(),
            _ => format!("{name}:{given}"),
        };
        [
            ("fs.read", &self.read),
            ("fs.write", &self.write),
            ("net", &self.ask),
            ("run", &self.run),
            ("env", &self.see),
        ]
        .into_iter()
        .flat_map(|(name, given)| given.iter().map(move |given| word(name, given)))
        .collect()
    }
}

/// The parts of the runtime a program may need, in the order they stand in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Json,
    Files,
    Dates,
    Environment,
    Programs,
    Web,
    Patterns,
}

const ENVIRONMENT: &str = r#"
/* ---- The environment */

FGX bool fgx_env_get(fgx_str name, fgx_str *value) {
    bool may = false;
    for (const fgx_grant *grant = fgx_may_see; grant->at; grant++)
        may |= grant->len == name.len && !memcmp(grant->at, name.at, name.len);
    if (!may)
        fgx_trap("env_not_granted", "this program was not built to read the environment variable '%.*s'; build it with `--allow env:%.*s`", (int)name.len, name.at, (int)name.len, name.at);
    char *called = fgx_take(name.len + 1);
    memcpy(called, name.at, name.len);
    called[name.len] = 0;
#ifdef _WIN32
    wchar_t *wide = fgx_take((name.len + 1) * sizeof(wchar_t));
    MultiByteToWideChar(CP_UTF8, 0, called, -1, wide, (int)name.len + 1);
    SetLastError(0);
    DWORD size = GetEnvironmentVariableW(wide, NULL, 0);
    bool there = size || !GetLastError();
    if (there) {
        wchar_t *held = fgx_take(((size_t)size + 1) * sizeof(wchar_t));
        size = GetEnvironmentVariableW(wide, held, size + 1);
        int len = size ? WideCharToMultiByte(CP_UTF8, 0, held, (int)size, NULL, 0, NULL, NULL) : 0;
        char *at;
        *value = fgx_new_text((size_t)len, &at);
        if (len) WideCharToMultiByte(CP_UTF8, 0, held, (int)size, at, len, NULL, NULL);
        fgx_free(held);
    }
    fgx_free(wide);
#else
    const char *held = getenv(called);
    bool there = held && fgx_is_utf8((const uint8_t *)held, strlen(held));
    if (there) *value = fgx_copy_text(held, strlen(held));
#endif
    fgx_free(called);
    return there;
}
"#;

/// The built-ins this file makes, each with the word of `--allow` it needs.
pub(super) fn needs(name: &str) -> Option<&'static str> {
    Some(match name {
        "read_file" | "read_bytes" | "list_dir" | "file_exists" | "dir_exists" => "fs.read",
        "write_file" | "write_bytes" | "append_file" | "make_dir" | "remove_file" => "fs.write",
        "http_exchange" => "net",
        "program_exchange" => "run",
        "env_get" => "env",
        _ => return None,
    })
}

/// The others of this file.
pub(super) const FREE: &[&str] = &["time_format", "time_parse", "json_get"];

impl<'p> Builder<'p> {
    pub(super) fn part(&mut self, part: Part) {
        self.parts.insert(part);
        match part {
            Part::Programs => self.part(Part::Files),
            Part::Web => self.part(Part::Programs),
            _ => {}
        }
    }

    /// The runtime's parts that were asked for, and what the program may
    /// reach.
    pub(super) fn parts_code(&self) -> String {
        let mut out = String::new();
        let reaches = |part: &Part| !matches!(part, Part::Json | Part::Dates | Part::Patterns);
        if self.parts.iter().any(reaches) {
            out.push_str("\n/* ---- What this program was built to reach */\n\n");
            let allowed = &self.allowed;
            for (name, given) in [
                ("read", &allowed.read),
                ("write", &allowed.write),
                ("ask", &allowed.ask),
                ("see", &allowed.see),
                ("run", &allowed.run),
            ] {
                let mut rows = String::new();
                for given in given {
                    rows.push_str(&format!("{{{}, {}}}, ", c_string(given), given.len()));
                }
                out.push_str(&format!(
                    "static FGX_UNUSED const fgx_grant fgx_may_{name}[] = {{{rows}{{NULL, 0}}}};\n"
                ));
            }
        }
        for part in &self.parts {
            match part {
                Part::Json => {
                    let (depth, values) = crate::interp::JSON_LIMITS;
                    out.push_str(&format!(
                        "\n#define FGX_JSON_DEPTH {depth}\n#define FGX_JSON_VALUES {values}\n"
                    ));
                    out.push_str(include_str!("json.c"));
                }
                Part::Files => out.push_str(include_str!("files.c")),
                Part::Dates => out.push_str(include_str!("dates.c")),
                Part::Environment => out.push_str(ENVIRONMENT),
                Part::Programs => out.push_str(include_str!("processes.c")),
                Part::Web => out.push_str(include_str!("web.c")),
                Part::Patterns => {
                    out.push_str(&self.letters());
                    out.push_str(include_str!("patterns.c"));
                    out.push_str(&self.patterns.code);
                }
            }
        }
        out
    }

    /// Note that a function uses what the program was given none of.
    pub(super) fn require(&mut self, name: &str) {
        let Some(word) = needs(name) else { return };
        let allowed = &self.allowed;
        let (given, example) = match word {
            "fs.read" => (&allowed.read, "fs.read:FOLDER"),
            "fs.write" => (&allowed.write, "fs.write:FOLDER"),
            "net" => (&allowed.ask, "net:HOST"),
            "run" => (&allowed.run, "run:PROGRAM"),
            _ => (&allowed.see, "env:NAME"),
        };
        if given.is_empty() {
            let place = self.f.name.clone();
            let places = self.denied.entry(format!("--allow {example}")).or_default();
            places.insert(format!("`{name}` in {place}"));
        }
    }

    /// `from_json[T](text)`.
    pub(super) fn read_as(&mut self, ty: &Type, text_of: &'p Expr) -> Made<Val> {
        self.part(Part::Json);
        if self.has_fixed_array(ty, &mut BTreeSet::new()) {
            return Err(format!(
                "the built-in `from_json[{}]`, which reads a list of a fixed length",
                ty.to_human()
            ));
        }
        let ty = self.ty(ty)?;
        let val = self.expr(text_of, Some(&text()))?;
        let given = self.borrow(val)?;
        let result = Type::Generic {
            name: "Result".to_string(),
            args: vec![ty.clone(), text()],
        };
        let read = self.shapes.op(Op::Read, &ty)?;
        let (c, whole) = (self.shapes.c(&ty)?, self.shapes.c(&result)?);
        let (value, tree, why, out) = (
            self.fresh_name("t"),
            self.fresh_name("t"),
            self.fresh_name("t"),
            self.fresh_name("t"),
        );
        self.line(format!("{c} {value};"));
        self.line(format!("memset(&{value}, 0, sizeof {value});"));
        self.line(format!("fgx_json {tree};"));
        self.line(format!("fgx_str {why} = {{0}};"));
        self.line(format!("{whole} {out};"));
        self.line(format!(
            "bool {out}_read = fgx_read_json({given}, &{tree}, &{why});"
        ));
        self.line(format!("if ({out}_read) {{"));
        self.line(format!(
            "{out}_read = {read}(&{tree}, &{value}, NULL, &{why});"
        ));
        self.line(format!("fgx_forget(&{tree});"));
        self.line("}");
        self.line(format!(
            "if ({out}_read) {out} = ({whole}){{.tag = 0, .u.at0 = {value}}};"
        ));
        self.line("else {");
        if self.shapes.is_counted(&ty)? {
            let tag = self.shapes.tag(&ty)?;
            self.line(format!("drop_{tag}({value});"));
        }
        self.line(format!("{out} = ({whole}){{.tag = 1, .u.at1 = {why}}};"));
        self.line("}");
        self.owned_temp(out, &result)
    }

    /// Whether a type has a list of a fixed length in it, which a built
    /// program does not tell from any other.
    fn has_fixed_array(&self, ty: &Type, seen: &mut BTreeSet<String>) -> bool {
        match ty {
            Type::Array { .. } => true,
            Type::Slice { elem, .. } => self.has_fixed_array(elem, seen),
            Type::Named(_) | Type::Generic { .. } => {
                if !seen.insert(ty.to_agent()) {
                    return false;
                }
                let mut held = match ty {
                    Type::Generic { args, .. } => args.clone(),
                    _ => Vec::new(),
                };
                if let Some(decl) = self.program.struct_of(ty) {
                    held.extend(decl.fields.iter().map(|field| field.ty.clone()));
                }
                let name = match ty {
                    Type::Named(name) => name.as_str(),
                    _ => "",
                };
                let of_name = self.program.enums().filter(|decl| decl.name == name);
                held.extend(
                    of_name.flat_map(|decl| decl.variants.iter().filter_map(|v| v.payload.clone())),
                );
                held.iter().any(|ty| self.has_fixed_array(ty, seen))
            }
            _ => false,
        }
    }

    /// The built-ins of this file but for `from_json` and patterns. `None`
    /// for any other.
    pub(super) fn world(
        &mut self,
        name: &str,
        vals: &mut Vec<Val>,
        ret: &Type,
    ) -> Made<Option<Val>> {
        if needs(name).is_none() && !FREE.contains(&name) {
            return Ok(None);
        }
        self.require(name);
        let mut given = Vec::new();
        let types = vals.iter().map(|val| val.ty.clone()).collect::<Vec<_>>();
        for val in vals.drain(..) {
            given.push(self.hold(val)?);
        }
        let a = given.first().cloned().unwrap_or_default();
        let part = match name {
            "time_format" | "time_parse" => Part::Dates,
            "json_get" => Part::Json,
            "env_get" => Part::Environment,
            "program_exchange" => Part::Programs,
            "http_exchange" => Part::Web,
            _ => Part::Files,
        };
        self.part(part);
        let made = match name {
            "time_format" => Val::fresh(format!("fgx_time_format({a}, {})", given[1]), text()),
            "time_parse" => {
                let ms = self.temp(&number("i64"), "0")?;
                let call = format!("fgx_time_parse({a}, {}, &{ms})", given[1]);
                self.optional(&call, &ms, ret)?
            }
            "json_get" | "env_get" => {
                let found = self.temp(&text(), "{0}")?;
                let call = match name {
                    "json_get" => format!("fgx_json_get({a}, {}, &{found})", given[1]),
                    _ => format!("fgx_env_get({a}, &{found})"),
                };
                self.optional(&call, &found, ret)?
            }
            "file_exists" | "dir_exists" => {
                let folder = name == "dir_exists";
                Val::read(
                    self.temp(&Type::Bool, &format!("fgx_is_there({a}, {folder})"))?,
                    Type::Bool,
                )
            }
            "read_file" => {
                let found = self.temp(&text(), "{0}")?;
                self.outcome_of(ret, &found, |why| {
                    format!("fgx_read_file({a}, &{found}, {why})")
                })?
            }
            "write_file" | "append_file" => {
                let (from, append) = (&given[1], name == "append_file");
                self.outcome_of(ret, "(fgx_void)0", |why| {
                    format!("fgx_write_file({a}, {from}.at, {from}.len, {append}, {why})")
                })?
            }
            "write_bytes" => {
                let from = &given[1];
                self.outcome_of(ret, "(fgx_void)0", |why| {
                    format!("fgx_write_file({a}, {from} ? (const void *){from}->at : \"\", {from} ? {from}->len : 0, false, {why})")
                })?
            }
            "make_dir" => self.outcome_of(ret, "(fgx_void)0", |why| {
                format!("fgx_make_dir({a}, {why})")
            })?,
            "remove_file" => self.outcome_of(ret, "(fgx_void)0", |why| {
                format!("fgx_remove_file({a}, {why})")
            })?,
            "read_bytes" => {
                let tag = self.shapes.tag(&list_of(number("u8")))?;
                let out = self.fresh_name("b");
                self.line(format!("fgx_buffer {out};"));
                self.helper("lib_bytes_of", BYTES_OF, &[("L", &tag)]);
                self.outcome_of(ret, &format!("lib_bytes_of(&{out})"), |why| {
                    format!("fgx_read_whole({a}, &{out}, {why})")
                })?
            }
            "list_dir" => {
                let tag = self.shapes.tag(&list_of(text()))?;
                let (names, count) = (self.fresh_name("n"), self.fresh_name("n"));
                self.line(format!("fgx_str *{names};"));
                self.line(format!("size_t {count};"));
                self.helper("lib_texts", TEXTS, &[("L", &tag)]);
                self.outcome_of(ret, &format!("lib_texts({names}, {count})"), |why| {
                    format!("fgx_list_dir({a}, &{names}, &{count}, {why})")
                })?
            }
            "program_exchange" => {
                let tag = self.shapes.tag(&types[1])?;
                let (list, input) = (&given[1], &given[2]);
                self.helper("lib_texts", TEXTS, &[("L", &tag)]);
                self.helper("lib_run_program", RUN_PROGRAM, &[("L", &tag)]);
                let found = self.temp(&types[1], "NULL")?;
                self.outcome_of(ret, &found, |why| {
                    format!("lib_run_program({a}, {list}, {input}, &{found}, {why})")
                })?
            }
            _ => {
                let (url, headers, body) = (&given[1], &given[2], &given[3]);
                let (map, tag) = (
                    self.shapes.tag(&types[2])?,
                    self.shapes.tag(&list_of(text()))?,
                );
                self.helper("lib_texts", TEXTS, &[("L", &tag)]);
                self.helper("lib_http", HTTP, &[("L", &tag), ("M", &map)]);
                let found = self.temp(&list_of(text()), "NULL")?;
                self.outcome_of(ret, &found, |why| {
                    format!("lib_http({a}, {url}, {headers}, {body}, &{found}, {why})")
                })?
            }
        };
        Ok(Some(made))
    }

    /// An `Option` from a call that says whether it filled `value` in.
    fn optional(&mut self, call: &str, value: &str, ret: &Type) -> Made<Val> {
        let got = self.temp(&Type::Bool, call)?;
        let (some, none) = self.option_codes(ret, value)?;
        self.made(&format!("({got} ? {some} : {none})"), ret)
    }

    /// A `Result` from a call that gives true, or false and why.
    fn outcome_of(
        &mut self,
        ret: &Type,
        value: &str,
        call: impl FnOnce(&str) -> String,
    ) -> Made<Val> {
        let why = self.temp(&text(), "{0}")?;
        let good = self.temp(&Type::Bool, &call(&format!("&{why}")))?;
        let c = self.shapes.c(ret)?;
        self.made(
            &format!("({good} ? ({c}){{.tag = 0, .u.at0 = {value}}} : ({c}){{.tag = 1, .u.at1 = {why}}})"),
            ret,
        )
    }

    // ---- Patterns

    /// `text.matches("[a-z]+")` and its family: the pattern becomes a table
    /// of steps here.
    pub(super) fn pattern(&mut self, name: &str, args: &'p [Expr], ret: &Type) -> Made<Val> {
        let written = match args.get(1) {
            Some(Expr::String(pattern)) => Some(pattern),
            Some(Expr::Var(name)) if self.local(name).is_none() => {
                match self.program.find_const(name).map(|decl| &decl.expr) {
                    Some(Expr::String(pattern)) => Some(pattern),
                    _ => None,
                }
            }
            _ => None,
        };
        let written = written.ok_or_else(|| {
            format!(
                "the built-in `{name}` with a pattern that is not written in the call or a const"
            )
        })?;
        let regex = Regex::new(written)?;
        self.part(Part::Patterns);
        let (table, groups) = self.pattern_table(written, &regex);
        let mut items = vec![(&args[0], Some(text()))];
        items.extend(args.get(2).map(|with| (with, Some(text()))));
        let mut held = Vec::new();
        for val in self.values(&items)? {
            held.push(self.hold(val)?);
        }
        let given = held[0].clone();
        if name == "str_match_replace" {
            let code = format!("fgx_match_replace({given}, &{table}, {})", held[1]);
            return Ok(Val::fresh(code, ret.clone()));
        }
        let tag = self.shapes.tag(&list_of(text()))?;
        if name == "str_match_all" {
            self.helper("lib_match_all", MATCH_ALL, &[("L", &tag)]);
            return Ok(Val::fresh(
                format!("lib_match_all({given}, &{table})"),
                ret.clone(),
            ));
        }
        let spans = self.fresh_name("n");
        self.line(format!("size_t {spans}[{}];", groups * 2));
        let found = self.temp(
            &Type::Bool,
            &format!("fgx_matches({given}, &{table}, {spans})"),
        )?;
        let value = match name {
            "str_matches" => return Ok(Val::read(found, Type::Bool)),
            "str_match_first" => format!("fgx_span({given}, {spans})"),
            _ => {
                self.helper("lib_groups", GROUPS, &[("L", &tag)]);
                format!("lib_groups({given}, {spans}, {groups})")
            }
        };
        let (some, none) = self.option_codes(ret, &value)?;
        self.made(&format!("({found} ? {some} : {none})"), ret)
    }

    /// The C table of a pattern, made once, and how many groups it has, the
    /// whole match included.
    fn pattern_table(&mut self, written: &str, regex: &Regex) -> (String, usize) {
        let groups = regex.groups();
        if let Some(name) = self.patterns.named.get(written) {
            return (name.clone(), groups);
        }
        let name = format!("fgx_pattern_{}", self.patterns.named.len() + 1);
        let (mut steps, mut classes) = (String::new(), String::new());
        let mut count = 0;
        for step in regex.steps() {
            let (op, a, b) = match step {
                Move::Char(ch) => ("CHAR", u32::from(*ch), 0),
                Move::Any => ("ANY", 0, 0),
                Move::Class(class) => {
                    let at = count;
                    count += 1;
                    let kinds = class.kinds.iter().fold(0, |all, (kind, wanted)| {
                        let bit = match kind {
                            'd' => 0,
                            'w' => 1,
                            _ => 2,
                        };
                        self.patterns.letters |= *kind == 'w';
                        all | 1 << (bit + if *wanted { 0 } else { 3 })
                    });
                    let ranges = class.ranges.iter();
                    let ranges = ranges
                        .map(|(low, high)| format!("{{{},{}}}", u32::from(*low), u32::from(*high)))
                        .collect::<Vec<_>>();
                    let table = match ranges.is_empty() {
                        true => "NULL".to_string(),
                        false => {
                            let table = format!("{name}_{at}");
                            self.patterns.code.push_str(&format!(
                                "static const uint32_t {table}[][2] = {{{}}};\n",
                                ranges.join(",")
                            ));
                            table
                        }
                    };
                    classes.push_str(&format!(
                        "{{{table}, {}, {kinds}, {}}}, ",
                        class.ranges.len(),
                        class.negated
                    ));
                    ("CLASS", at, 0)
                }
                Move::Start => ("START", 0, 0),
                Move::End => ("END", 0, 0),
                Move::WordEdge(wanted) => {
                    self.patterns.letters = true;
                    ("EDGE", u32::from(*wanted), 0)
                }
                Move::Split(first, second) => ("SPLIT", *first as u32, *second as u32),
                Move::Jump(to) => ("JUMP", *to as u32, 0),
                Move::Save(slot) => ("SAVE", *slot as u32, 0),
                Move::Done => ("DONE", 0, 0),
            };
            steps.push_str(&format!("{{FGX_{op}, {a}, {b}}}, "));
        }
        let (fold, lines) = regex.flags();
        self.patterns.fold |= fold;
        let own = match classes.is_empty() {
            true => "NULL".to_string(),
            false => {
                self.patterns.code.push_str(&format!(
                    "static const fgx_class {name}_classes[] = {{{classes}}};\n"
                ));
                format!("{name}_classes")
            }
        };
        self.patterns.code.push_str(&format!(
            "static const fgx_step {name}_steps[] = {{{steps}}};\nstatic const fgx_pattern {name} = {{{name}_steps, {own}, {}, {groups}, {fold}, {lines}}}; /* {} */\n",
            regex.steps().len(),
            written.replace("*/", "* /").replace("/*", "/ *").escape_default()
        ));
        self.patterns
            .named
            .insert(written.to_string(), name.clone());
        (name, groups)
    }

    /// The characters `\w` is, and the pairs `(?i)` takes for one; as good as
    /// empty where no pattern asks.
    fn letters(&self) -> String {
        let all = || (0..=0x10ffff).filter_map(char::from_u32);
        let words = match self.patterns.letters {
            true => text_case::ranges(
                &all()
                    .filter(|ch| ch.is_alphanumeric())
                    .map(u32::from)
                    .collect::<Vec<_>>(),
            ),
            false => "{0,0}".to_string(),
        };
        let pairs = |to: fn(char) -> Option<char>| match self.patterns.fold {
            true => all()
                .filter_map(|ch| Some((ch, to(ch)?)).filter(|(from, to)| from != to))
                .map(|(from, to)| format!("{{{},{}}},", u32::from(from), u32::from(to)))
                .collect(),
            false => "{0,0}".to_string(),
        };
        format!(
            "\nstatic const uint32_t fgx_letters[][2] = {{{words}}};\nstatic const uint32_t fgx_to_lower[][2] = {{{}}};\nstatic const uint32_t fgx_to_upper[][2] = {{{}}};\n",
            pairs(|ch| ch.to_lowercase().next()),
            pairs(|ch| ch.to_uppercase().next())
        )
    }
}

/// The patterns a program has, by how they are written.
#[derive(Default)]
pub(super) struct Patterns {
    named: BTreeMap<String, String>,
    code: String,
    letters: bool,
    fold: bool,
}

const BYTES_OF: &str = r#"
FGX @L@ lib_bytes_of(fgx_buffer *from) {
    @L@ bytes = new_@L@(from->len);
    if (from->len) { memcpy(bytes->at, from->at + sizeof(fgx_chars), from->len); bytes->len = from->len; }
    fgx_free(from->at);
    return bytes;
}
"#;

const TEXTS: &str = r#"
FGX @L@ lib_texts(fgx_str *from, size_t count) {
    @L@ list = new_@L@(count);
    for (size_t at = 0; at < count; at++) list->at[list->len++] = from[at];
    fgx_free(from);
    return list;
}
"#;

const RUN_PROGRAM: &str = r#"
FGX bool lib_run_program(fgx_str program, @L@ arguments, fgx_str input, @L@ *found, fgx_str *why) {
    size_t count = len_@L@(arguments) + 1;
    fgx_str *words = fgx_take(count * sizeof(fgx_str)), *parts = fgx_take(3 * sizeof(fgx_str));
    words[0] = program;
    for (size_t at = 1; at < count; at++) words[at] = arguments->at[at - 1];
    bool ran = fgx_run_program(words, count, input, parts, why);
    fgx_free(words);
    if (ran) *found = lib_texts(parts, 3);
    else fgx_free(parts);
    return ran;
}
"#;

const HTTP: &str = r#"
FGX bool lib_http(fgx_str method, fgx_str url, @M@ headers, fgx_str body, @L@ *found, fgx_str *why) {
    fgx_texts named = {0}, parts;
    for (size_t at = 0; at < len_@M@(headers); at++) {
        fgx_add_text(&named, keep_str(headers->at[at].key));
        fgx_add_text(&named, keep_str(headers->at[at].value));
    }
    if (!fgx_http(method, url, named, body, &parts, why)) return false;
    *found = lib_texts(parts.at, parts.count);
    return true;
}
"#;

const MATCH_ALL: &str = r#"
FGX @L@ lib_match_all(fgx_str text, const fgx_pattern *pattern) {
    @L@ found = NULL;
    fgx_matcher in;
    size_t *spans = fgx_take(pattern->groups * 2 * sizeof(size_t));
    fgx_begin_match(&in, pattern);
    for (size_t from = 0; from <= text.len && fgx_find_match(&in, text, from, spans); from = fgx_past(text, spans))
        push_@L@(&found, fgx_span(text, spans));
    fgx_end_match(&in);
    fgx_free(spans);
    return found;
}
"#;

const GROUPS: &str = r#"
FGX @L@ lib_groups(fgx_str text, const size_t *spans, size_t groups) {
    @L@ found = new_@L@(groups);
    for (size_t at = 0; at < groups; at++) found->at[found->len++] = fgx_span(text, spans + at * 2);
    return found;
}
"#;
