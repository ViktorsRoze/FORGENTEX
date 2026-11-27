//! Places: what a program can write to.
//!
//! A place is a variable, a field of a place, or an element of a place, in
//! any combination: `count`, `point.x`, `grid[row][col]`, `bag.items[0].name`.
//! An assignment stores into one, a compound assignment reads and then stores
//! into one, and a built-in that changes its first argument (`push`, `pop`,
//! `map_set`) changes one.
//!
//! A place is resolved before it is used: its index expressions are evaluated
//! once, left to right, and what remains is a variable and a path into it. So
//! `hist[bucket(v)] += 1` calls `bucket` once, and a place that is read and
//! then written is the same place both times.

use super::*;

/// One step from a value into part of it.
enum Step<'e> {
    Field(&'e str),
    Index(usize),
}

/// A place with its indices evaluated.
pub(super) struct Place<'e> {
    target: &'e Expr,
    root: &'e str,
    steps: Vec<Step<'e>>,
}

impl Interpreter<'_> {
    /// Resolve a place expression, evaluating each index in it once.
    pub(super) fn place<'e>(
        &self,
        target: &'e Expr,
        env: &mut HashMap<String, Value>,
    ) -> Result<Place<'e>, String> {
        let mut steps = Vec::new();
        let root = self.place_steps(target, target, env, &mut steps)?;
        Ok(Place {
            target,
            root,
            steps,
        })
    }

    /// The same place with each index evaluated and written as a number, so
    /// it can be resolved again without evaluating anything a second time.
    pub(super) fn settle_place(
        &self,
        target: &Expr,
        env: &mut HashMap<String, Value>,
    ) -> Result<Expr, String> {
        Ok(match target {
            Expr::Field { base, field } => Expr::Field {
                base: Box::new(self.settle_place(base, env)?),
                field: field.clone(),
            },
            Expr::Index { base, index } => {
                let base = self.settle_place(base, env)?;
                let index = checked_index(self.eval_expr(index, env)?.as_i64()?)?;
                Expr::Index {
                    base: Box::new(base),
                    index: Box::new(Expr::Int(index as i64)),
                }
            }
            other => other.clone(),
        })
    }

    fn place_steps<'e>(
        &self,
        whole: &Expr,
        target: &'e Expr,
        env: &mut HashMap<String, Value>,
        steps: &mut Vec<Step<'e>>,
    ) -> Result<&'e str, String> {
        match target {
            Expr::Var(name) => Ok(name),
            Expr::Field { base, field } => {
                let root = self.place_steps(whole, base, env, steps)?;
                steps.push(Step::Field(field));
                Ok(root)
            }
            Expr::Index { base, index } => {
                let root = self.place_steps(whole, base, env, steps)?;
                let index = checked_index(self.eval_expr(index, env)?.as_i64()?)?;
                steps.push(Step::Index(index));
                Ok(root)
            }
            _ => Err(trap(
                "not_a_place",
                format!(
                    "`{}` is not a place a value can be stored in; a place is a variable, a field, or an element",
                    crate::format::format_expr(whole)
                ),
            )),
        }
    }
}

impl Place<'_> {
    /// The value at this place, to read or to change where it is.
    pub(super) fn get_mut<'v>(
        &self,
        env: &'v mut HashMap<String, Value>,
    ) -> Result<&'v mut Value, String> {
        let mut value = env
            .get_mut(self.root)
            .ok_or_else(|| trap("unknown_symbol", format!("unknown symbol '{}'", self.root)))?;
        for (taken, step) in self.steps.iter().enumerate() {
            value = match (step, value) {
                (Step::Field(field), Value::Struct(_, fields)) => {
                    fields.get_mut(*field).ok_or_else(|| {
                        trap(
                            "unknown_field",
                            format!("'{}' has no field '{field}'", self.text_through(taken)),
                        )
                    })?
                }
                (Step::Field(field), _) => {
                    return Err(trap(
                        "type_error",
                        format!(
                            "'{}' is not a struct, so it has no field '{field}'",
                            self.text_through(taken)
                        ),
                    ))
                }
                (Step::Index(index), Value::Array(items)) => {
                    let len = items.len();
                    items.get_mut(*index).ok_or_else(|| {
                        trap(
                            "index_out_of_bounds",
                            format!(
                                "index {index} out of bounds for '{}' length {len}",
                                self.text_through(taken)
                            ),
                        )
                    })?
                }
                (Step::Index(_), _) => {
                    return Err(trap(
                        "type_error",
                        format!("'{}' is not a list", self.text_through(taken)),
                    ))
                }
            };
        }
        Ok(value)
    }

    /// Store a value at this place. Assigning to a plain variable binds it.
    pub(super) fn set(&self, env: &mut HashMap<String, Value>, value: Value) -> Result<(), String> {
        if self.steps.is_empty() {
            env.insert(self.root.to_string(), value);
        } else {
            *self.get_mut(env)? = value;
        }
        Ok(())
    }

    /// The place as the program wrote it, for a message.
    pub(super) fn text(&self) -> String {
        crate::format::format_expr(self.target)
    }

    /// The part of the place its first `taken` steps reach: for
    /// `bag.items[3]`, `bag` then `bag.items`. Formatted only when something
    /// went wrong, so a place costs nothing to describe when it works.
    fn text_through(&self, taken: usize) -> String {
        let mut expr = self.target;
        for _ in taken..self.steps.len() {
            expr = match expr {
                Expr::Field { base, .. } | Expr::Index { base, .. } => base,
                other => other,
            };
        }
        crate::format::format_expr(expr)
    }
}
