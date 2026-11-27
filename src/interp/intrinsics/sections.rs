//! Built-in functions: payloads the program's own file carries (docs/project_filesystem.md).
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_sections_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        _env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "section_text" | "section_bytes" => {
                expect_arity(name, args, 1)?;
                let id = match &args[0] {
                    Expr::String(id) => id.clone(),
                    _ => {
                        return Err(trap(
                            "section_ref_not_literal",
                            format!("'{name}' needs a literal node id"),
                        ))
                    }
                };
                let item = self
                    .program
                    .items
                    .iter()
                    .find(|item| crate::ast::item_node_id(item) == id)
                    .ok_or_else(|| {
                        trap(
                            "section_ref_unknown",
                            format!("'{id}' is not a section carried in this file"),
                        )
                    })?;
                let bytes = match item {
                    crate::ast::Item::Data(section) => {
                        let mut text = section.content.join("
");
                        if name == "section_text" {
                            return Ok(Some(Value::String(text)));
                        }
                        text.push('\n');
                        text.into_bytes()
                    }
                    crate::ast::Item::Blob(section) => match &section.payload {
                        crate::ast::BlobPayload::Inline(lines) => {
                            let bytes = crate::section::decode_base64(&lines.join(""))
                                .map_err(|err| trap("blob_payload_invalid", err))?;
                            // The declared size and hash are checked here as
                            // well as by `fgx check`: a program must not read
                            // bytes that disagree with what the file says they
                            // are, whether or not the checker ran.
                            if bytes.len() as u64 != section.bytes {
                                return Err(trap(
                                    "blob_size_mismatch",
                                    format!(
                                        "blob '{id}' declares {} bytes but its payload decodes to {}",
                                        section.bytes,
                                        bytes.len()
                                    ),
                                ));
                            }
                            if let Some(declared) = &section.sha256 {
                                let actual = crate::crypto::sha256_hex(&bytes);
                                if &actual != declared {
                                    return Err(trap(
                                        "blob_hash_mismatch",
                                        format!("blob '{id}' does not match its declared sha256"),
                                    ));
                                }
                            }
                            bytes
                        }
                        crate::ast::BlobPayload::Store(path) => {
                            return Err(trap(
                                "section_payload_out_of_line",
                                format!(
                                    "blob '{id}' keeps its bytes in the store at '{path}', which a run cannot read yet; carry it inline, or extract it with `fgx fs extract` and read the file through a granted effect"
                                ),
                            ))
                        }
                    },
                    other => {
                        return Err(trap(
                            "section_ref_not_a_payload",
                            format!("'{id}' is a {} and has no payload to read", crate::ast::item_kind_name(other)),
                        ))
                    }
                };
                if name == "section_text" {
                    let text = String::from_utf8(bytes).map_err(|_| {
                        trap(
                            "section_payload_not_utf8",
                            format!("'{id}' is not valid UTF-8, so it has no text to read"),
                        )
                    })?;
                    return Ok(Some(Value::String(text)));
                }
                Ok(Some(Value::Array(
                    bytes
                        .into_iter()
                        .map(|byte| Value::Int(byte as i64))
                        .collect(),
                )))
            }
            // String library (lang.3): concatenate, measure, and stringify.
            _ => Ok(None),
        }
    }
}
