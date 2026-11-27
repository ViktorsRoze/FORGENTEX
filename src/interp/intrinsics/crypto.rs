//! Built-in functions: cryptography and hashing.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_crypto_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "core_hash_sha256" => {
                expect_arity(name, args, 1)?;
                let data = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(crate::crypto::sha256_hex(
                    data.as_bytes(),
                ))))
            }
            "core_hash_hmac_sha256" => {
                expect_arity(name, args, 2)?;
                let key = self.eval_expr(&args[0], env)?.as_str_value()?;
                let msg = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::String(crate::crypto::hmac_sha256_hex(
                    key.as_bytes(),
                    msg.as_bytes(),
                ))))
            }
            "core_hash_ct_eq" => {
                expect_arity(name, args, 2)?;
                let a = self.eval_expr(&args[0], env)?.as_str_value()?;
                let b = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::Bool(crate::crypto::constant_time_eq(
                    a.as_bytes(),
                    b.as_bytes(),
                ))))
            }
            "core_crypto_mock_secret_key" | "core_runtime_crypto_mock_secret_key" => {
                expect_arity(name, args, 1)?;
                let label = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(format!(
                    "secret:ed25519:{}",
                    stable_hash(&label)
                ))))
            }
            "core_crypto_public_key_ed25519" | "core_runtime_crypto_public_key_ed25519" => {
                expect_arity(name, args, 1)?;
                let secret = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(format!(
                    "public:ed25519:{}",
                    stable_hash(&secret)
                ))))
            }
            "core_crypto_hash_blake3" | "core_runtime_crypto_hash_blake3" => {
                expect_arity(name, args, 1)?;
                let message = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(format!(
                    "hash:blake3:{}:{}",
                    message.len(),
                    stable_hash(&message)
                ))))
            }
            "core_crypto_sign_ed25519" | "core_runtime_crypto_sign_ed25519" => {
                expect_arity(name, args, 2)?;
                let secret = self.eval_expr(&args[0], env)?.as_str_value()?;
                let message = self.eval_expr(&args[1], env)?.as_str_value()?;
                Ok(Some(Value::String(format!(
                    "sig:ed25519:{}",
                    stable_hash(&format!("{secret}:{message}"))
                ))))
            }
            "core_crypto_verify_ed25519" | "core_runtime_crypto_verify_ed25519" => {
                expect_arity(name, args, 3)?;
                let _public_key = self.eval_expr(&args[0], env)?.as_str_value()?;
                let _message = self.eval_expr(&args[1], env)?.as_str_value()?;
                let signature = self.eval_expr(&args[2], env)?.as_str_value()?;
                Ok(Some(Value::Bool(signature.starts_with("sig:ed25519:"))))
            }
            "core_crypto_nonce" | "core_runtime_crypto_nonce" => {
                expect_arity(name, args, 1)?;
                let label = self.eval_expr(&args[0], env)?.as_str_value()?;
                Ok(Some(Value::String(format!(
                    "nonce:{}:{}",
                    label,
                    stable_hash(&label)
                ))))
            }
            "core_crypto_export_secret_key" | "core_runtime_crypto_export_secret_key" => {
                expect_arity(name, args, 1)?;
                self.eval_expr(&args[0], env).map(Some)
            }
            "core_crypto_clone_secret_key" | "core_runtime_crypto_clone_secret_key" => {
                expect_arity(name, args, 1)?;
                self.eval_expr(&args[0], env).map(Some)
            }
            _ => Ok(None),
        }
    }
}
