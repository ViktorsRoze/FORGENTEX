//! Built-in functions: the everyday library — numbers, text, lists, maps,
//! `Option` and `Result`, `assert` and `panic`. Each is declared in
//! `builtins.rs`, which is where its types, bounds, and effects come from;
//! this file is only what each one does.

use super::super::*;
use crate::interp::notebook::media_display;
use std::cmp::Ordering;

/// The most elements a built-in will make at once, so a mistaken count is a
/// trap rather than the machine's memory.
const MAX_BUILT: usize = 1 << 24;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_library_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        // The built-ins that change their first argument take it as a place.
        if let Some(value) = self.eval_changing_intrinsic(name, args, env)? {
            return Ok(Some(value));
        }
        let arity = match name {
            "sqrt"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "to_radians"
            | "to_degrees"
            | "exp"
            | "log"
            | "log2"
            | "log10"
            | "cbrt"
            | "floor"
            | "ceil"
            | "round"
            | "trunc"
            | "abs"
            | "float_to_str"
            | "bool_to_str"
            | "str_chars"
            | "str_bytes"
            | "str_lines"
            | "str_reverse"
            | "str_trim_start"
            | "str_trim_end"
            | "str_is_empty"
            | "str_char_count"
            | "str_code_point"
            | "str_from_code_point"
            | "str_from_bytes"
            | "vec_to_vec"
            | "vec_sorted"
            | "vec_reversed"
            | "vec_first"
            | "vec_last"
            | "vec_is_empty"
            | "vec_sum"
            | "vec_min"
            | "vec_max"
            | "map_keys"
            | "map_values"
            | "map_entries"
            | "map_is_empty"
            | "option_unwrap"
            | "result_unwrap"
            | "result_ok"
            | "to_json"
            | "panic" => 1,
            "pi" => 0,
            "min" | "max" | "pow" | "atan2" | "hypot" | "int_pow" | "str_repeat" | "str_count"
            | "vec_concat" | "vec_zip" | "vec_get" | "vec_index_of" | "vec_count" | "vec_of"
            | "range" | "option_expect" | "option_map" | "result_expect" | "result_map"
            | "result_map_err" | "assert" | "map_of" => 2,
            "show_media" | "clamp" | "str_pad_left" | "str_pad_right" | "map_get_or" => 3,
            _ => return Ok(None),
        };
        expect_arity(name, args, arity)?;
        // Arguments are evaluated once each, left to right.
        let mut values = args
            .iter()
            .map(|arg| self.eval_expr(arg, env))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter();
        let mut next = || values.next().expect("arity was checked");
        Ok(Some(match name {
            // ---- numbers
            "abs" => {
                match next() {
                    Value::Int(value) => Value::Int(value.checked_abs().ok_or_else(|| {
                        trap("integer_overflow", "abs of the most negative integer")
                    })?),
                    Value::UInt(value) => Value::UInt(value),
                    other => Value::Float(other.as_f64()?.abs()),
                }
            }
            "min" | "max" => {
                let (a, b) = (next(), next());
                let keep_first = match order(&a, &b)? {
                    Ordering::Less => name == "min",
                    Ordering::Greater => name == "max",
                    Ordering::Equal => true,
                };
                if keep_first {
                    a
                } else {
                    b
                }
            }
            "clamp" => {
                let (value, low, high) = (next(), next(), next());
                if order(&low, &high)? == Ordering::Greater {
                    return Err(trap("invalid_range", "clamp needs low at or below high"));
                }
                if order(&value, &low)? == Ordering::Less {
                    low
                } else if order(&value, &high)? == Ordering::Greater {
                    high
                } else {
                    value
                }
            }
            "pi" => Value::Float(std::f64::consts::PI),
            "sin" => Value::Float(next().as_f64()?.sin()),
            "cos" => Value::Float(next().as_f64()?.cos()),
            "tan" => Value::Float(next().as_f64()?.tan()),
            "atan" => Value::Float(next().as_f64()?.atan()),
            "sinh" => Value::Float(next().as_f64()?.sinh()),
            "cosh" => Value::Float(next().as_f64()?.cosh()),
            "tanh" => Value::Float(next().as_f64()?.tanh()),
            "to_radians" => Value::Float(next().as_f64()?.to_radians()),
            "to_degrees" => Value::Float(next().as_f64()?.to_degrees()),
            "exp" => Value::Float(next().as_f64()?.exp()),
            "cbrt" => Value::Float(next().as_f64()?.cbrt()),
            "atan2" => {
                let (y, x) = (next().as_f64()?, next().as_f64()?);
                Value::Float(y.atan2(x))
            }
            "hypot" => {
                let (a, b) = (next().as_f64()?, next().as_f64()?);
                Value::Float(a.hypot(b))
            }
            "asin" | "acos" => {
                let value = next().as_f64()?;
                if !(-1.0..=1.0).contains(&value) {
                    return Err(trap("math_domain", format!("{name} of {value}")));
                }
                Value::Float(if name == "asin" {
                    value.asin()
                } else {
                    value.acos()
                })
            }
            "log" | "log2" | "log10" => {
                let value = next().as_f64()?;
                if value <= 0.0 {
                    return Err(trap("math_domain", format!("{name} of {value}")));
                }
                Value::Float(match name {
                    "log" => value.ln(),
                    "log2" => value.log2(),
                    _ => value.log10(),
                })
            }
            "sqrt" => {
                let value = next().as_f64()?;
                if value < 0.0 {
                    return Err(trap("math_domain", format!("sqrt of {value}")));
                }
                Value::Float(value.sqrt())
            }
            "pow" => {
                let (base, exponent) = (next().as_f64()?, next().as_f64()?);
                let value = base.powf(exponent);
                if value.is_nan() {
                    return Err(trap(
                        "math_domain",
                        format!("pow({base}, {exponent}) is not a number"),
                    ));
                }
                Value::Float(value)
            }
            "floor" => Value::Float(next().as_f64()?.floor()),
            "ceil" => Value::Float(next().as_f64()?.ceil()),
            "round" => Value::Float(next().as_f64()?.round()),
            "trunc" => Value::Float(next().as_f64()?.trunc()),
            "int_pow" => {
                let (base, exponent) = (next().as_i64()?, next().as_i64()?);
                let exponent = u32::try_from(exponent).map_err(|_| {
                    trap(
                        "invalid_exponent",
                        format!("pow needs a whole exponent from 0, not {exponent}"),
                    )
                })?;
                Value::Int(base.checked_pow(exponent).ok_or_else(|| {
                    trap(
                        "integer_overflow",
                        format!("{base} to the power {exponent} does not fit i64"),
                    )
                })?)
            }
            "float_to_str" => Value::String(crate::format::float_text(next().as_f64()?).into()),
            "bool_to_str" => Value::String(next().as_bool()?.to_string().into()),

            // ---- text
            "str_chars" => Value::Array(
                next()
                    .as_str_value()?
                    .chars()
                    .map(|ch| Value::String(ch.to_string().into()))
                    .collect(),
            ),
            "str_bytes" => Value::Array(
                next()
                    .as_str_value()?
                    .bytes()
                    .map(|byte| Value::Int(i64::from(byte)))
                    .collect(),
            ),
            "str_lines" => Value::Array(
                next()
                    .as_str_value()?
                    .lines()
                    .map(|line| Value::String(line.to_string().into()))
                    .collect(),
            ),
            "str_repeat" => {
                let (text, count) = (next().as_str_value()?, count_of(&next())?);
                if text.len().saturating_mul(count) > MAX_BUILT {
                    return Err(too_large(name));
                }
                Value::String(text.repeat(count).into())
            }
            "str_reverse" => Value::String(next().as_str_value()?.chars().rev().collect()),
            "str_pad_left" | "str_pad_right" => {
                let (text, width, fill) = (
                    next().as_str_value()?,
                    count_of(&next())?,
                    next().as_str_value()?,
                );
                let mut fill_chars = fill.chars();
                let (Some(fill), None) = (fill_chars.next(), fill_chars.next()) else {
                    return Err(trap(
                        "invalid_fill",
                        format!("{name} pads with one character, not \"{fill}\""),
                    ));
                };
                if width > MAX_BUILT {
                    return Err(too_large(name));
                }
                let padding = std::iter::repeat_n(fill, width.saturating_sub(text.chars().count()))
                    .collect::<String>();
                let padded = match name {
                    "str_pad_left" => format!("{padding}{text}"),
                    _ => format!("{text}{padding}"),
                };
                Value::String(padded.into())
            }
            "str_trim_start" => {
                Value::String(next().as_str_value()?.trim_start().to_string().into())
            }
            "str_trim_end" => Value::String(next().as_str_value()?.trim_end().to_string().into()),
            "str_is_empty" => Value::Bool(next().as_str_value()?.is_empty()),
            "str_count" => {
                let (text, part) = (next().as_str_value()?, next().as_str_value()?);
                if part.is_empty() {
                    return Err(trap("empty_pattern", "count needs a part to look for"));
                }
                Value::Int(text.matches(&*part).count() as i64)
            }
            "str_char_count" => Value::Int(next().as_str_value()?.chars().count() as i64),
            "str_code_point" => match next().as_str_value()?.chars().next() {
                Some(ch) => option_some(Value::Int(i64::from(u32::from(ch)))),
                None => option_none(),
            },
            "str_from_code_point" => {
                match u32::try_from(next().as_i64()?)
                    .ok()
                    .and_then(char::from_u32)
                {
                    Some(ch) => option_some(Value::String(ch.to_string().into())),
                    None => option_none(),
                }
            }
            "str_from_bytes" => {
                let bytes = bytes_of(next(), name)?;
                match String::from_utf8(bytes) {
                    Ok(text) => option_some(Value::String(text.into())),
                    Err(_) => option_none(),
                }
            }

            "show_media" => {
                let title = next().as_str_value()?;
                let mime = next().as_str_value()?;
                let bytes = bytes_of(next(), name)?;
                let media = crate::media::Media::new(&title, &mime, bytes)
                    .map_err(|(code, message)| trap(code, message))?;
                self.displays.borrow_mut().push(media_display(&media));
                Value::Void
            }

            // ---- lists
            "vec_concat" => {
                let (mut list, more) = (list_of(next(), name)?, list_of(next(), name)?);
                list.extend(more);
                Value::Array(list)
            }
            "vec_zip" => {
                let (list, other) = (list_of(next(), name)?, list_of(next(), name)?);
                if list.len() != other.len() {
                    return Err(trap(
                        "zip_length_mismatch",
                        format!(
                            "'zip' pairs two lists of one length, not {} and {}",
                            list.len(),
                            other.len()
                        ),
                    ));
                }
                let pairs = list.into_iter().zip(other);
                Value::Array(
                    pairs
                        .map(|(left, right)| crate::interp::tuple_value(vec![left, right]))
                        .collect(),
                )
            }
            "vec_to_vec" => Value::Array(list_of(next(), name)?),
            "vec_sorted" => Value::Array(
                sorted(list_of(next(), name)?.into_inner(), &mut |a, b| {
                    Ok(order(a, b)? == Ordering::Less)
                })?
                .into(),
            ),
            "vec_reversed" => {
                let mut list = list_of(next(), name)?;
                list.reverse();
                Value::Array(list)
            }
            "vec_first" => option_of(list_of(next(), name)?.first().cloned()),
            "vec_last" => option_of(list_of(next(), name)?.last().cloned()),
            "vec_get" => {
                let (list, index) = (list_of(next(), name)?, count_of(&next())?);
                option_of(list.get(index).cloned())
            }
            "vec_index_of" => {
                let (list, wanted) = (list_of(next(), name)?, next());
                match list.iter().position(|value| *value == wanted) {
                    Some(index) => option_some(Value::Int(index as i64)),
                    None => option_none(),
                }
            }
            "vec_is_empty" => Value::Bool(list_of(next(), name)?.is_empty()),
            "vec_sum" => {
                let mut total = Value::Int(0);
                for value in list_of(next(), name)? {
                    total = eval_binary("+", total, value)?;
                }
                total
            }
            "vec_min" | "vec_max" => {
                let wanted = if name == "vec_min" {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
                let mut best: Option<Value> = None;
                for value in list_of(next(), name)? {
                    best = Some(match best {
                        Some(current) if order(&value, &current)? != wanted => current,
                        _ => value,
                    });
                }
                option_of(best)
            }
            "vec_count" => {
                let (list, test) = (list_of(next(), name)?, next());
                let mut count = 0;
                for value in list {
                    if self.apply_value(&test, vec![value])?.as_bool()? {
                        count += 1;
                    }
                }
                Value::Int(count)
            }
            "vec_of" => {
                let (value, count) = (next(), count_of(&next())?);
                if count > MAX_BUILT {
                    return Err(too_large(name));
                }
                Value::Array(vec![value; count].into())
            }
            "range" => {
                let (start, end) = (next().as_i64()?, next().as_i64()?);
                if end.saturating_sub(start) > MAX_BUILT as i64 {
                    return Err(too_large(name));
                }
                Value::Array((start..end).map(Value::Int).collect())
            }

            // ---- JSON
            "to_json" => {
                let mut out = String::new();
                self.write_json(&next(), &mut out)?;
                Value::String(out.into())
            }
            // ---- maps
            "map_of" => {
                let (keys, values) = (list_of(next(), name)?, list_of(next(), name)?);
                if keys.len() != values.len() {
                    return Err(trap(
                        "invalid_argument",
                        format!(
                            "map_of pairs each key with a value, and has {} keys and {} values",
                            keys.len(),
                            values.len()
                        ),
                    ));
                }
                // A key given again keeps its place and takes the later value,
                // as `set` does.
                let mut entries = Entries::default();
                for (key, value) in keys.into_iter().zip(values) {
                    entries.set(key, value);
                }
                Value::Map(entries.into())
            }
            "map_keys" | "map_values" => Value::Array(
                map_of(next(), name)?
                    .iter()
                    .map(|(key, value)| if name == "map_keys" { key } else { value })
                    .cloned()
                    .collect(),
            ),
            "map_entries" => Value::Array(
                map_of(next(), name)?
                    .iter()
                    .map(|(key, value)| {
                        crate::interp::tuple_value(vec![key.clone(), value.clone()])
                    })
                    .collect(),
            ),
            "map_is_empty" => Value::Bool(map_of(next(), name)?.is_empty()),
            "map_get_or" => {
                let (map, key, fallback) = (map_of(next(), name)?, next(), next());
                map.value(&key).cloned().unwrap_or(fallback)
            }

            // ---- Option and Result
            "option_unwrap" | "result_unwrap" => match held(next(), name)? {
                Ok(value) => value,
                Err(failure) => {
                    return Err(trap("unwrap_failed", format!("unwrap on {failure}")));
                }
            },
            "option_expect" | "result_expect" => {
                let (holder, message) = (next(), next().as_str_value()?);
                match held(holder, name)? {
                    Ok(value) => value,
                    Err(_) => return Err(trap("expect_failed", message)),
                }
            }
            "option_map" => {
                let (option, f) = (next(), next());
                match held(option, name)? {
                    Ok(value) => option_some(self.apply_value(&f, vec![value])?),
                    Err(_) => option_none(),
                }
            }
            "result_map" | "result_map_err" => {
                let (result, f) = (next(), next());
                let Value::Variant { variant, value, .. } = &result else {
                    return Err(trap("type_error", format!("{name} needs a Result")));
                };
                let mapped = (variant == "Ok") == (name == "result_map");
                if mapped {
                    let payload = value.as_deref().cloned().unwrap_or(Value::Void);
                    Value::Variant {
                        enum_name: "Result".to_string(),
                        variant: variant.clone(),
                        value: Some(Box::new(self.apply_value(&f, vec![payload])?)),
                    }
                } else {
                    result
                }
            }
            "result_ok" => match held(next(), name)? {
                Ok(value) => option_some(value),
                Err(_) => option_none(),
            },

            // ---- the program
            "assert" => {
                let (condition, message) = (next().as_bool()?, next().as_str_value()?);
                if !condition {
                    return Err(trap("assertion_failed", message));
                }
                Value::Void
            }
            "panic" => return Err(trap("panic", next().as_str_value()?)),
            _ => unreachable!("every name with an arity has an arm"),
        }))
    }

    /// The built-ins that change a list or a map where it is.
    fn eval_changing_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        let arity = match name {
            "vec_sort" | "vec_reverse" | "vec_clear" | "map_clear" => 1,
            "vec_sort_by" | "vec_remove" | "vec_extend" => 2,
            "vec_swap" | "vec_insert" => 3,
            _ => return Ok(None),
        };
        expect_arity(name, args, arity)?;
        let place = self.place(&args[0], env)?;
        let rest = args[1..]
            .iter()
            .map(|arg| self.eval_expr(arg, env))
            .collect::<Result<Vec<_>, _>>()?;
        if name == "map_clear" {
            return match place.get_mut(env)? {
                Value::Map(entries) => {
                    entries.clear();
                    Ok(Some(Value::Void))
                }
                _ => Err(trap(
                    "type_error",
                    format!("clear target '{}' is not a map", place.text()),
                )),
            };
        }
        let Value::Array(items) = place.get_mut(env)? else {
            return Err(trap(
                "type_error",
                format!("{name} target '{}' is not a list", place.text()),
            ));
        };
        let out_of_range = |index: usize, len: usize| {
            trap(
                "index_out_of_bounds",
                format!(
                    "index {index} out of bounds for '{}' length {len}",
                    place.text()
                ),
            )
        };
        Ok(Some(match name {
            "vec_sort" | "vec_sort_by" => {
                // Sorted outside the list, so a comparison that traps leaves
                // the list as it was.
                let taken = items.clone();
                let done = match rest.first() {
                    None => sorted(taken.into_inner(), &mut |a, b| {
                        Ok(order(a, b)? == Ordering::Less)
                    })?,
                    Some(before) => sorted(taken.into_inner(), &mut |a, b| {
                        self.apply_value(before, vec![a.clone(), b.clone()])?
                            .as_bool()
                    })?,
                };
                *items = done.into();
                Value::Void
            }
            "vec_reverse" => {
                items.reverse();
                Value::Void
            }
            "vec_clear" => {
                items.clear();
                Value::Void
            }
            "vec_swap" => {
                let (a, b) = (count_of(&rest[0])?, count_of(&rest[1])?);
                let len = items.len();
                if a >= len || b >= len {
                    return Err(out_of_range(a.max(b), len));
                }
                items.swap(a, b);
                Value::Void
            }
            "vec_insert" => {
                let index = count_of(&rest[0])?;
                if index > items.len() {
                    return Err(out_of_range(index, items.len()));
                }
                items.insert(index, rest[1].clone());
                Value::Void
            }
            "vec_remove" => {
                let index = count_of(&rest[0])?;
                if index >= items.len() {
                    return Err(out_of_range(index, items.len()));
                }
                items.remove(index)
            }
            "vec_extend" => {
                items.extend(list_of(rest[0].clone(), name)?);
                Value::Void
            }
            _ => unreachable!("every name with an arity has an arm"),
        }))
    }

    /// A value as compact JSON: a struct is an object with its fields in the
    /// order its declaration gives them, a list an array, a map with text
    /// keys an object, `None` null and `Some(x)` x, `Ok(x)` `{"ok": x}` and
    /// `Err(e)` `{"err": e}`, an enum's variant its name or `{"Name": x}`.
    /// What has no JSON form, a function or a float that is not finite, traps.
    fn write_json(&self, value: &Value, out: &mut String) -> Result<(), String> {
        let unwritable =
            |what: String| trap("json_unwritable", format!("to_json cannot write {what}"));
        match value {
            Value::Void => out.push_str("null"),
            Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Value::Int(value) => out.push_str(&value.to_string()),
            Value::UInt(value) => out.push_str(&value.to_string()),
            Value::Float(value) if value.is_finite() => {
                out.push_str(&crate::format::float_text(*value))
            }
            Value::Float(value) => {
                return Err(unwritable(format!("{value}, which JSON has no number for")))
            }
            Value::String(text) => json_string(text, out),
            Value::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    self.write_json(item, out)?;
                }
                out.push(']');
            }
            Value::Map(entries) => {
                out.push('{');
                for (index, (key, item)) in entries.iter().enumerate() {
                    let Value::String(key) = key else {
                        return Err(unwritable(
                            "a map whose keys are not text as an object; JSON's keys are strings"
                                .to_string(),
                        ));
                    };
                    if index > 0 {
                        out.push(',');
                    }
                    json_string(key, out);
                    out.push(':');
                    self.write_json(item, out)?;
                }
                out.push('}');
            }
            Value::Struct(name, fields) if name == crate::ast::TUPLE => {
                out.push('[');
                for (index, part) in crate::interp::tuple_parts(fields).enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    self.write_json(part, out)?;
                }
                out.push(']');
            }
            Value::Struct(name, fields) => {
                // The declaration's order, so the same value is the same text.
                let order = self
                    .program
                    .structs()
                    .find(|decl| decl.name == *name)
                    .map(|decl| {
                        decl.fields
                            .iter()
                            .map(|field| field.name.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_else(|| {
                        let mut names = fields.keys().cloned().collect::<Vec<_>>();
                        names.sort();
                        names
                    });
                out.push('{');
                for (index, field) in order.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    json_string(field, out);
                    out.push(':');
                    match fields.get(field) {
                        Some(item) => self.write_json(item, out)?,
                        None => out.push_str("null"),
                    }
                }
                out.push('}');
            }
            Value::Variant {
                enum_name,
                variant,
                value,
            } => match (enum_name.as_str(), variant.as_str(), value) {
                ("Option", "None", _) => out.push_str("null"),
                ("Option", "Some", Some(item)) => self.write_json(item, out)?,
                ("Result", "Ok" | "Err", payload) => {
                    out.push_str(if variant == "Ok" {
                        "{\"ok\":"
                    } else {
                        "{\"err\":"
                    });
                    match payload {
                        Some(item) => self.write_json(item, out)?,
                        None => out.push_str("null"),
                    }
                    out.push('}');
                }
                (_, _, None) => json_string(variant, out),
                (_, _, Some(item)) => {
                    out.push('{');
                    json_string(variant, out);
                    out.push(':');
                    self.write_json(item, out)?;
                    out.push('}');
                }
            },
            other => {
                let shown = format!("{other:?}");
                let kind = shown.split(['(', ' ', '{']).next().unwrap_or("this value");
                return Err(unwritable(format!("a {kind}, which has no JSON form")));
            }
        }
        Ok(())
    }
}

/// `text` as a JSON string: quoted, with `"`, `\`, and control characters
/// escaped, and everything else as it is.
fn json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// How two values order: numbers by value, strings by code point.
fn order(left: &Value, right: &Value) -> Result<Ordering, String> {
    if let (Value::String(a), Value::String(b)) = (left, right) {
        return Ok(a.cmp(b));
    }
    Ok(if compare_numbers(left, right, "<")? {
        Ordering::Less
    } else if compare_numbers(left, right, ">")? {
        Ordering::Greater
    } else {
        Ordering::Equal
    })
}

/// A stable merge sort by `before(a, b)`: whether `a` goes before `b`. The
/// comparison may fail, which a library sort cannot carry.
fn sorted(
    items: Vec<Value>,
    before: &mut dyn FnMut(&Value, &Value) -> Result<bool, String>,
) -> Result<Vec<Value>, String> {
    if items.len() < 2 {
        return Ok(items);
    }
    let mut left = items;
    let right = left.split_off(left.len() / 2);
    let left = sorted(left, before)?;
    let right = sorted(right, before)?;
    let mut merged = Vec::with_capacity(left.len() + right.len());
    let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
    loop {
        let from_right = match (left.peek(), right.peek()) {
            // Only strictly before: equal elements keep their order.
            (Some(a), Some(b)) => before(b, a)?,
            (Some(_), None) => false,
            (None, Some(_)) => true,
            (None, None) => return Ok(merged),
        };
        merged.extend(if from_right {
            right.next()
        } else {
            left.next()
        });
    }
}

fn list_of(value: Value, name: &str) -> Result<Shared<Vec<Value>>, String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(trap("type_error", format!("{name} needs a list"))),
    }
}

pub(in crate::interp) fn bytes_of(value: Value, name: &str) -> Result<Vec<u8>, String> {
    list_of(value, name)?
        .iter()
        .map(|value| {
            u8::try_from(value.as_i64()?)
                .map_err(|_| trap("type_error", format!("{name} needs bytes, each 0 to 255")))
        })
        .collect()
}

fn map_of(value: Value, name: &str) -> Result<Shared<Entries>, String> {
    match value {
        Value::Map(entries) => Ok(entries),
        _ => Err(trap("type_error", format!("{name} needs a map"))),
    }
}

/// A count or an index: a whole number from zero.
fn count_of(value: &Value) -> Result<usize, String> {
    checked_index(value.as_i64()?)
}

fn option_of(value: Option<Value>) -> Value {
    match value {
        Some(value) => option_some(value),
        None => option_none(),
    }
}

/// What an `Option` or a `Result` holds: its `Some` or `Ok` value, or a
/// description of why there is none.
fn held(value: Value, name: &str) -> Result<Result<Value, String>, String> {
    let Value::Variant {
        enum_name,
        variant,
        value,
    } = value
    else {
        return Err(trap(
            "type_error",
            format!("{name} needs an Option or a Result"),
        ));
    };
    Ok(match (enum_name.as_str(), variant.as_str()) {
        ("Option", "Some") | ("Result", "Ok") => {
            Ok(value.map(|value| *value).unwrap_or(Value::Void))
        }
        ("Option", _) => Err("None".to_string()),
        _ => Err(match value {
            Some(error) => format!("Err({})", value_to_text(&error)),
            None => "Err".to_string(),
        }),
    })
}

fn too_large(name: &str) -> String {
    trap(
        "allocation_too_large",
        format!("{name} would make more than {MAX_BUILT} elements"),
    )
}
