//! The built-ins a program can use, each doing what the interpreter's does
//! and stopping with the same words. A name that has no arm here is refused
//! by name.

use std::sync::OnceLock;

use super::*;

/// The headers of the built-ins the checker types by hand; the rest have
/// theirs in `builtins.rs`.
const HAND: &[&str] = &[
    "fn push[T](list: Vec[T], item: T) -> void",
    "fn pop[T](list: Vec[T]) -> Option[T]",
    "fn map_set[K, V](map: Map[K, V], key: K, value: V) -> void",
    "fn vec_new[T]() -> Vec[T]",
    "fn map_new[K, V]() -> Map[K, V]",
    "fn vec_join(parts: Vec[str], separator: str) -> str",
    "fn vec_map[T, U](list: Vec[T], f: Fn[T, U]) -> Vec[U]",
    "fn vec_filter[T](list: Vec[T], f: Fn[T, bool]) -> Vec[T]",
    "fn vec_any[T](list: Vec[T], f: Fn[T, bool]) -> bool",
    "fn vec_all[T](list: Vec[T], f: Fn[T, bool]) -> bool",
    "fn vec_find[T](list: Vec[T], f: Fn[T, bool]) -> Option[T]",
    "fn vec_fold[T, A](list: Vec[T], start: A, f: Fn[A, T, A]) -> A",
    "fn vec_contains[T](list: Vec[T], item: T) -> bool",
    "fn is_some[T](option: Option[T]) -> bool",
    "fn is_none[T](option: Option[T]) -> bool",
    "fn ok_or[T, E](option: Option[T], error: E) -> Result[T, E]",
    "fn str_len(text: str) -> usize",
    "fn str_concat(text: str, more: str) -> str",
    "fn str_slice(text: str, start: usize, end: usize) -> str",
    "fn str_find(text: str, part: str) -> Option[usize]",
    "fn str_contains(text: str, part: str) -> bool",
    "fn str_starts_with(text: str, part: str) -> bool",
    "fn str_ends_with(text: str, part: str) -> bool",
    "fn str_split(text: str, separator: str) -> Vec[str]",
    "fn str_trim(text: str) -> str",
    "fn str_replace(text: str, from: str, to: str) -> str",
    "fn str_to_upper(text: str) -> str",
    "fn str_to_lower(text: str) -> str",
    "fn str_to_int(text: str) -> Option[i64]",
    "fn str_to_float(text: str) -> Option[f64]",
];

fn header(name: &str) -> Option<&'static FunctionDecl> {
    static BY_NAME: OnceLock<HashMap<String, FunctionDecl>> = OnceLock::new();
    let hand = BY_NAME.get_or_init(|| {
        let parsed = HAND.iter().map(|header| {
            crate::parser::parse_function_signature(header).expect("a header is a signature")
        });
        parsed.map(|decl| (decl.name.clone(), decl)).collect()
    });
    let table = || crate::builtins::lookup(name).map(|builtin| &builtin.decl);
    hand.get(name).or_else(table)
}

/// Whether a built-in changes its first argument where it is.
fn mutates(name: &str) -> bool {
    matches!(name, "push" | "pop" | "map_set")
        || crate::builtins::lookup(name).is_some_and(|builtin| builtin.mutates)
}

/// The place a built-in changes: a C pointer to it, its type, and how the
/// program wrote it.
pub(super) struct Changed {
    to: String,
    ty: Type,
    text: String,
}

impl<'p> Builder<'p> {
    pub(super) fn builtin(
        &mut self,
        name: &str,
        call: &'p Expr,
        args: &'p [Expr],
        want: Option<&Type>,
    ) -> Made<Val> {
        match (name, args) {
            ("Some" | "None" | "Ok" | "Err", _) => return self.outcome(name, call, args, want),
            ("section_text" | "section_bytes", [Expr::String(id)]) => {
                return self.section(name, id);
            }
            ("clone", [value]) => {
                let val = self.expr(value, want)?;
                let ty = val.ty.clone();
                return Ok(Val::fresh(self.take(val)?, ty));
            }
            ("unwrap_or", [holder, fallback]) => return self.unwrap_or(holder, fallback, want),
            ("is_ok" | "is_err", [result]) => {
                let val = self.expr(result, None)?;
                let result = self.borrow(val)?;
                let at = usize::from(name == "is_err");
                return Ok(Val::read(format!("({result}.tag == {at})"), Type::Bool));
            }
            ("int_to_str", [value]) => {
                let val = self.expr(value, None)?;
                return self.shown(val);
            }
            ("print" | "println" | "eprint" | "eprintln", [value]) => {
                let val = self.expr(value, None)?;
                let shown = match is_text(&val.ty) {
                    true => val,
                    false => self.shown(val)?,
                };
                let shown = self.borrow(shown)?;
                let (line, error) = (name.ends_with("ln"), name.starts_with('e'));
                self.line(format!("fgx_say({shown}, {line}, {error});"));
                return Ok(Val::void());
            }
            _ => {}
        }
        if let (Some(("from_json", ty)), [source]) = (crate::builtins::typed_call(name), args) {
            return self.read_as(&ty, source);
        }
        let Some(decl) = header(name) else {
            return Err(format!("the built-in `{name}`"));
        };
        if name.starts_with("str_match") {
            let ret = plain(&decl.ret);
            return self.pattern(name, args, &ret);
        }
        let is_world = world::needs(name).is_some() || world::FREE.contains(&name);
        if !COVERED.contains(&name) && !is_world {
            return Err(format!("the built-in `{name}`"));
        }
        let (_, params, ret) = self.bound_to(decl, args, want)?;
        let (mut changed, mut rest) = (None, args);
        let mut types = params.as_slice();
        if mutates(name) {
            let (first, others) = args.split_first().ok_or("a change of nothing")?;
            changed = Some((self.place(first)?, first));
            (rest, types) = (others, &params[1..]);
        }
        let wanted = rest.iter().zip(types.iter().cloned().map(Some));
        let mut vals = self.values(&wanted.collect::<Vec<_>>())?;
        let changed = match changed {
            Some((place, first)) => {
                // What was read of the place is read before it changes.
                for (val, arg) in vals.iter_mut().zip(rest) {
                    if root_of(arg).is_some() && root_of(arg) == root_of(first) {
                        *val = self.settle(val.clone(), true)?;
                    }
                }
                Some(Changed {
                    to: self.pointer(&place)?,
                    ty: place.ty.clone(),
                    text: crate::format::format_expr(first),
                })
            }
            None => None,
        };
        self.library(name, changed, vals, &ret)
    }

    /// `Some(x)`, `None`, `Ok(x)`, or `Err(e)`.
    fn outcome(
        &mut self,
        name: &str,
        call: &Expr,
        args: &'p [Expr],
        want: Option<&Type>,
    ) -> Made<Val> {
        let ty = match want {
            Some(ty) => ty.clone(),
            None => {
                let held = args.first().and_then(|arg| self.type_of(arg));
                let held = held.map_or(Type::Void, |ty| closed(&ty));
                // The side that is not made here has no type of its own.
                let own = |name: &str, args: Vec<Type>| Type::Generic {
                    name: name.to_string(),
                    args,
                };
                match name {
                    "Some" => option_of(held),
                    "Ok" => own("Result", vec![held, Type::Void]),
                    "Err" => own("Result", vec![Type::Void, held]),
                    _ => self
                        .found(call)
                        .filter(|ty| !is_open(ty))
                        .ok_or("a `None` of unknown type")?,
                }
            }
        };
        let (_, variant) = self.variant(&ty, name)?;
        let held = match (args, variant.held) {
            ([arg], Some(held)) => Some(self.expr(arg, Some(&held))?),
            ([], Some(Type::Void)) => Some(Val::void()),
            _ => None,
        };
        self.make_variant(&ty, name, held)
    }

    fn unwrap_or(
        &mut self,
        holder: &'p Expr,
        fallback: &'p Expr,
        want: Option<&Type>,
    ) -> Made<Val> {
        let held = |ty: &Type| match ty {
            Type::Generic { name, args } if name == "Option" || name == "Result" => {
                args.first().cloned()
            }
            _ => None,
        };
        let ty = self.type_of(holder);
        let ty = ty.as_ref().and_then(held).filter(|ty| !is_open(ty));
        let ty = match ty.or_else(|| want.cloned()) {
            Some(ty) => ty,
            None => closed(&self.type_of(fallback).ok_or("a fallback of unknown type")?),
        };
        let vals = self.values(&[(holder, None), (fallback, Some(ty.clone()))])?;
        let [holder, fallback] = two(vals);
        let good =
            usize::from(matches!(&holder.ty, Type::Generic { name, .. } if name == "Option"));
        let (holder, fallback) = (self.hold(holder)?, self.hold(fallback)?);
        let code = format!("({holder}.tag == {good} ? {holder}.u.at{good} : {fallback})");
        Ok(Val::read(code, ty))
    }

    /// Text the program's own file carries, or its bytes.
    fn section(&mut self, name: &str, id: &str) -> Made<Val> {
        let item = self.program.items.iter();
        let item = item
            .into_iter()
            .find(|item| crate::ast::item_node_id(item) == id)
            .ok_or_else(|| format!("the section {id}"))?;
        let bytes = match item {
            crate::ast::Item::Data(section) => {
                let text = section.content.join("\n");
                match name {
                    "section_text" => text.into_bytes(),
                    _ => format!("{text}\n").into_bytes(),
                }
            }
            crate::ast::Item::Blob(section) => match &section.payload {
                crate::ast::BlobPayload::Inline(lines) => {
                    crate::section::decode_base64(&lines.join(""))?
                }
                crate::ast::BlobPayload::Store(_) => {
                    return Err(format!("{id}, whose bytes are in a file of their own"));
                }
            },
            _ => return Err(format!("the section {id}")),
        };
        if name == "section_text" {
            let text_of =
                String::from_utf8(bytes).map_err(|_| format!("{id}, which is no text"))?;
            return Ok(Val::read(text_literal(&text_of), text()));
        }
        let ty = list_of(number("u8"));
        let tag = self.shapes.tag(&ty)?;
        let numbers = bytes.iter().map(u8::to_string).collect::<Vec<_>>();
        let held = self.fresh_name("d");
        let count = bytes.len();
        if count == 0 {
            return Ok(Val::read("NULL", ty));
        }
        self.line(format!(
            "static const uint8_t {held}[] = {{{}}};",
            numbers.join(",")
        ));
        let list = self.made(&format!("new_{tag}({count})"), &ty)?;
        self.line(format!("memcpy({}->at, {held}, {count});", list.code));
        self.line(format!("{}->len = {count};", list.code));
        Ok(list)
    }

    /// A value as text, as a format string shows it.
    fn shown(&mut self, val: Val) -> Made<Val> {
        let out = self.fresh_name("b");
        self.line(format!("fgx_buffer {out} = {{0}};"));
        self.put(&out, val, None)?;
        self.made(&format!("fgx_finish(&{out})"), &text())
    }

    /// A function of this program's own C, put in it once, with `@NAME@`s
    /// filled in.
    pub(super) fn helper(&mut self, name: &str, code: &str, with: &[(&str, &str)]) -> String {
        let mut code = code.to_string();
        for (from, to) in with {
            code = code.replace(&format!("@{from}@"), to);
        }
        if !self.helpers.iter().any(|(own, _)| own == name) {
            self.helpers.push((name.to_string(), code));
        }
        name.to_string()
    }

    /// Start a loop over a list; gives its index.
    fn walk(&mut self, list: &str, tag: &str) -> String {
        let at = self.fresh_name("at");
        self.line(format!(
            "for (uint64_t {at} = 0; {at} < len_{tag}({list}); {at}++) {{"
        ));
        at
    }

    /// The C of an `Option` that holds an owned value, and of one that does
    /// not.
    pub(super) fn option_codes(&mut self, option: &Type, held: &str) -> Made<(String, String)> {
        let c = self.shapes.c(option)?;
        Ok((
            format!("({c}){{.tag = 1, .u.at1 = {held}}}"),
            format!("({c}){{.tag = 0}}"),
        ))
    }

    /// What a built-in gives for these values. `changed` is the place of one
    /// that changes its first argument, which is then not among them.
    pub(super) fn library(
        &mut self,
        name: &str,
        changed: Option<Changed>,
        vals: Vec<Val>,
        ret: &Type,
    ) -> Made<Val> {
        if let Some(changed) = changed {
            return self.change(name, changed, vals, ret);
        }
        if let Some(function) = float_function(name) {
            let mut codes = Vec::new();
            for val in vals {
                codes.push(val.code);
            }
            return Ok(Val::read(
                format!("{function}({})", codes.join(", ")),
                ret.clone(),
            ));
        }
        let mut vals = vals;
        if let Some(made) = self.world(name, &mut vals, ret)? {
            return Ok(made);
        }
        let types = vals.iter().map(|val| val.ty.clone()).collect::<Vec<_>>();
        let first = types.first().cloned().unwrap_or(Type::Void);
        let mut vals = VecDeque::from(vals);
        let mut next = || vals.pop_front().ok_or("an argument that is missing");
        if name.starts_with("vec_") {
            return self.list_builtin(name, vals.into(), ret);
        }
        if name.starts_with("map_") && name != "map_of" && name != "map_new" {
            return self.map_builtin(name, vals.into(), ret);
        }
        let fresh = |code: String| Ok(Val::fresh(code, ret.clone()));
        let read = |code: String| Ok(Val::read(code, ret.clone()));
        match name {
            "read_line" => {
                let line = self.fresh_name("t");
                self.line(format!("fgx_str {line};"));
                let got = self.temp(&Type::Bool, &format!("fgx_read_line(&{line})"))?;
                self.owns(&line, &text())?;
                let held = self.shapes.keep(&text(), &line)?;
                let (some, none) = self.option_codes(ret, &held)?;
                fresh(format!("({got} ? {some} : {none})"))
            }
            "read_input" => fresh("fgx_read_input()".to_string()),
            "time_now_ms" => read("fgx_now_ms()".to_string()),
            "time_monotonic_ns" => read("fgx_monotonic_ns()".to_string()),
            "time_sleep_ms" => {
                let ms = next()?.code;
                self.line(format!("fgx_sleep_ms({ms});"));
                Ok(Val::void())
            }
            "random_int" => {
                let (low, high) = (next()?.code, next()?.code);
                read(format!("fgx_random_int({low}, {high})"))
            }
            "random_float" => read("fgx_random_float()".to_string()),
            "random_seed" => {
                let seed = next()?.code;
                self.line(format!("fgx_random = (uint64_t){seed};"));
                Ok(Val::void())
            }
            "abs" => {
                let value = next()?;
                if first.is_float() {
                    return read(format!("fabs({})", value.code));
                }
                let tag = self.shapes.tag(&first)?;
                read(format!("fgx_to_{tag}(fgx_abs({}))", value.code))
            }
            "min" | "max" => {
                let order = self.shapes.op(Op::Order, &first)?;
                let (a, b) = (next()?, next()?);
                let (a, b) = (self.hold(a)?, self.hold(b)?);
                let keeps = if name == "min" { "<=" } else { ">=" };
                read(format!("({order}({a}, {b}) {keeps} 0 ? {a} : {b})"))
            }
            "clamp" => {
                let order = self.shapes.op(Op::Order, &first)?;
                let (value, low, high) = (next()?, next()?, next()?);
                let value = self.hold(value)?;
                let (low, high) = (self.hold(low)?, self.hold(high)?);
                self.line(format!("if ({order}({low}, {high}) > 0) fgx_trap(\"invalid_range\", \"clamp needs low at or below high\");"));
                read(format!("({order}({value}, {low}) < 0 ? {low} : {order}({value}, {high}) > 0 ? {high} : {value})"))
            }
            "pi" => read("3.141592653589793".to_string()),
            "to_radians" => read(format!("({} * (3.141592653589793 / 180.0))", next()?.code)),
            "to_degrees" => read(format!("({} * (180.0 / 3.141592653589793))", next()?.code)),
            "asin" | "acos" | "log" | "log2" | "log10" | "sqrt" => {
                let value = next()?;
                let value = self.hold(value)?;
                let fits = match name {
                    "asin" | "acos" => format!("{value} >= -1.0 && {value} <= 1.0"),
                    "sqrt" => format!("!({value} < 0.0)"),
                    _ => format!("!({value} <= 0.0)"),
                };
                read(format!(
                    "{name}(fgx_in_domain({value}, \"{name}\", {fits}))"
                ))
            }
            "pow" => read(format!("fgx_pow({}, {})", next()?.code, next()?.code)),
            "int_pow" => read(format!("fgx_int_pow({}, {})", next()?.code, next()?.code)),
            "float_to_str" | "bool_to_str" => {
                let value = next()?;
                self.shown(value)
            }
            "range" => {
                let (start, end) = (next()?, next()?);
                let (start, end) = (self.hold(start)?, self.hold(end)?);
                let tag = self.shapes.tag(ret)?;
                self.line(format!(
                    "if ((fgx_wide){end} - {start} > (fgx_wide)FGX_MOST) fgx_too_large(\"range\");"
                ));
                let list = self.made(
                    &format!("new_{tag}({end} > {start} ? (size_t)({end} - {start}) : 0)"),
                    ret,
                )?;
                let at = self.fresh_name("at");
                self.line(format!(
                    "for (int64_t {at} = {start}; {at} < {end}; {at}++) {0}->at[{0}->len++] = {at};",
                    list.code
                ));
                Ok(list)
            }
            "map_new" => read("NULL".to_string()),
            "map_of" => {
                let (keys, values) = (next()?, next()?);
                let (key_tag, value_tag) =
                    (self.shapes.tag(&keys.ty)?, self.shapes.tag(&values.ty)?);
                let (keys, values) = (self.hold(keys)?, self.hold(values)?);
                let Kind::Map(key, value) = self.shapes.shape(ret)?.kind else {
                    return Err(format!("a map where a {} goes", ret.to_human()));
                };
                let map = self.made("NULL", ret)?;
                self.line(format!("if (len_{key_tag}({keys}) != len_{value_tag}({values})) fgx_trap(\"invalid_argument\", \"map_of pairs each key with a value, and has %\" PRIu64 \" keys and %\" PRIu64 \" values\", len_{key_tag}({keys}), len_{value_tag}({values}));"));
                let at = self.walk(&keys, &key_tag);
                let key = self.shapes.keep(&key, &format!("{keys}->at[{at}]"))?;
                let value = self.shapes.keep(&value, &format!("{values}->at[{at}]"))?;
                let tag = self.shapes.tag(ret)?;
                self.line(format!("set_{tag}(&{}, {key}, {value});", map.code));
                self.line("}");
                Ok(map)
            }
            "to_json" => {
                let json = self.shapes.op(Op::Json, &first)?;
                let value = next()?;
                let value = self.borrow(value)?;
                let out = self.fresh_name("b");
                self.line(format!("fgx_buffer {out} = {{0}};"));
                self.line(format!("{json}(&{out}, {value});"));
                self.made(&format!("fgx_finish(&{out})"), ret)
            }
            "is_some" | "is_none" => {
                let option = next()?;
                let option = self.borrow(option)?;
                let at = usize::from(name == "is_some");
                read(format!("({option}.tag == {at})"))
            }
            "assert" => {
                let (condition, message) = (next()?.code, next()?);
                let message = self.hold(message)?;
                self.line(format!(
                    "if (!{condition}) fgx_trap_text(\"assertion_failed\", {message});"
                ));
                Ok(Val::void())
            }
            "panic" => {
                let message = next()?;
                let message = self.borrow(message)?;
                self.line(format!("fgx_trap_text(\"panic\", {message});"));
                Ok(Val::void())
            }
            _ if name.starts_with("str_") => self.text_builtin(name, vals.into(), ret),
            _ => self.held_builtin(name, vals.into(), ret),
        }
    }

    /// The built-ins on an `Option` or a `Result`.
    fn held_builtin(&mut self, name: &str, vals: Vec<Val>, ret: &Type) -> Made<Val> {
        let mut vals = VecDeque::from(vals);
        let mut next = || vals.pop_front().ok_or("an argument that is missing");
        let holder = next()?;
        let Type::Generic { name: kind, args } = holder.ty.clone() else {
            return Err(format!("`{name}` of a {}", holder.ty.to_human()));
        };
        let is_option = kind == "Option";
        let good = usize::from(is_option);
        let value_ty = args[0].clone();
        let holder = self.hold(holder)?;
        let held = format!("{holder}.u.at{good}");
        match name {
            "option_unwrap" | "result_unwrap" => {
                self.line(format!("if ({holder}.tag != {good}) {{"));
                if is_option {
                    self.line("fgx_trap(\"unwrap_failed\", \"unwrap on None\");");
                } else {
                    let say = self.shapes.op(Op::Say, &args[1])?;
                    let out = self.fresh_name("b");
                    self.line(format!("fgx_buffer {out} = {{0}};"));
                    self.line(format!("fgx_put_words(&{out}, \"unwrap on Err(\");"));
                    self.line(format!("{say}(&{out}, {holder}.u.at1);"));
                    self.line(format!("fgx_put_words(&{out}, \")\");"));
                    self.line(format!(
                        "fgx_trap_text(\"unwrap_failed\", fgx_finish(&{out}));"
                    ));
                }
                self.line("}");
                Ok(Val::read(held, value_ty))
            }
            "option_expect" | "result_expect" => {
                let message = next()?;
                let message = self.hold(message)?;
                self.line(format!(
                    "if ({holder}.tag != {good}) fgx_trap_text(\"expect_failed\", {message});"
                ));
                Ok(Val::read(held, value_ty))
            }
            "result_ok" => {
                let kept = self.shapes.keep(&value_ty, &held)?;
                let (some, none) = self.option_codes(ret, &kept)?;
                Ok(Val::fresh(
                    format!("({holder}.tag == 0 ? {some} : {none})"),
                    ret.clone(),
                ))
            }
            "ok_or" => {
                let error = next()?;
                let error_ty = error.ty.clone();
                let error = self.hold(error)?;
                let c = self.shapes.c(ret)?;
                let kept = self.shapes.keep(&value_ty, &held)?;
                let error = self.shapes.keep(&error_ty, &error)?;
                Ok(Val::fresh(
                    format!("({holder}.tag == 1 ? ({c}){{.tag = 0, .u.at0 = {kept}}} : ({c}){{.tag = 1, .u.at1 = {error}}})"),
                    ret.clone(),
                ))
            }
            "option_map" | "result_map" | "result_map_err" => {
                let function = next()?;
                let function_ty = function.ty.clone();
                let function = self.hold(function)?;
                let c = self.shapes.c(ret)?;
                let result = self.fresh_name("t");
                self.line(format!("{c} {result} = {{0}};"));
                // The side the function is for, and the one that stays.
                let side = usize::from(name != "result_map");
                let (from, other) = match name {
                    "result_map_err" => (args[1].clone(), Some((0, value_ty.clone()))),
                    "result_map" => (value_ty.clone(), Some((1, args[1].clone()))),
                    _ => (value_ty.clone(), None),
                };
                self.line(format!("if ({holder}.tag == {side}) {{"));
                self.open(false);
                let given = Val::read(format!("{holder}.u.at{side}"), from);
                let made = self.apply(&function, &function_ty, vec![given])?;
                let made = self.take(made)?;
                self.line(format!(
                    "{result} = ({c}){{.tag = {side}, .u.at{side} = {made}}};"
                ));
                self.close(true);
                if let Some((side, ty)) = other {
                    let kept = self.shapes.keep(&ty, &format!("{holder}.u.at{side}"))?;
                    self.line("} else {");
                    self.line(format!(
                        "{result} = ({c}){{.tag = {side}, .u.at{side} = {kept}}};"
                    ));
                }
                self.line("}");
                self.owned_temp(result, ret)
            }
            _ => Err(format!("the built-in `{name}`")),
        }
    }

    /// A variable just filled in, which the statement now lets go of.
    pub(super) fn owned_temp(&mut self, code: String, ty: &Type) -> Made<Val> {
        self.owns(&code, ty)?;
        Ok(Val {
            code,
            ty: ty.clone(),
            own: Own::Temp,
        })
    }

    // ---- Text

    fn text_builtin(&mut self, name: &str, vals: Vec<Val>, ret: &Type) -> Made<Val> {
        let mut codes = Vec::new();
        for val in vals {
            codes.push(self.hold(val)?);
        }
        let given = codes.join(", ");
        let a = codes[0].as_str();
        let fresh = |code: String| Ok(Val::fresh(code, ret.clone()));
        let read = |code: String| Ok(Val::read(code, ret.clone()));
        match name {
            "str_len" => read(format!("(uint64_t){a}.len")),
            "str_is_empty" => read(format!("({a}.len == 0)")),
            "str_char_count" => read(format!("fgx_char_count({a})")),
            "str_concat" => fresh(format!("fgx_join({given})")),
            "str_slice" => fresh(format!("fgx_slice({given})")),
            "str_contains" => read(format!("(fgx_find({given}, 0) != SIZE_MAX)")),
            "str_starts_with" => read(format!("fgx_starts({given})")),
            "str_ends_with" => read(format!("fgx_ends({given})")),
            "str_count" => read(format!("fgx_count({given})")),
            "str_trim" => fresh(format!("fgx_trim({a}, true, true)")),
            "str_trim_start" => fresh(format!("fgx_trim({a}, true, false)")),
            "str_trim_end" => fresh(format!("fgx_trim({a}, false, true)")),
            "str_replace" => fresh(format!("fgx_replace({given})")),
            "str_repeat" => fresh(format!("fgx_repeat({given})")),
            "str_reverse" => fresh(format!("fgx_reverse({a})")),
            "str_pad_left" => fresh(format!("fgx_pad({given}, true)")),
            "str_pad_right" => fresh(format!("fgx_pad({given}, false)")),
            "str_to_upper" | "str_to_lower" => {
                let upper = name == "str_to_upper";
                if !self.helpers.iter().any(|(own, _)| own == name) {
                    self.helpers
                        .push((name.to_string(), text_case::code(upper)));
                }
                fresh(format!("lib_{name}({a})"))
            }
            "str_find" => {
                let at = self.temp(&number("usize"), &format!("fgx_find({given}, 0)"))?;
                let (some, none) = self.option_codes(ret, &at)?;
                read(format!("({at} == SIZE_MAX ? {none} : {some})"))
            }
            "str_to_int" | "str_to_float" => {
                let (ty, reader, start) = match name {
                    "str_to_int" => (number("i64"), "fgx_read_int", "0"),
                    _ => (number("f64"), "fgx_read_float", "0.0"),
                };
                let value = self.temp(&ty, start)?;
                let got = self.temp(&Type::Bool, &format!("{reader}({a}, &{value})"))?;
                let (some, none) = self.option_codes(ret, &value)?;
                read(format!("({got} ? {some} : {none})"))
            }
            "str_code_point" => {
                let (some, none) = self.option_codes(ret, &format!("fgx_decode({a}.at)"))?;
                read(format!("({a}.len ? {some} : {none})"))
            }
            "str_from_code_point" => {
                let (some, none) = self.option_codes(ret, &format!("fgx_char_text({a})"))?;
                fresh(format!("(fgx_is_char({a}) ? {some} : {none})"))
            }
            "str_from_bytes" => {
                let bytes = format!("{a} ? (const char *){a}->at : \"\", {a} ? {a}->len : 0");
                let (some, none) = self.option_codes(ret, &format!("fgx_copy_text({bytes})"))?;
                fresh(format!(
                    "(!{a} || fgx_is_utf8({a}->at, {a}->len) ? {some} : {none})"
                ))
            }
            "str_split" | "str_lines" | "str_chars" | "str_bytes" => {
                let code = match name {
                    "str_split" => SPLIT,
                    "str_lines" => LINES,
                    "str_chars" => CHARS,
                    _ => BYTES,
                };
                let tag = self.shapes.tag(ret)?;
                let helper = self.helper(&format!("lib_{name}"), code, &[("L", &tag)]);
                fresh(format!("{helper}({given})"))
            }
            _ => Err(format!("the built-in `{name}`")),
        }
    }

    // ---- Lists

    fn list_builtin(&mut self, name: &str, vals: Vec<Val>, ret: &Type) -> Made<Val> {
        let types = vals.iter().map(|val| val.ty.clone()).collect::<Vec<_>>();
        let mut vals = VecDeque::from(vals);
        let mut next = || vals.pop_front().ok_or("an argument that is missing");
        match name {
            "vec_new" => return Ok(Val::read("NULL", ret.clone())),
            "vec_of" => {
                let (value, count) = (next()?, next()?);
                let ty = value.ty.clone();
                let (value, count) = (self.hold(value)?, self.hold(count)?);
                self.line(format!(
                    "if ({count} > FGX_MOST) fgx_too_large(\"vec_of\");"
                ));
                let tag = self.shapes.tag(ret)?;
                let list = self.made(&format!("new_{tag}({count})"), ret)?;
                let kept = self.shapes.keep(&ty, &value)?;
                self.line(format!(
                    "while ({0} && {0}->len < {count}) {0}->at[{0}->len++] = {kept};",
                    list.code
                ));
                return Ok(list);
            }
            _ => {}
        }
        let list_ty = types.first().cloned().unwrap_or(Type::Void);
        let shape = self.shapes.shape(&list_ty)?;
        let Kind::List(item) = shape.kind else {
            return Err(format!("`{name}` of a {}", list_ty.to_human()));
        };
        let tag = shape.name;
        let list = next()?;
        // Those that give the list itself, changed or not.
        if matches!(
            name,
            "vec_to_vec" | "vec_sorted" | "vec_reversed" | "vec_concat"
        ) {
            let more = match name {
                "vec_concat" => {
                    let more = next()?;
                    Some(self.hold(more)?)
                }
                _ => None,
            };
            let own = self.take(list)?;
            let own = self.temp(ret, &own)?;
            match name {
                "vec_sorted" => {
                    let sort = self.shapes.op(Op::Sort, &list_ty)?;
                    self.line(format!("{sort}(&{own});"));
                }
                "vec_reversed" => self.line(format!("reverse_{tag}(&{own});")),
                "vec_concat" => {
                    let more = more.expect("evaluated above");
                    self.line(format!("extend_{tag}(&{own}, {more});"));
                }
                _ => {}
            }
            return self.owned_temp(own, ret);
        }
        let list = self.hold(list)?;
        let element = |at: &str| format!("{list}->at[{at}]");
        let fresh = |code: String| Ok(Val::fresh(code, ret.clone()));
        match name {
            "vec_is_empty" => Ok(Val::read(format!("(len_{tag}({list}) == 0)"), Type::Bool)),
            "vec_first" | "vec_last" | "vec_get" => {
                let (test, at) = match name {
                    "vec_first" => (list.clone(), "0".to_string()),
                    "vec_last" => (list.clone(), format!("{list}->len - 1")),
                    _ => {
                        let index = next()?;
                        let index = self.hold(index)?;
                        (format!("{index} < len_{tag}({list})"), index)
                    }
                };
                let kept = self.shapes.keep(&item, &element(&at))?;
                let (some, none) = self.option_codes(ret, &kept)?;
                match name {
                    "vec_get" => fresh(format!("({test} ? {some} : {none})")),
                    _ => fresh(format!("(len_{tag}({test}) ? {some} : {none})")),
                }
            }
            "vec_join" => {
                let separator = next()?;
                let separator = self.hold(separator)?;
                let out = self.fresh_name("b");
                self.line(format!("fgx_buffer {out} = {{0}};"));
                let at = self.walk(&list, &tag);
                self.line(format!("if ({at}) fgx_put_text(&{out}, {separator});"));
                self.line(format!("fgx_put_text(&{out}, {});", element(&at)));
                self.line("}");
                self.made(&format!("fgx_finish(&{out})"), ret)
            }
            "vec_contains" | "vec_index_of" => {
                let wanted = next()?;
                let wanted = self.hold(wanted)?;
                let eq = self.shapes.op(Op::Eq, &item)?;
                let found = self.temp(&number("usize"), "SIZE_MAX")?;
                let at = self.walk(&list, &tag);
                self.line(format!(
                    "if ({eq}({}, {wanted})) {{ {found} = {at}; break; }}",
                    element(&at)
                ));
                self.line("}");
                if name == "vec_contains" {
                    return Ok(Val::read(format!("({found} != SIZE_MAX)"), Type::Bool));
                }
                let (some, none) = self.option_codes(ret, &found)?;
                Ok(Val::read(
                    format!("({found} == SIZE_MAX ? {none} : {some})"),
                    ret.clone(),
                ))
            }
            "vec_sum" => {
                // At 64 bits, and then as the type it is.
                let wide = match &item {
                    ty if ty.is_float()
                        || matches!(ty, Type::Primitive(name) if name == "u64" || name == "usize") =>
                    {
                        ty.clone()
                    }
                    _ => number("i64"),
                };
                let total = self.temp(&wide, "0")?;
                let at = self.walk(&list, &tag);
                let more = element(&at);
                let name = self.shapes.tag(&wide)?;
                self.line(match item.is_float() {
                    true => format!("{total} += {more};"),
                    false => format!("{total} = fgx_add_{name}({total}, {more});"),
                });
                self.line("}");
                let total = match wide == item {
                    true => total,
                    false => format!("fgx_to_{}({total})", self.shapes.tag(&item)?),
                };
                Ok(Val::read(total, ret.clone()))
            }
            "vec_min" | "vec_max" => {
                let order = self.shapes.op(Op::Order, &item)?;
                let better = if name == "vec_min" { "<" } else { ">" };
                let option = self.shapes.c(ret)?;
                let best = self.fresh_name("t");
                self.line(format!("{option} {best} = {{0}};"));
                let at = self.walk(&list, &tag);
                let this = element(&at);
                self.line(format!("if (!{best}.tag || {order}({this}, {best}.u.at1) {better} 0) {best} = ({option}){{.tag = 1, .u.at1 = {this}}};"));
                self.line("}");
                Ok(Val::read(best, ret.clone()))
            }
            "vec_zip" => {
                let other = next()?;
                let other_tag = self.shapes.tag(&other.ty)?;
                let Kind::List(other_item) = self.shapes.shape(&other.ty)?.kind else {
                    return Err("zip of what is not a list".to_string());
                };
                let other = self.hold(other)?;
                self.line(format!("if (len_{tag}({list}) != len_{other_tag}({other})) fgx_trap(\"zip_length_mismatch\", \"'zip' pairs two lists of one length, not %\" PRIu64 \" and %\" PRIu64, len_{tag}({list}), len_{other_tag}({other}));"));
                let Kind::List(pair) = self.shapes.shape(ret)?.kind else {
                    return Err("zip into what is not a list".to_string());
                };
                let (out_tag, pair) = (self.shapes.tag(ret)?, self.shapes.c(&pair)?);
                let out = self.temp(ret, &format!("new_{out_tag}(len_{tag}({list}))"))?;
                let at = self.walk(&list, &tag);
                let left = self.shapes.keep(&item, &element(&at))?;
                let right = self
                    .shapes
                    .keep(&other_item, &format!("{other}->at[{at}]"))?;
                self.line(format!(
                    "{out}->at[{out}->len++] = ({pair}){{.m_0 = {left}, .m_1 = {right}}};"
                ));
                self.line("}");
                self.owned_temp(out, ret)
            }
            "vec_map" | "vec_filter" | "vec_any" | "vec_all" | "vec_find" | "vec_count" => {
                let function = next()?;
                let function = self.hold(function)?;
                let (start, result) = match name {
                    "vec_map" => {
                        let out_tag = self.shapes.tag(ret)?;
                        (
                            format!("new_{out_tag}(len_{tag}({list}))"),
                            self.shapes.c(ret)?,
                        )
                    }
                    "vec_filter" => ("NULL".to_string(), self.shapes.c(ret)?),
                    "vec_find" => ("{0}".to_string(), self.shapes.c(ret)?),
                    "vec_all" => ("true".to_string(), "bool".to_string()),
                    "vec_any" => ("false".to_string(), "bool".to_string()),
                    _ => ("0".to_string(), "uint64_t".to_string()),
                };
                let out = self.fresh_name("t");
                self.line(format!("{result} {out} = {start};"));
                let at = self.walk(&list, &tag);
                let this = element(&at);
                let kept = self.shapes.keep(&item, &this)?;
                let answer = format!("{function}.call({function}.held, {kept})");
                let some = match name {
                    "vec_find" => self.option_codes(ret, &kept)?.0,
                    _ => String::new(),
                };
                self.line(match name {
                    "vec_map" => format!("{out}->at[{out}->len] = {answer}; {out}->len++;"),
                    "vec_filter" => format!("if ({answer}) push_{tag}(&{out}, {kept});"),
                    "vec_any" => format!("if ({answer}) {{ {out} = true; break; }}"),
                    "vec_all" => format!("if (!{answer}) {{ {out} = false; break; }}"),
                    "vec_find" => format!("if ({answer}) {{ {out} = {some}; break; }}"),
                    _ => format!("{out} += {answer};"),
                });
                self.line("}");
                self.owned_temp(out, ret)
            }
            "vec_fold" => {
                let (start, function) = (next()?, next()?);
                let function = self.hold(function)?;
                let start = self.take(start)?;
                let total = self.temp(ret, &start)?;
                let at = self.walk(&list, &tag);
                let given = self.shapes.keep(&item, &element(&at))?;
                self.line(format!(
                    "{total} = {function}.call({function}.held, {total}, {given});"
                ));
                self.line("}");
                self.owned_temp(total, ret)
            }
            _ => Err(format!("the built-in `{name}`")),
        }
    }

    // ---- Maps

    fn map_builtin(&mut self, name: &str, vals: Vec<Val>, ret: &Type) -> Made<Val> {
        let mut vals = VecDeque::from(vals);
        let mut next = || vals.pop_front().ok_or("an argument that is missing");
        let map = next()?;
        let shape = self.shapes.shape(&map.ty)?;
        let Kind::Map(key, value) = shape.kind else {
            return Err(format!("`{name}` of a {}", map.ty.to_human()));
        };
        let tag = shape.name;
        let map = self.hold(map)?;
        match name {
            "map_is_empty" => Ok(Val::read(format!("(len_{tag}({map}) == 0)"), Type::Bool)),
            "map_get" | "map_has" | "map_get_or" => {
                let wanted = next()?;
                let wanted = self.hold(wanted)?;
                let hash = self.shapes.op(Op::Hash, &key)?;
                let at = format!("find_{tag}({map}, {wanted}, {hash}({wanted}))");
                if name == "map_has" {
                    return Ok(Val::read(format!("({at} != SIZE_MAX)"), Type::Bool));
                }
                let fallback = match name {
                    "map_get_or" => {
                        let fallback = next()?;
                        Some(self.hold(fallback)?)
                    }
                    _ => None,
                };
                let at = self.temp(&number("usize"), &at)?;
                let found = format!("{map}->at[{at}].value");
                if let Some(fallback) = fallback {
                    return Ok(Val::read(
                        format!("({at} == SIZE_MAX ? {fallback} : {found})"),
                        ret.clone(),
                    ));
                }
                let kept = self.shapes.keep(&value, &found)?;
                let (some, none) = self.option_codes(ret, &kept)?;
                Ok(Val::fresh(
                    format!("({at} == SIZE_MAX ? {none} : {some})"),
                    ret.clone(),
                ))
            }
            "map_keys" | "map_values" | "map_entries" => {
                let out_tag = self.shapes.tag(ret)?;
                let out = self.temp(ret, &format!("new_{out_tag}(len_{tag}({map}))"))?;
                let at = self.walk(&map, &tag);
                let entry = format!("{map}->at[{at}]");
                let kept_key = self.shapes.keep(&key, &format!("{entry}.key"))?;
                let kept_value = self.shapes.keep(&value, &format!("{entry}.value"))?;
                let item = match name {
                    "map_keys" => kept_key,
                    "map_values" => kept_value,
                    _ => {
                        let pair = self.shapes.c(&Type::tuple(vec![key, value]))?;
                        format!("({pair}){{.m_0 = {kept_key}, .m_1 = {kept_value}}}")
                    }
                };
                self.line(format!("{out}->at[{out}->len++] = {item};"));
                self.line("}");
                self.owned_temp(out, ret)
            }
            _ => Err(format!("the built-in `{name}`")),
        }
    }

    // ---- Those that change their first argument

    fn change(&mut self, name: &str, changed: Changed, vals: Vec<Val>, ret: &Type) -> Made<Val> {
        let Changed { to, ty, text } = changed;
        let shape = self.shapes.shape(&ty)?;
        let tag = shape.name;
        let text = c_string(&text);
        let own = match to.strip_prefix('&') {
            Some(own) => own.to_string(),
            None => format!("(*{to})"),
        };
        let mut vals = VecDeque::from(vals);
        let mut next = || vals.pop_front().ok_or("an argument that is missing");
        if let Kind::Map(key, _) = &shape.kind {
            match name {
                "map_set" => {
                    let (key, value) = (next()?, next()?);
                    let (key, value) = (self.take(key)?, self.take(value)?);
                    self.line(format!("set_{tag}({to}, {key}, {value});"));
                }
                "map_clear" => {
                    self.line(format!("drop_{tag}({own});"));
                    self.line(format!("{own} = NULL;"));
                }
                "map_remove" => {
                    let wanted = next()?;
                    let wanted = self.hold(wanted)?;
                    let hash = self.shapes.op(Op::Hash, key)?;
                    let at = self.temp(
                        &number("usize"),
                        &format!("find_{tag}({own}, {wanted}, {hash}({wanted}))"),
                    )?;
                    let (some, none) =
                        self.option_codes(ret, &format!("remove_{tag}({to}, {at})"))?;
                    return self.made(&format!("({at} == SIZE_MAX ? {none} : {some})"), ret);
                }
                _ => return Err(format!("the built-in `{name}`")),
            }
            return Ok(Val::void());
        }
        let Kind::List(_) = &shape.kind else {
            return Err(format!("`{name}` of a {}", ty.to_human()));
        };
        match name {
            "push" => {
                let item = next()?;
                let item = self.take(item)?;
                self.line(format!("push_{tag}({to}, {item});"));
            }
            "pop" => {
                let last = format!("pop_{tag}({to})");
                let (some, none) = self.option_codes(ret, &last)?;
                return self.made(&format!("(len_{tag}({own}) ? {some} : {none})"), ret);
            }
            "vec_sort" => {
                let sort = self.shapes.op(Op::Sort, &ty)?;
                self.line(format!("{sort}({to});"));
            }
            "vec_sort_by" => {
                let before = next()?;
                let before = self.hold(before)?;
                let sort = self.shapes.op(Op::SortBy, &ty)?;
                self.line(format!("{sort}({to}, {before});"));
            }
            "vec_reverse" => self.line(format!("reverse_{tag}({to});")),
            "vec_clear" => {
                self.line(format!("drop_{tag}({own});"));
                self.line(format!("{own} = NULL;"));
            }
            "vec_swap" => {
                let (a, b) = (next()?, next()?);
                let (a, b) = (self.hold(a)?, self.hold(b)?);
                self.line(format!("swap_{tag}({to}, {a}, {b}, {text});"));
            }
            "vec_insert" => {
                let (index, item) = (next()?, next()?);
                let index = self.hold(index)?;
                let item = self.take(item)?;
                self.line(format!("insert_{tag}({to}, {index}, {item}, {text});"));
            }
            "vec_remove" => {
                let index = next()?.code;
                return self.made(&format!("remove_{tag}({to}, {index}, {text})"), ret);
            }
            "vec_extend" => {
                let more = next()?;
                let more = self.borrow(more)?;
                self.line(format!("extend_{tag}({to}, {more});"));
            }
            _ => return Err(format!("the built-in `{name}`")),
        }
        Ok(Val::void())
    }
}

/// The built-ins that are one C function on floats.
fn float_function(name: &str) -> Option<&str> {
    const SAME: [&str; 15] = [
        "sin", "cos", "tan", "atan", "sinh", "cosh", "tanh", "exp", "cbrt", "floor", "ceil",
        "round", "trunc", "atan2", "hypot",
    ];
    SAME.contains(&name).then_some(name)
}

/// The built-ins that have an arm above, by the names in their headers.
const COVERED: &[&str] = &[
    "read_line",
    "read_input",
    "time_now_ms",
    "time_monotonic_ns",
    "time_sleep_ms",
    "random_int",
    "random_float",
    "random_seed",
    "abs",
    "min",
    "max",
    "clamp",
    "pi",
    "to_radians",
    "to_degrees",
    "asin",
    "acos",
    "log",
    "log2",
    "log10",
    "sqrt",
    "pow",
    "int_pow",
    "sin",
    "cos",
    "tan",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "cbrt",
    "floor",
    "ceil",
    "round",
    "trunc",
    "atan2",
    "hypot",
    "float_to_str",
    "bool_to_str",
    "range",
    "map_new",
    "map_of",
    "map_set",
    "map_clear",
    "map_remove",
    "map_is_empty",
    "map_get",
    "map_has",
    "map_get_or",
    "map_keys",
    "map_values",
    "map_entries",
    "to_json",
    "is_some",
    "is_none",
    "assert",
    "panic",
    "option_unwrap",
    "result_unwrap",
    "option_expect",
    "result_expect",
    "result_ok",
    "ok_or",
    "option_map",
    "result_map",
    "result_map_err",
    "str_len",
    "str_is_empty",
    "str_char_count",
    "str_concat",
    "str_slice",
    "str_contains",
    "str_starts_with",
    "str_ends_with",
    "str_count",
    "str_trim",
    "str_trim_start",
    "str_trim_end",
    "str_replace",
    "str_repeat",
    "str_reverse",
    "str_pad_left",
    "str_pad_right",
    "str_to_upper",
    "str_to_lower",
    "str_find",
    "str_to_int",
    "str_to_float",
    "str_code_point",
    "str_from_code_point",
    "str_from_bytes",
    "str_split",
    "str_lines",
    "str_chars",
    "str_bytes",
    "vec_new",
    "vec_of",
    "vec_to_vec",
    "vec_sorted",
    "vec_reversed",
    "vec_concat",
    "vec_is_empty",
    "vec_first",
    "vec_last",
    "vec_get",
    "vec_join",
    "vec_contains",
    "vec_index_of",
    "vec_sum",
    "vec_min",
    "vec_max",
    "vec_zip",
    "vec_map",
    "vec_filter",
    "vec_any",
    "vec_all",
    "vec_find",
    "vec_count",
    "vec_fold",
    "push",
    "pop",
    "vec_sort",
    "vec_sort_by",
    "vec_reverse",
    "vec_clear",
    "vec_swap",
    "vec_insert",
    "vec_remove",
    "vec_extend",
];

const SPLIT: &str = r#"
FGX @L@ lib_str_split(fgx_str text, fgx_str separator) {
    if (!separator.len) fgx_trap("empty_separator", "str_split separator must be non-empty");
    @L@ parts = NULL;
    size_t from = 0, hit;
    while ((hit = fgx_find(text, separator, from)) != SIZE_MAX) {
        push_@L@(&parts, fgx_part(text, from, hit - from));
        from = hit + separator.len;
    }
    push_@L@(&parts, fgx_part(text, from, text.len - from));
    return parts;
}
"#;

const LINES: &str = r#"
FGX @L@ lib_str_lines(fgx_str text) {
    @L@ lines = NULL;
    for (size_t from = 0; from < text.len;) {
        const char *hit = memchr(text.at + from, '\n', text.len - from);
        size_t end = hit ? (size_t)(hit - text.at) : text.len, next = hit ? end + 1 : end;
        if (hit && end > from && text.at[end - 1] == '\r') end--;
        push_@L@(&lines, fgx_part(text, from, end - from));
        from = next;
    }
    return lines;
}
"#;

const CHARS: &str = r#"
FGX @L@ lib_str_chars(fgx_str text) {
    @L@ chars = new_@L@(fgx_char_count(text));
    for (size_t at = 0; at < text.len;) {
        size_t len = fgx_char_len(text.at + at);
        chars->at[chars->len++] = fgx_part(text, at, len);
        at += len;
    }
    return chars;
}
"#;

const BYTES: &str = r#"
FGX @L@ lib_str_bytes(fgx_str text) {
    @L@ bytes = new_@L@(text.len);
    if (text.len) { memcpy(bytes->at, text.at, text.len); bytes->len = text.len; }
    return bytes;
}
"#;
