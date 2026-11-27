//! Built-in functions: the console — `print`, `println`, their standard-error
//! forms, and reading input. Declared in `builtins.rs`.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_console_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "print" | "println" | "eprint" | "eprintln" => {
                expect_arity(name, args, 1)?;
                let mut text = display_value(&self.eval_expr(&args[0], env)?)?;
                if name.ends_with("ln") {
                    text.push('\n');
                }
                self.console
                    .write(name.starts_with('e'), &text, &self.displays)?;
                Ok(Some(Value::Void))
            }
            "read_line" => {
                expect_arity(name, args, 0)?;
                Ok(Some(match self.console.read_line()? {
                    Some(line) => option_some(Value::String(line)),
                    None => option_none(),
                }))
            }
            "read_input" => {
                expect_arity(name, args, 0)?;
                Ok(Some(Value::String(self.console.read_input()?)))
            }
            _ => Ok(None),
        }
    }
}
