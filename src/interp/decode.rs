//! `from_json[T]` and `json_get`: JSON text into a program's own types.
//!
//! What reads is what `to_json` writes, and a little more, since the text
//! comes from others: a field the struct does not have is passed over, and a
//! missing one is `None` where the field is an `Option`. Anything else that
//! does not fit is an `Err` that says where, as `items[2].price`.

use super::*;

/// The JSON value in `text`, or why it is not one, by line and column.
pub(crate) fn read_json(text: &str) -> Result<JsonValue, String> {
    let mut parser = JsonParser::new(text);
    let read = parser.parse_value().and_then(|value| {
        parser.skip_ws();
        if parser.pos == parser.source.len() {
            Ok(value)
        } else {
            Err(trap("invalid_json", "more follows the value"))
        }
    });
    read.map_err(|error| {
        let before = &text.as_bytes()[..parser.pos.min(text.len())];
        let line = before.iter().filter(|byte| **byte == b'\n').count() + 1;
        let start = before
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |at| at + 1);
        let column = String::from_utf8_lossy(&before[start..]).chars().count() + 1;
        let why = error
            .rsplit_once("invalid_json: ")
            .map_or(error.as_str(), |(_, why)| why);
        format!("not JSON: {why}, at line {line}, column {column}")
    })
}

fn kind_of(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(value) => value.to_string(),
        JsonValue::Int(value) => value.to_string(),
        JsonValue::UInt(value) => value.to_string(),
        JsonValue::Float(value) => crate::format::float_text(*value),
        JsonValue::String(text) => {
            let short = text.chars().take(24).collect::<String>();
            let more = if short.len() < text.len() { "…" } else { "" };
            crate::json::string(&format!("{short}{more}"))
        }
        JsonValue::Array(_) => "a list".to_string(),
        JsonValue::Object(_) => "an object".to_string(),
    }
}

impl Interpreter<'_> {
    /// `from_json[T](text)`, as the `Result` the program sees.
    pub(in crate::interp) fn read_typed_json(&self, text: &str, ty: &Type) -> Value {
        let decoder = Decoder {
            program: self.program,
        };
        let read = read_json(text).and_then(|value| decoder.decode(&value, ty, ""));
        world_result(read)
    }
}

/// Reads JSON as the types a program declares.
pub(in crate::interp) struct Decoder<'p> {
    pub(in crate::interp) program: &'p Program,
}

impl Decoder<'_> {
    pub(in crate::interp) fn decode(
        &self,
        value: &JsonValue,
        ty: &Type,
        at: &str,
    ) -> Result<Value, String> {
        let wrong = |wanted: &str| {
            let place = if at.is_empty() { "the value" } else { at };
            Err(format!(
                "{place}: expected {wanted}, found {}",
                kind_of(value)
            ))
        };
        match ty {
            Type::Bool => match value {
                JsonValue::Bool(value) => Ok(Value::Bool(*value)),
                _ => wrong("true or false"),
            },
            Type::Primitive(name) if name == "str" => match value {
                JsonValue::String(text) => Ok(Value::String(text.clone().into())),
                _ => wrong("text"),
            },
            Type::Primitive(name) if matches!(name.as_str(), "f32" | "f64") => {
                let number = match value {
                    JsonValue::Int(value) => *value as f64,
                    JsonValue::UInt(value) => *value as f64,
                    JsonValue::Float(value) => *value,
                    _ => return wrong("a number"),
                };
                Ok(Value::Float(if name == "f32" {
                    f64::from(number as f32)
                } else {
                    number
                }))
            }
            Type::Primitive(name) => {
                let number = match value {
                    JsonValue::Int(value) => i128::from(*value),
                    JsonValue::UInt(value) => i128::from(*value),
                    _ => return wrong(&format!("a whole number ({name})")),
                };
                match whole_number(number, name) {
                    Some(value) => Ok(value),
                    None => wrong(&format!("a number {name} can hold")),
                }
            }
            Type::Generic { name, args } => match (name.as_str(), args.as_slice()) {
                ("Option", [inner]) => match value {
                    JsonValue::Null => Ok(option_none()),
                    _ => Ok(option_some(self.decode(value, inner, at)?)),
                },
                ("Vec", [inner]) => match value {
                    JsonValue::Array(items) => self.decode_items(items, inner, at),
                    _ => wrong("a list"),
                },
                ("Map", [_, inner]) => match value {
                    JsonValue::Object(fields) => fields
                        .iter()
                        .map(|(key, item)| {
                            let place = format!("{at}[{}]", crate::json::string(key));
                            Ok((
                                Value::String(key.clone().into()),
                                self.decode(item, inner, &place)?,
                            ))
                        })
                        .collect::<Result<Vec<_>, String>>()
                        .map(|items| Value::Map(Entries::from(items).into())),
                    _ => wrong("an object"),
                },
                ("Result", [ok, error]) => match value {
                    JsonValue::Object(fields) if fields.len() == 1 => {
                        let (key, item) = fields.iter().next().expect("it has one");
                        let (variant, inner) = match key.as_str() {
                            "ok" => ("Ok", ok),
                            "err" => ("Err", error),
                            _ => return wrong("{\"ok\": …} or {\"err\": …}"),
                        };
                        Ok(Value::Variant {
                            enum_name: "Result".to_string(),
                            variant: variant.to_string(),
                            value: Some(Box::new(self.decode(item, inner, at)?)),
                        })
                    }
                    _ => wrong("{\"ok\": …} or {\"err\": …}"),
                },
                (crate::ast::TUPLE, parts) => match value {
                    JsonValue::Array(items) if items.len() == parts.len() => items
                        .iter()
                        .zip(parts)
                        .enumerate()
                        .map(|(index, (item, ty))| self.decode(item, ty, &format!("{at}[{index}]")))
                        .collect::<Result<Vec<_>, _>>()
                        .map(super::tuple_value),
                    JsonValue::Array(items) => Err(format!(
                        "{}: expected {} items, found {}",
                        if at.is_empty() { "the value" } else { at },
                        parts.len(),
                        items.len()
                    )),
                    _ => wrong("a list"),
                },
                _ if self.program.struct_of(ty).is_some() => self.decode_named(value, ty, at),
                _ => Err(format!("from_json cannot make a {}", ty.to_human())),
            },
            Type::Array { elem, len } => match value {
                JsonValue::Array(items) if items.len().to_string() == *len.to_string() => {
                    self.decode_items(items, elem, at)
                }
                JsonValue::Array(items) => Err(format!(
                    "{}: expected {len} items, found {}",
                    if at.is_empty() { "the value" } else { at },
                    items.len()
                )),
                _ => wrong("a list"),
            },
            Type::Named(_) => self.decode_named(value, ty, at),
            Type::Void => match value {
                JsonValue::Null => Ok(Value::Void),
                _ => wrong("null"),
            },
            _ => Err(format!("from_json cannot make a {}", ty.to_human())),
        }
    }

    fn decode_items(&self, items: &[JsonValue], ty: &Type, at: &str) -> Result<Value, String> {
        items
            .iter()
            .enumerate()
            .map(|(index, item)| self.decode(item, ty, &format!("{at}[{index}]")))
            .collect::<Result<Vec<_>, _>>()
            .map(|items| Value::Array(items.into()))
    }

    fn decode_named(&self, value: &JsonValue, ty: &Type, at: &str) -> Result<Value, String> {
        let place = if at.is_empty() { "the value" } else { at };
        let (Type::Named(name) | Type::Generic { name, .. }) = ty else {
            return Err(format!("from_json cannot make a {}", ty.to_human()));
        };
        if let Some(decl) = self.program.struct_of(ty) {
            let JsonValue::Object(found) = value else {
                return Err(format!(
                    "{place}: expected an object ({name}), found {}",
                    kind_of(value)
                ));
            };
            let mut fields = HashMap::new();
            for field in &decl.fields {
                let inside = if at.is_empty() {
                    field.name.clone()
                } else {
                    format!("{at}.{}", field.name)
                };
                let optional = matches!(&field.ty, Type::Generic { name, .. } if name == "Option");
                let read = match found.get(&field.name) {
                    Some(item) => self.decode(item, &field.ty, &inside)?,
                    None if optional => option_none(),
                    None => return Err(format!("{inside}: missing")),
                };
                fields.insert(field.name.clone(), read);
            }
            return Ok(Value::Struct(name.as_str().into(), fields.into()));
        }
        let Some(decl) = self.program.enums().find(|decl| decl.name == *name) else {
            return Err(format!("from_json cannot make a {name}"));
        };
        let (variant, item) = match value {
            JsonValue::String(variant) => (variant.as_str(), None),
            JsonValue::Object(fields) if fields.len() == 1 => {
                let (variant, item) = fields.iter().next().expect("it has one");
                (variant.as_str(), Some(item))
            }
            _ => ("", None),
        };
        let choice = decl.variants.iter().find(|choice| choice.name == variant);
        let payload = match (choice.map(|choice| &choice.payload), item) {
            (Some(None), None) => None,
            (Some(Some(ty)), Some(item)) => Some(Box::new(self.decode(item, ty, at)?)),
            _ => {
                let choices = decl
                    .variants
                    .iter()
                    .map(|choice| match &choice.payload {
                        None => crate::json::string(&choice.name),
                        Some(_) => format!("{{{}: …}}", crate::json::string(&choice.name)),
                    })
                    .collect::<Vec<_>>()
                    .join(" or ");
                return Err(format!(
                    "{place}: expected {choices}, found {}",
                    kind_of(value)
                ));
            }
        };
        Ok(Value::Variant {
            enum_name: name.to_string(),
            variant: variant.to_string(),
            value: payload,
        })
    }
}

/// A whole number as a value of the integer type `name`, if it fits.
fn whole_number(number: i128, name: &str) -> Option<Value> {
    let (low, high) = match name {
        "i8" => (i128::from(i8::MIN), i128::from(i8::MAX)),
        "i16" => (i128::from(i16::MIN), i128::from(i16::MAX)),
        "i32" => (i128::from(i32::MIN), i128::from(i32::MAX)),
        "i64" | "isize" => (i128::from(i64::MIN), i128::from(i64::MAX)),
        "u8" => (0, i128::from(u8::MAX)),
        "u16" => (0, i128::from(u16::MAX)),
        "u32" => (0, i128::from(u32::MAX)),
        "u64" | "usize" => (0, i128::from(u64::MAX)),
        _ => return None,
    };
    if !(low..=high).contains(&number) {
        return None;
    }
    Some(match i64::try_from(number) {
        Ok(number) => Value::Int(number),
        Err(_) => Value::UInt(number as u64),
    })
}

/// What stands at a path in JSON text, `user.roles[0].name`: text as itself,
/// anything else as JSON. `None` if nothing is there or the text is not JSON.
pub(in crate::interp) fn json_get(text: &str, path: &str) -> Option<String> {
    let root = read_json(text).ok()?;
    let mut at = &root;
    let mut rest = path;
    while !rest.is_empty() {
        if let Some(inside) = rest.strip_prefix('[') {
            let (index, after) = inside.split_once(']')?;
            at = match (at, index.trim_matches('"')) {
                (JsonValue::Array(items), index) => items.get(index.parse::<usize>().ok()?)?,
                (JsonValue::Object(fields), key) => fields.get(key)?,
                _ => return None,
            };
            rest = after;
        } else {
            let name = rest.strip_prefix('.').unwrap_or(rest);
            let end = name.find(['.', '[']).unwrap_or(name.len());
            let JsonValue::Object(fields) = at else {
                return None;
            };
            at = fields.get(&name[..end])?;
            rest = &name[end..];
        }
    }
    Some(match at {
        JsonValue::String(text) => text.clone(),
        other => written(other),
    })
}

fn written(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(value) => value.to_string(),
        JsonValue::Int(value) => value.to_string(),
        JsonValue::UInt(value) => value.to_string(),
        JsonValue::Float(value) => crate::format::float_text(*value),
        JsonValue::String(text) => crate::json::string(text),
        JsonValue::Array(items) => {
            format!(
                "[{}]",
                items.iter().map(written).collect::<Vec<_>>().join(",")
            )
        }
        JsonValue::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, item)| format!("{}:{}", crate::json::string(key), written(item)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}
