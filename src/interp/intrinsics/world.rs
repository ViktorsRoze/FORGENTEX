//! Built-in functions: files, HTTP, programs, dates, patterns, and reading
//! JSON. Declared in `builtins.rs`; what a run may reach is `world.rs`'s.

use super::super::*;
use super::library::bytes_of;
use crate::regex::{Regex, Spans};

/// A compiled pattern, kept: a program often asks the same one in a loop.
fn compiled(pattern: &str) -> Result<std::rc::Rc<Regex>, String> {
    const KEPT: usize = 64;
    thread_local! {
        static PATTERNS: std::cell::RefCell<HashMap<String, std::rc::Rc<Regex>>> =
            std::cell::RefCell::new(HashMap::new());
    }
    PATTERNS.with(|patterns| {
        if let Some(found) = patterns.borrow().get(pattern) {
            return Ok(found.clone());
        }
        let regex = Regex::new(pattern)
            .map_err(|error| trap("invalid_pattern", format!("\"{pattern}\": {error}")))?;
        let regex = std::rc::Rc::new(regex);
        let mut patterns = patterns.borrow_mut();
        if patterns.len() >= KEPT {
            patterns.clear();
        }
        patterns.insert(pattern.to_string(), regex.clone());
        Ok(regex)
    })
}

fn piece(text: &str, spans: &Spans, group: usize) -> Value {
    let found = spans[group].map_or("", |(start, end)| &text[start..end]);
    Value::String(found.to_string().into())
}

fn texts(value: Value, name: &str) -> Result<Vec<String>, String> {
    let text = |item: &Value| item.as_str_value().map(String::from);
    match value {
        Value::Array(items) => items.iter().map(text).collect(),
        _ => Err(trap("type_error", format!("{name} needs a list of text"))),
    }
}

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_world_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        if let Some((base, ty)) = crate::builtins::typed_call(name) {
            expect_arity(base, args, 1)?;
            let given = self.eval_expr(&args[0], env)?;
            if base == "ask_all" {
                let answers = self.ask(&ty, &texts(given, base)?)?;
                return Ok(Some(Value::Array(answers.into())));
            }
            let text = given.as_str_value()?;
            if base == "ask" {
                return Ok(self.ask(&ty, &[text.to_string()])?.pop());
            }
            return Ok(Some(self.read_typed_json(&text, &ty)));
        }
        let arity = match name {
            "read_file" | "read_bytes" | "list_dir" | "file_exists" | "dir_exists" | "make_dir"
            | "remove_file" | "time_sleep_ms" => 1,
            "write_file" | "write_bytes" | "append_file" | "time_format" | "time_parse"
            | "str_matches" | "str_match_first" | "str_match_all" | "str_match_groups"
            | "json_get" => 2,
            "program_exchange" | "str_match_replace" => 3,
            "http_exchange" => 4,
            _ => return Ok(None),
        };
        expect_arity(name, args, arity)?;
        let mut values = args
            .iter()
            .map(|arg| self.eval_expr(arg, env))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter();
        let mut next = || values.next().expect("arity was checked");
        Ok(Some(match name {
            // ---- files
            "read_file" => {
                let path = next().as_str_value()?;
                world_result(self.require_io()?.read_whole(&path)?.and_then(|bytes| {
                    String::from_utf8(bytes)
                        .map(|text| Value::String(text.into()))
                        .map_err(|_| format!("{path}: not UTF-8 text"))
                }))
            }
            "read_bytes" => {
                let path = next().as_str_value()?;
                let read = self.require_io()?.read_whole(&path)?;
                world_result(read.map(|bytes| {
                    Value::Array(
                        bytes
                            .into_iter()
                            .map(|byte| Value::Int(byte.into()))
                            .collect(),
                    )
                }))
            }
            "write_file" | "append_file" => {
                let (path, text) = (next().as_str_value()?, next().as_str_value()?);
                let io = self.require_io()?;
                let written = io.write_whole(&path, text.as_bytes(), name == "append_file")?;
                world_result(written.map(|()| Value::Void))
            }
            "write_bytes" => {
                let (path, bytes) = (next().as_str_value()?, bytes_of(next(), name)?);
                let written = self.require_io()?.write_whole(&path, &bytes, false)?;
                world_result(written.map(|()| Value::Void))
            }
            "list_dir" => {
                let names = self.require_io()?.names_in(&next().as_str_value()?)?;
                world_result(names.map(|names| {
                    Value::Array(
                        names
                            .into_iter()
                            .map(|text| Value::String(text.into()))
                            .collect(),
                    )
                }))
            }
            "file_exists" | "dir_exists" => {
                let path = next().as_str_value()?;
                Value::Bool(self.require_io()?.is_there(&path, name == "dir_exists")?)
            }
            "make_dir" => {
                let made = self.require_io()?.make_folder(&next().as_str_value()?)?;
                world_result(made.map(|()| Value::Void))
            }
            "remove_file" => {
                let removed = self.require_io()?.remove(&next().as_str_value()?)?;
                world_result(removed.map(|()| Value::Void))
            }

            // ---- HTTP and programs
            "http_exchange" => {
                let (method, url) = (next().as_str_value()?, next().as_str_value()?);
                let Value::Map(headers) = next() else {
                    return Err(trap("type_error", "http_exchange needs a map of headers"));
                };
                let headers = headers
                    .iter()
                    .map(|(name, value)| {
                        let (name, value) = (name.as_str_value()?, value.as_str_value()?);
                        Ok((name.to_string(), value.to_string()))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let body = next().as_str_value()?;
                let parts = self
                    .require_net()?
                    .http_exchange(&method, &url, &headers, &body)?;
                world_result(parts.map(|parts| {
                    Value::Array(
                        parts
                            .into_iter()
                            .map(|text| Value::String(text.into()))
                            .collect(),
                    )
                }))
            }
            "program_exchange" => {
                let program = next().as_str_value()?;
                let arguments = texts(next(), name)?;
                let input = next().as_str_value()?;
                let parts = self.host.program_exchange(&program, &arguments, &input)?;
                world_result(parts.map(|parts| {
                    Value::Array(
                        parts
                            .into_iter()
                            .map(|text| Value::String(text.into()))
                            .collect(),
                    )
                }))
            }

            // ---- dates
            "time_format" => {
                let (ms, layout) = (next().as_i64()?, next().as_str_value()?);
                Value::String(
                    crate::datetime::format(ms, &layout)
                        .map_err(|error| trap("invalid_layout", error))?
                        .into(),
                )
            }
            "time_parse" => {
                let (text, layout) = (next().as_str_value()?, next().as_str_value()?);
                let read = crate::datetime::parse(&text, &layout)
                    .map_err(|error| trap("invalid_layout", error))?;
                read.map_or_else(option_none, |ms| option_some(Value::Int(ms)))
            }
            "time_sleep_ms" => {
                self.host.sleep_ms(next().as_i64()?);
                Value::Void
            }

            // ---- patterns
            "str_matches" | "str_match_first" | "str_match_groups" => {
                let (text, regex) = (next().as_str_value()?, compiled(&next().as_str_value()?)?);
                let found = regex.find_at(&text, 0);
                match name {
                    "str_matches" => Value::Bool(found.is_some()),
                    "str_match_first" => {
                        found.map_or_else(option_none, |spans| option_some(piece(&text, &spans, 0)))
                    }
                    _ => found.map_or_else(option_none, |spans| {
                        option_some(Value::Array(
                            (0..spans.len())
                                .map(|group| piece(&text, &spans, group))
                                .collect(),
                        ))
                    }),
                }
            }
            "str_match_all" => {
                let (text, regex) = (next().as_str_value()?, compiled(&next().as_str_value()?)?);
                Value::Array(
                    regex
                        .find_all(&text)
                        .iter()
                        .map(|spans| piece(&text, spans, 0))
                        .collect(),
                )
            }
            "str_match_replace" => {
                let (text, regex) = (next().as_str_value()?, compiled(&next().as_str_value()?)?);
                Value::String(regex.replace(&text, &next().as_str_value()?).into())
            }

            // ---- JSON
            _ => {
                let (text, path) = (next().as_str_value()?, next().as_str_value()?);
                decode::json_get(&text, &path).map_or_else(option_none, |found| {
                    option_some(Value::String(found.into()))
                })
            }
        }))
    }
}
