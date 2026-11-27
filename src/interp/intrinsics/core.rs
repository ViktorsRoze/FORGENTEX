//! Built-in functions: values: strings, collections, Option and Result, math, bits, memory, and slices.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_core_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "Some" | "core_option_some_u8" => {
                expect_arity(name, args, 1)?;
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: "Some".to_string(),
                    value: Some(Box::new(self.eval_expr(&args[0], env)?)),
                }))
            }
            "None" | "core_option_none_u8" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: "None".to_string(),
                    value: None,
                }))
            }
            // Growable Vec<T> (lang.3), backed by the array value. `push`/`pop`
            // mutate the vec in place, so they take the vec as a variable.
            "vec_new" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Array(Vec::new())))
            }
            // `push` and `pop` change a list where it is, so they take a place:
            // a variable, a field, or an element (`bag.items.push(x)`).
            "push" => {
                expect_arity(name, args, 2)?;
                let place = self.place(&args[0], env)?;
                let item = self.eval_expr(&args[1], env)?;
                match place.get_mut(env)? {
                    Value::Array(items) => {
                        items.push(item);
                        Ok(Some(Value::Void))
                    }
                    _ => Err(trap(
                        "type_error",
                        format!("push target '{}' is not a list", place.text()),
                    )),
                }
            }
            "pop" => {
                expect_arity(name, args, 1)?;
                let place = self.place(&args[0], env)?;
                match place.get_mut(env)? {
                    Value::Array(items) => Ok(Some(match items.pop() {
                        Some(value) => option_some(value),
                        None => option_none(),
                    })),
                    _ => Err(trap(
                        "type_error",
                        format!("pop target '{}' is not a list", place.text()),
                    )),
                }
            }
            // Payloads the file itself carries (docs/project_filesystem.md).
            // Reading one is not I/O: the bytes are in the program, so this
            // needs no effect and grants no authority. An out-of-line payload
            // *would* be a file read, and is refused rather than quietly
            // reaching outside the program.
            "str_concat" => {
                expect_arity(name, args, 2)?;
                let left = self.eval_expr(&args[0], env)?.as_str_value()?;
                let right = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::String(format!("{left}{right}"))))
            }
            "str_len" => {
                expect_arity(name, args, 1)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::Int(text.len() as i64)))
            }
            "int_to_str" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()?;
                Ok(Some(Value::String(value.to_string())))
            }
            // Everyday text (lang.5). Case mapping is Unicode's, so it may
            // change a string's length in bytes.
            "str_trim" | "str_to_upper" | "str_to_lower" => {
                expect_arity(name, args, 1)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(match name {
                    "str_trim" => text.trim().to_string(),
                    "str_to_upper" => text.to_uppercase(),
                    _ => text.to_lowercase(),
                })))
            }
            "str_starts_with" | "str_ends_with" => {
                expect_arity(name, args, 2)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let part = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::Bool(if name == "str_starts_with" {
                    text.starts_with(&part)
                } else {
                    text.ends_with(&part)
                })))
            }
            "str_replace" => {
                expect_arity(name, args, 3)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let from = self.eval_expr(&args[1], env)?.as_str_value()?;
                let to = self.eval_expr(&args[2], env)?.as_str_value()?;
                // An empty pattern matches between every character; asking for
                // that is more likely a mistake than a request.
                if from.is_empty() {
                    return Err(trap(
                        "empty_pattern",
                        "str_replace pattern must be non-empty",
                    ));
                }
                Ok(Some(Value::String(text.replace(&from, &to))))
            }
            // Parsing answers with an Option rather than trapping, since text
            // that is not a number is an ordinary outcome, not a fault. A float
            // must be finite: "inf" and "NaN" are not numbers a program reads.
            "str_to_int" => {
                expect_arity(name, args, 1)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(match text.parse::<i64>() {
                    Ok(value) => option_some(Value::Int(value)),
                    Err(_) => option_none(),
                }))
            }
            "str_to_float" => {
                expect_arity(name, args, 1)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(match text.parse::<f64>() {
                    Ok(value) if value.is_finite() => option_some(Value::Float(value)),
                    _ => option_none(),
                }))
            }
            // Lists and functions (lang.5): the function is called once per
            // element, in order; `any`, `all`, and `find` stop at the first
            // element that decides the answer, and every one stops at an error.
            "vec_map" | "vec_filter" | "vec_any" | "vec_all" | "vec_find" => {
                expect_arity(name, args, 2)?;
                let Value::Array(items) = self.eval_expr(&args[0], env)? else {
                    return Err(trap("type_error", format!("{name} needs a list")));
                };
                let function = self.eval_expr(&args[1], env)?;
                let mut kept = Vec::new();
                for item in items {
                    let answer = self.apply_value(&function, vec![item.clone()])?;
                    match name {
                        "vec_map" => kept.push(answer),
                        "vec_filter" if answer.as_bool()? => kept.push(item),
                        "vec_any" if answer.as_bool()? => return Ok(Some(Value::Bool(true))),
                        "vec_all" if !answer.as_bool()? => return Ok(Some(Value::Bool(false))),
                        "vec_find" if answer.as_bool()? => return Ok(Some(option_some(item))),
                        _ => {}
                    }
                }
                Ok(Some(match name {
                    "vec_any" => Value::Bool(false),
                    "vec_all" => Value::Bool(true),
                    "vec_find" => option_none(),
                    _ => Value::Array(kept),
                }))
            }
            "vec_fold" => {
                expect_arity(name, args, 3)?;
                let Value::Array(items) = self.eval_expr(&args[0], env)? else {
                    return Err(trap("type_error", "vec_fold needs a list"));
                };
                let mut accumulator = self.eval_expr(&args[1], env)?;
                let function = self.eval_expr(&args[2], env)?;
                for item in items {
                    accumulator = self.apply_value(&function, vec![accumulator, item])?;
                }
                Ok(Some(accumulator))
            }
            "vec_contains" => {
                expect_arity(name, args, 2)?;
                let Value::Array(items) = self.eval_expr(&args[0], env)? else {
                    return Err(trap("type_error", "vec_contains needs a list"));
                };
                let needle = self.eval_expr(&args[1], env)?;
                Ok(Some(Value::Bool(items.contains(&needle))))
            }
            "vec_join" => {
                expect_arity(name, args, 2)?;
                let Value::Array(parts) = self.eval_expr(&args[0], env)? else {
                    return Err(trap("type_error", "vec_join needs a list of strings"));
                };
                let separator = self.eval_expr(&args[1], env)?.as_str_value()?;
                let parts = parts
                    .iter()
                    .map(Value::as_str_value)
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Some(Value::String(parts.join(&separator))))
            }
            "str_slice" => {
                expect_arity(name, args, 3)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let start = checked_index(self.eval_expr(&args[1], env)?.as_i64()?)?;
                let end = checked_index(self.eval_expr(&args[2], env)?.as_i64()?)?;
                match text.get(start..end) {
                    Some(slice) => Ok(Some(Value::String(slice.to_string()))),
                    None => Err(trap(
                        "slice_out_of_bounds",
                        format!(
                            "byte range {start}..{end} is invalid for string of length {}",
                            text.len()
                        ),
                    )),
                }
            }
            "str_find" => {
                expect_arity(name, args, 2)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let needle = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(match text.find(&needle) {
                    Some(index) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        value: Some(Box::new(Value::Int(index as i64))),
                    },
                    None => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        value: None,
                    },
                }))
            }
            "str_contains" => {
                expect_arity(name, args, 2)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let needle = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::Bool(text.contains(&needle))))
            }
            "str_split" => {
                expect_arity(name, args, 2)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                let sep = self.eval_expr(&args[1], env)?.as_str_value()?;
                if sep.is_empty() {
                    return Err(trap(
                        "empty_separator",
                        "str_split separator must be non-empty",
                    ));
                }
                Ok(Some(Value::Array(
                    text.split(&sep)
                        .map(|part| Value::String(part.to_string()))
                        .collect(),
                )))
            }
            // Growable Map[K, V] (lang.3). Like push/pop, the mutators take the
            // map as a variable and update the binding in place.
            "map_new" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Map(Vec::new())))
            }
            "map_set" => {
                expect_arity(name, args, 3)?;
                let place = self.place(&args[0], env)?;
                let key = self.eval_expr(&args[1], env)?;
                let value = self.eval_expr(&args[2], env)?;
                match place.get_mut(env)? {
                    Value::Map(entries) => {
                        match entries.iter_mut().find(|(k, _)| *k == key) {
                            Some((_, existing)) => *existing = value,
                            None => entries.push((key, value)),
                        }
                        Ok(Some(Value::Void))
                    }
                    _ => Err(trap(
                        "type_error",
                        format!("map_set target '{}' is not a map", place.text()),
                    )),
                }
            }
            "map_get" => {
                expect_arity(name, args, 2)?;
                let map = self.eval_expr(&args[0], env)?;
                let key = self.eval_expr(&args[1], env)?;
                let Value::Map(entries) = map else {
                    return Err(trap("type_error", "map_get expects a map"));
                };
                Ok(Some(match entries.iter().find(|(k, _)| *k == key) {
                    Some((_, value)) => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        value: Some(Box::new(value.clone())),
                    },
                    None => Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        value: None,
                    },
                }))
            }
            "map_has" => {
                expect_arity(name, args, 2)?;
                let map = self.eval_expr(&args[0], env)?;
                let key = self.eval_expr(&args[1], env)?;
                let Value::Map(entries) = map else {
                    return Err(trap("type_error", "map_has expects a map"));
                };
                Ok(Some(Value::Bool(entries.iter().any(|(k, _)| *k == key))))
            }
            "map_remove" => {
                expect_arity(name, args, 2)?;
                let place = self.place(&args[0], env)?;
                let key = self.eval_expr(&args[1], env)?;
                match place.get_mut(env)? {
                    Value::Map(entries) => {
                        Ok(Some(match entries.iter().position(|(k, _)| *k == key) {
                            Some(index) => option_some(entries.remove(index).1),
                            None => option_none(),
                        }))
                    }
                    _ => Err(trap(
                        "type_error",
                        format!("map_remove target '{}' is not a map", place.text()),
                    )),
                }
            }
            // `Ok()` is the success of a `Result[void, E]`: there is no value
            // to carry.
            "Ok" if args.is_empty() => Ok(Some(Value::Variant {
                enum_name: "Result".to_string(),
                variant: "Ok".to_string(),
                value: Some(Box::new(Value::Void)),
            })),
            "Ok" | "core_result_ok_u8" => {
                expect_arity(name, args, 1)?;
                Ok(Some(Value::Variant {
                    enum_name: "Result".to_string(),
                    variant: "Ok".to_string(),
                    value: Some(Box::new(self.eval_expr(&args[0], env)?)),
                }))
            }
            "Err" | "core_result_err_u8" => {
                expect_arity(name, args, 1)?;
                Ok(Some(Value::Variant {
                    enum_name: "Result".to_string(),
                    variant: "Err".to_string(),
                    value: Some(Box::new(self.eval_expr(&args[0], env)?)),
                }))
            }
            "is_some"
            | "is_none"
            | "is_ok"
            | "is_err"
            | "core_option_is_some_u8"
            | "core_option_is_none_u8"
            | "core_result_is_ok_u8"
            | "core_result_is_err_u8" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?;
                let canonical = match name {
                    "core_option_is_some_u8" => "is_some",
                    "core_option_is_none_u8" => "is_none",
                    "core_result_is_ok_u8" => "is_ok",
                    "core_result_is_err_u8" => "is_err",
                    other => other,
                };
                let result = match (canonical, value) {
                    (
                        "is_some",
                        Value::Variant {
                            enum_name, variant, ..
                        },
                    ) if enum_name == "Option" => variant == "Some",
                    (
                        "is_none",
                        Value::Variant {
                            enum_name, variant, ..
                        },
                    ) if enum_name == "Option" => variant == "None",
                    (
                        "is_ok",
                        Value::Variant {
                            enum_name, variant, ..
                        },
                    ) if enum_name == "Result" => variant == "Ok",
                    (
                        "is_err",
                        Value::Variant {
                            enum_name, variant, ..
                        },
                    ) if enum_name == "Result" => variant == "Err",
                    _ => {
                        return Err(trap(
                            "type_error",
                            format!("{name} requires matching Option/Result value"),
                        ))
                    }
                };
                Ok(Some(Value::Bool(result)))
            }
            "unwrap_or" | "core_option_unwrap_or_u8" | "core_result_unwrap_or_u8" => {
                expect_arity(name, args, 2)?;
                let value = self.eval_expr(&args[0], env)?;
                let fallback = self.eval_expr(&args[1], env)?;
                let unwrapped = match value {
                    Value::Variant {
                        enum_name,
                        variant,
                        value,
                    } if (enum_name == "Option" && variant == "Some")
                        || (enum_name == "Result" && variant == "Ok") =>
                    {
                        value.map(|value| *value).unwrap_or(Value::Void)
                    }
                    Value::Variant { .. } => fallback,
                    _ => {
                        return Err(trap(
                            "type_error",
                            "unwrap_or requires Option or Result value",
                        ))
                    }
                };
                Ok(Some(unwrapped))
            }
            // Notebook output. `show` picks a presentation by the value's shape;
            // `markdown` displays prose as prose.
            "show" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?;
                let display = self.display_for(&value);
                self.displays.borrow_mut().push(display);
                Ok(Some(Value::Void))
            }
            "bar_chart" | "line_chart" => {
                expect_arity(name, args, 3)?;
                let title = self.eval_expr(&args[0], env)?.as_str_value()?;
                let Value::Array(labels) = self.eval_expr(&args[1], env)? else {
                    return Err(trap(
                        "type_error",
                        format!("{name}'s labels must be a list"),
                    ));
                };
                let labels = labels
                    .iter()
                    .map(Value::as_str_value)
                    .collect::<Result<Vec<_>, _>>()?;
                let series = match self.eval_expr(&args[2], env)? {
                    Value::Array(values) => vec![crate::chart::Series {
                        name: title.clone(),
                        values: chart_numbers(&values)?,
                    }],
                    Value::Map(entries) if name == "line_chart" => entries
                        .iter()
                        .map(|(key, value)| {
                            let Value::Array(values) = value else {
                                return Err(trap(
                                    "type_error",
                                    "each series must be a list of numbers",
                                ));
                            };
                            Ok(crate::chart::Series {
                                name: key.as_str_value()?,
                                values: chart_numbers(values)?,
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?,
                    _ => {
                        return Err(trap(
                            "type_error",
                            format!("{name}'s values must be a list of numbers"),
                        ))
                    }
                };
                if series.len() > crate::chart::MAX_SERIES {
                    return Err(trap(
                        "chart_series",
                        format!(
                            "a chart shows at most {} series, not {}; fold the rest into one, or chart them separately",
                            crate::chart::MAX_SERIES,
                            series.len()
                        ),
                    ));
                }
                if let Some(short) = series
                    .iter()
                    .find(|series| series.values.len() != labels.len())
                {
                    return Err(trap(
                        "chart_shape",
                        format!(
                            "series '{}' has {} values for {} labels",
                            short.name,
                            short.values.len(),
                            labels.len()
                        ),
                    ));
                }
                let chart = crate::chart::Chart {
                    kind: if name == "bar_chart" {
                        crate::chart::ChartKind::Bar
                    } else {
                        crate::chart::ChartKind::Line
                    },
                    title,
                    labels,
                    series,
                };
                self.displays.borrow_mut().push(chart_display(&chart));
                Ok(Some(Value::Void))
            }
            "markdown" => {
                expect_arity(name, args, 1)?;
                let text = self.eval_expr(&args[0], env)?.as_str_value()?;
                self.displays.borrow_mut().push(Display {
                    mime: "text/markdown".to_string(),
                    data: crate::json::string(&text),
                    also: Vec::new(),
                });
                Ok(Some(Value::Void))
            }
            // Values are already independent in the interpreter, so a clone is
            // the value itself; what `clone` changes is what the checker allows.
            "clone" => {
                expect_arity(name, args, 1)?;
                Ok(Some(self.eval_expr(&args[0], env)?))
            }
            // The error is evaluated whether or not it is needed, as for any
            // argument; `ok_or` is a call, not a branch.
            "ok_or" => {
                expect_arity(name, args, 2)?;
                let value = self.eval_expr(&args[0], env)?;
                let error = self.eval_expr(&args[1], env)?;
                let Value::Variant {
                    enum_name,
                    variant,
                    value: payload,
                } = value
                else {
                    return Err(trap("type_error", "ok_or requires an Option value"));
                };
                if enum_name != "Option" {
                    return Err(trap("type_error", "ok_or requires an Option value"));
                }
                let (variant, value) = if variant == "Some" {
                    ("Ok", payload.unwrap_or_else(|| Box::new(Value::Void)))
                } else {
                    ("Err", Box::new(error))
                };
                Ok(Some(Value::Variant {
                    enum_name: "Result".to_string(),
                    variant: variant.to_string(),
                    value: Some(value),
                }))
            }
            "core_mem_is_aligned_i16" => {
                expect_arity(name, args, 2)?;
                Ok(Some(Value::Bool(false)))
            }
            "core_slice_len_i16" | "core_slice_len_u8" | "core_slice_len_mut_i16" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?;
                let Value::Array(values) = value else {
                    return Err(trap("type_error", format!("{name} requires a slice value")));
                };
                Ok(Some(Value::Int(values.len() as i64)))
            }
            "core_slice_require_same_len_i16" | "core_slice_require_mut_same_len_i16" => {
                expect_arity(name, args, 2)?;
                let left = self.eval_expr(&args[0], env)?;
                let right = self.eval_expr(&args[1], env)?;
                let (Value::Array(left), Value::Array(right)) = (left, right) else {
                    return Err(trap("type_error", format!("{name} requires slice values")));
                };
                if left.len() != right.len() {
                    return Err(trap(
                        "require_failed",
                        format!("{name} length mismatch {} != {}", left.len(), right.len()),
                    ));
                }
                Ok(Some(Value::Void))
            }
            "core_slice_copy_i16" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(dst_name) = &args[0] else {
                    return Err(trap(
                        "unsupported_assignment",
                        "core_slice_copy_i16 destination must be a direct variable",
                    ));
                };
                let source = self.eval_expr(&args[1], env)?;
                let Value::Array(source) = source else {
                    return Err(trap(
                        "type_error",
                        "core_slice_copy_i16 source is not a slice",
                    ));
                };
                let dst = env.get_mut(dst_name).ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown symbol '{dst_name}'"))
                })?;
                let Value::Array(values) = dst else {
                    return Err(trap("type_error", format!("{dst_name} is not a slice")));
                };
                if values.len() != source.len() {
                    return Err(trap(
                        "require_failed",
                        format!(
                            "core_slice_copy_i16 length mismatch {} != {}",
                            values.len(),
                            source.len()
                        ),
                    ));
                }
                *values = source;
                Ok(Some(Value::Void))
            }
            "core_math_clamp_i16" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_f64()?;
                Ok(Some(Value::Int(clamp_i16(value))))
            }
            "core_math_saturating_add_i16" => {
                expect_arity(name, args, 2)?;
                let left = self.eval_expr(&args[0], env)?.as_i64()?;
                let right = self.eval_expr(&args[1], env)?.as_i64()?;
                Ok(Some(Value::Int((left + right).clamp(-32768, 32767))))
            }
            "core_math_checked_add_i32"
            | "core_math_checked_sub_i32"
            | "core_math_checked_mul_i32" => {
                expect_arity(name, args, 2)?;
                let left = self.eval_expr(&args[0], env)?.as_i64()?;
                let right = self.eval_expr(&args[1], env)?.as_i64()?;
                let value = match name {
                    "core_math_checked_add_i32" => left.checked_add(right),
                    "core_math_checked_sub_i32" => left.checked_sub(right),
                    "core_math_checked_mul_i32" => left.checked_mul(right),
                    _ => None,
                }
                .ok_or_else(|| trap("integer_overflow", format!("{name} overflow")))?;
                Ok(Some(Value::Int(checked_i32(value, name)?)))
            }
            "core_bits_extract_u8" => {
                expect_arity(name, args, 3)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()? as u8;
                let shift = self.eval_expr(&args[1], env)?.as_i64()?;
                let mask = self.eval_expr(&args[2], env)?.as_i64()? as u8;
                if !(0..8).contains(&shift) {
                    return Err(trap("invalid_shift", format!("invalid u8 shift {shift}")));
                }
                Ok(Some(Value::Int(i64::from((value >> shift) & mask))))
            }
            "core_bits_popcount_u32" | "core_bits_clz_u32" | "core_bits_ctz_u32" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()? as u32;
                let out = match name {
                    "core_bits_popcount_u32" => value.count_ones(),
                    "core_bits_clz_u32" => value.leading_zeros(),
                    "core_bits_ctz_u32" => value.trailing_zeros(),
                    _ => unreachable!(),
                };
                Ok(Some(Value::Int(i64::from(out))))
            }
            "core_bits_rotl_u32" => {
                expect_arity(name, args, 2)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()? as u32;
                let amount = self.eval_expr(&args[1], env)?.as_i64()? as u32;
                Ok(Some(Value::Int(i64::from(value.rotate_left(amount)))))
            }
            _ => Ok(None),
        }
    }
}
