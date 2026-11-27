//! Built-in functions: the host — the clock, the environment, and random
//! numbers. Declared in `builtins.rs`; what a run may see is `host.rs`'s.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_host_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "time_now_ms" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Int(self.host.now_ms())))
            }
            "time_monotonic_ns" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Int(self.host.monotonic_ns())))
            }
            "env_get" => {
                expect_arity(name, args, 1)?;
                let Value::String(variable) = self.eval_expr(&args[0], env)? else {
                    return Err(trap("type_error", "env_get takes a variable's name"));
                };
                match self
                    .host
                    .env_get(&variable)
                    .map_err(|error| trap("env_not_granted", error))?
                {
                    Some(value) => Ok(Some(option_some(Value::String(value)))),
                    None => Ok(Some(option_none())),
                }
            }
            "random_int" => {
                expect_arity(name, args, 2)?;
                let low = self.eval_expr(&args[0], env)?.as_i64()?;
                let high = self.eval_expr(&args[1], env)?.as_i64()?;
                let value = self
                    .host
                    .int_between(low, high)
                    .map_err(|error| trap("invalid_range", error))?;
                Ok(Some(Value::Int(value)))
            }
            "random_float" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::Float(self.host.unit_float())))
            }
            "random_seed" => {
                expect_arity(name, args, 1)?;
                let seed = self.eval_expr(&args[0], env)?.as_i64()?;
                self.host.reseed(seed as u64);
                Ok(Some(Value::Void))
            }
            _ => Ok(None),
        }
    }
}
