//! Built-in functions: the filesystem, paths, and streams, behind the effects that grant them.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_files_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        match name {
            "core_path_parse" | "core_runtime_path_parse" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(
                    normalize_portable_path(&value)
                        .map_err(|error| trap("path_invalid", error))?
                        .into(),
                )))
            }
            "core_path_join" | "core_runtime_path_join" => {
                expect_arity(name, args, 2)?;
                let base = self.eval_expr(&args[0], env)?.as_str_value()?;
                let child = self.eval_expr(&args[1], env)?.as_str_value()?;
                let base =
                    normalize_portable_path(&base).map_err(|error| trap("path_invalid", error))?;
                let child =
                    normalize_portable_path(&child).map_err(|error| trap("path_invalid", error))?;
                Ok(Some(Value::String(
                    normalize_portable_path(&format!("{base}/{child}"))
                        .map_err(|error| trap("path_invalid", error))?
                        .into(),
                )))
            }
            "core_path_parent" | "core_runtime_path_parent" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path =
                    normalize_portable_path(&path).map_err(|error| trap("path_invalid", error))?;
                let value = path
                    .rsplit_once('/')
                    .map(|(parent, _)| Box::new(Value::String(parent.to_string().into())));
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: if value.is_some() { "Some" } else { "None" }.to_string(),
                    value,
                }))
            }
            "core_path_file_name" | "core_runtime_path_file_name" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path =
                    normalize_portable_path(&path).map_err(|error| trap("path_invalid", error))?;
                Ok(Some(Value::String(
                    path.rsplit('/').next().unwrap_or(&path).to_string().into(),
                )))
            }
            "core_path_extension" | "core_runtime_path_extension" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path =
                    normalize_portable_path(&path).map_err(|error| trap("path_invalid", error))?;
                let file_name = path.rsplit('/').next().unwrap_or(&path);
                let extension = file_name
                    .rsplit_once('.')
                    .filter(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
                    .map(|(_, extension)| extension)
                    .unwrap_or("");
                Ok(Some(Value::String(extension.to_string().into())))
            }
            "core_path_to_str" | "core_runtime_path_to_str" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(
                    normalize_portable_path(&path)
                        .map_err(|error| trap("path_invalid", error))?
                        .into(),
                )))
            }
            "core_path_starts_with" | "core_runtime_path_starts_with" => {
                expect_arity(name, args, 2)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let base = self.eval_expr(&args[1], env)?.as_str_value()?;
                let path =
                    normalize_portable_path(&path).map_err(|error| trap("path_invalid", error))?;
                let base =
                    normalize_portable_path(&base).map_err(|error| trap("path_invalid", error))?;
                Ok(Some(Value::Bool(portable_path_starts_with(&path, &base))))
            }
            "core_io_read_file" | "core_runtime_io_read_file" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::String(io.read_file(&path)?.into())))
            }
            "core_io_read_bytes" | "core_runtime_io_read_bytes" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Array(
                    io.read_bytes(&path)?
                        .into_iter()
                        .map(|byte| Value::Int(i64::from(byte)))
                        .collect(),
                )))
            }
            "core_io_list_dir" | "core_runtime_io_list_dir" => {
                expect_arity(name, args, 1)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Array(io.list_dir(&path)?.into())))
            }
            "core_io_write_file" | "core_runtime_io_write_file" => {
                expect_arity(name, args, 2)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let contents = self.eval_expr(&args[1], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(io.write_file(&path, &contents)? as i64)))
            }
            "core_io_write_file_atomic" | "core_runtime_io_write_file_atomic" => {
                expect_arity(name, args, 2)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let contents = self.eval_expr(&args[1], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(
                    io.write_file_atomic(&path, &contents)? as i64
                )))
            }
            "core_io_write_bytes_atomic" | "core_runtime_io_write_bytes_atomic" => {
                expect_arity(name, args, 2)?;
                let path = self.eval_expr(&args[0], env)?.as_str_value()?;
                let value = self.eval_expr(&args[1], env)?;
                let bytes = value_to_bytes(value, name)?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(
                    io.write_bytes_atomic(&path, &bytes)? as i64
                )))
            }
            "core_io_publish_text_artifact" | "core_runtime_io_publish_text_artifact" => {
                expect_arity(name, args, 3)?;
                let artifact = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path = self.eval_expr(&args[1], env)?.as_str_value()?;
                let contents = self.eval_expr(&args[2], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(io.publish_artifact(
                    "publish_artifact_text",
                    &artifact,
                    &path,
                    contents.as_bytes(),
                )? as i64)))
            }
            "core_io_publish_bytes_artifact" | "core_runtime_io_publish_bytes_artifact" => {
                expect_arity(name, args, 3)?;
                let artifact = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path = self.eval_expr(&args[1], env)?.as_str_value()?;
                let value = self.eval_expr(&args[2], env)?;
                let bytes = value_to_bytes(value, name)?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(io.publish_artifact(
                    "publish_artifact_bytes",
                    &artifact,
                    &path,
                    &bytes,
                )? as i64)))
            }
            "core_io_copy_file" | "core_runtime_io_copy_file" => {
                expect_arity(name, args, 2)?;
                let src = self.eval_expr(&args[0], env)?.as_str_value()?;
                let dst = self.eval_expr(&args[1], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(io.copy_file(&src, &dst)? as i64)))
            }
            "core_io_copy_file_atomic" | "core_runtime_io_copy_file_atomic" => {
                expect_arity(name, args, 2)?;
                let src = self.eval_expr(&args[0], env)?.as_str_value()?;
                let dst = self.eval_expr(&args[1], env)?.as_str_value()?;
                let io = self.require_io()?;
                Ok(Some(Value::Int(io.copy_file_atomic(&src, &dst)? as i64)))
            }
            "core_fs_scope_read"
            | "core_runtime_fs_scope_read"
            | "core_fs_scope_write"
            | "core_runtime_fs_scope_write" => {
                expect_arity(name, args, 1)?;
                let scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::Bool(!scope.trim().is_empty())))
            }
            "core_fs_read_text" | "core_runtime_fs_read_text" => {
                expect_arity(name, args, 2)?;
                let scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let path = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(ok_string(mock_file_contents(&scope, &path))))
            }
            "core_fs_write_text" | "core_runtime_fs_write_text" => {
                expect_arity(name, args, 3)?;
                let _scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let _path = self.eval_expr(&args[1], env)?.as_str_value()?;
                let contents = self.eval_expr(&args[2], env)?.as_str_value()?;
                Ok(Some(ok_usize(contents.len())))
            }
            "core_fs_copy_text" | "core_runtime_fs_copy_text" => {
                expect_arity(name, args, 3)?;
                let scope = self.eval_expr(&args[0], env)?.as_str_value()?;
                let source = self.eval_expr(&args[1], env)?.as_str_value()?;
                let _dest = self.eval_expr(&args[2], env)?.as_str_value()?;
                Ok(Some(ok_usize(mock_file_contents(&scope, &source).len())))
            }
            _ => Ok(None),
        }
    }
}
