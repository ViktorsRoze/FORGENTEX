//! Built-in functions: canonical JSON and binary serialization.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_serialize_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        match name {
            "core_serialize_text_len"
            | "core_runtime_serialize_text_len"
            | "core_stream_count_bytes"
            | "core_runtime_stream_count_bytes" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::Int(value.len() as i64)))
            }
            "core_serialize_json_canonical" | "core_runtime_serialize_json_canonical" => {
                expect_arity(name, args, 1)?;
                let source = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(canonical_json(&source)?.into())))
            }
            "core_serialize_json_is_canonical" | "core_runtime_serialize_json_is_canonical" => {
                expect_arity(name, args, 1)?;
                let source = self.eval_expr(&args[0], env)?.as_str_value()?;
                let canonical = canonical_json(&source);
                Ok(Some(Value::Bool(matches!(
                    canonical,
                    Ok(ref value) if value == &source
                ))))
            }
            "core_serialize_utf8_encode" | "core_runtime_serialize_utf8_encode" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_str_value()?;
                require_serialized_size(value.len(), name)?;
                Ok(Some(bytes_to_value(value.as_bytes().to_vec())))
            }
            "core_serialize_utf8_decode" | "core_runtime_serialize_utf8_decode" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?;
                let bytes = value_to_serialized_bytes(value, name)?;
                require_serialized_size(bytes.len(), name)?;
                let value = String::from_utf8(bytes)
                    .map_err(|_| trap("serialize_invalid_utf8", "bytes are not valid UTF-8"))?;
                Ok(Some(Value::String(value.into())))
            }
            "core_serialize_u16_le" | "core_runtime_serialize_u16_le" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()?;
                let value = u16::try_from(value).map_err(|_| {
                    trap(
                        "serialize_integer_range",
                        format!("{name} value {value} is outside u16"),
                    )
                })?;
                Ok(Some(bytes_to_value(value.to_le_bytes().to_vec())))
            }
            "core_serialize_u32_le" | "core_runtime_serialize_u32_le" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()?;
                let value = u32::try_from(value).map_err(|_| {
                    trap(
                        "serialize_integer_range",
                        format!("{name} value {value} is outside u32"),
                    )
                })?;
                Ok(Some(bytes_to_value(value.to_le_bytes().to_vec())))
            }
            "core_serialize_i32_le" | "core_runtime_serialize_i32_le" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_i64()?;
                let value = i32::try_from(value).map_err(|_| {
                    trap(
                        "serialize_integer_range",
                        format!("{name} value {value} is outside i32"),
                    )
                })?;
                Ok(Some(bytes_to_value(value.to_le_bytes().to_vec())))
            }
            "core_serialize_read_u16_le"
            | "core_runtime_serialize_read_u16_le"
            | "core_serialize_read_u32_le"
            | "core_runtime_serialize_read_u32_le"
            | "core_serialize_read_i32_le"
            | "core_runtime_serialize_read_i32_le" => {
                expect_arity(name, args, 2)?;
                let value = self.eval_expr(&args[0], env)?;
                let bytes = value_to_serialized_bytes(value, name)?;
                require_serialized_size(bytes.len(), name)?;
                let offset = self.eval_expr(&args[1], env)?.as_i64()?;
                let offset = usize::try_from(offset).map_err(|_| {
                    trap(
                        "serialize_bounds",
                        format!("{name} offset {offset} is outside usize"),
                    )
                })?;
                let width = if name.contains("u16") { 2 } else { 4 };
                let end = offset
                    .checked_add(width)
                    .filter(|end| *end <= bytes.len())
                    .ok_or_else(|| {
                        trap(
                            "serialize_bounds",
                            format!(
                                "{name} needs bytes [{offset}..{}) but input length is {}",
                                offset.saturating_add(width),
                                bytes.len()
                            ),
                        )
                    })?;
                let slice = &bytes[offset..end];
                let value = if name.contains("u16") {
                    i64::from(u16::from_le_bytes([slice[0], slice[1]]))
                } else if name.contains("i32") {
                    i64::from(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
                } else {
                    i64::from(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
                };
                Ok(Some(Value::Int(value)))
            }
            "core_serialize_concat" | "core_runtime_serialize_concat" => {
                expect_arity(name, args, 2)?;
                let left = value_to_serialized_bytes(self.eval_expr(&args[0], env)?, name)?;
                let right = value_to_serialized_bytes(self.eval_expr(&args[1], env)?, name)?;
                let total = left.len().checked_add(right.len()).ok_or_else(|| {
                    trap("serialize_size_limit", format!("{name} length overflow"))
                })?;
                require_serialized_size(total, name)?;
                let mut bytes = Vec::with_capacity(total);
                bytes.extend_from_slice(&left);
                bytes.extend_from_slice(&right);
                Ok(Some(bytes_to_value(bytes)))
            }
            _ => Ok(None),
        }
    }
}
