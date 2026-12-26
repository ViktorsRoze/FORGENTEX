//! Built-in functions: agent-facing operations: signed patches, receipts, and logs.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_agent_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut Env,
    ) -> Result<Option<Value>, String> {
        match name {
            "core_agent_log_secret" | "core_runtime_agent_log_secret" => {
                expect_arity(name, args, 1)?;
                let _secret = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::Void))
            }
            "core_agent_token_amount" | "core_runtime_agent_token_amount" => {
                expect_arity(name, args, 2)?;
                let symbol = self.eval_expr(&args[0], env)?.as_str_value()?;
                let amount = self.eval_expr(&args[1], env)?.as_i64()?;
                Ok(Some(Value::String(
                    format!("token:mock:{symbol}:{amount}").into(),
                )))
            }
            "core_agent_payment_receipt" | "core_runtime_agent_payment_receipt" => {
                expect_arity(name, args, 4)?;
                let payer = self.eval_expr(&args[0], env)?.as_str_value()?;
                let payee = self.eval_expr(&args[1], env)?.as_str_value()?;
                let amount = self.eval_expr(&args[2], env)?.as_str_value()?;
                let memo_hash = self.eval_expr(&args[3], env)?.as_str_value()?;
                Ok(Some(Value::String(
                    format!(
                        "receipt:mock:{}",
                        stable_hash(&format!("{payer}:{payee}:{amount}:{memo_hash}"))
                    )
                    .into(),
                )))
            }
            "core_agent_receipt_ok" | "core_runtime_agent_receipt_ok" => {
                expect_arity(name, args, 1)?;
                let receipt = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::Bool(receipt.starts_with("receipt:mock:"))))
            }
            "core_agent_signed_patch_hash" | "core_runtime_agent_signed_patch_hash" => {
                expect_arity(name, args, 1)?;
                let patch = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(
                    format!("patch-hash:blake3:{}", stable_hash(&patch)).into(),
                )))
            }
            _ => Ok(None),
        }
    }
}
