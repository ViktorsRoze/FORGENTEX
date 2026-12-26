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
    pub(super) fn place<'e>(&self, target: &'e Expr, env: &mut Env) -> Result<Place<'e>, String> {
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
    pub(super) fn settle_place(&self, target: &Expr, env: &mut Env) -> Result<Expr, String> {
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
        env: &mut Env,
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

/// Whether an expression names a place in a variable of `env`.
fn is_place(expr: &Expr, env: &Env) -> bool {
    match expr {
        Expr::Var(name) => env.contains_key(name),
        Expr::Field { base, .. } | Expr::Index { base, .. } => is_place(base, env),
        _ => false,
    }
}

impl Interpreter<'_> {
    /// Read from the value at a place without taking the value out, so
    /// `points[i].x` copies one number and not the list. `None` when the
    /// expression is not a place; nothing has been evaluated then.
    ///
    /// Indices are evaluated first, left to right. Reading a variable does
    /// nothing else, so that is the order they are written in.
    pub(super) fn read_place<T>(
        &self,
        expr: &Expr,
        env: &mut Env,
        read: impl FnOnce(&Value) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        if !is_place(expr, env) {
            return None;
        }
        let mut indices = Vec::new();
        if let Err(error) = self.place_indices(expr, env, &mut indices) {
            return Some(Err(error));
        }
        Some(value_at(expr, env, &mut indices.iter()).and_then(read))
    }

    fn place_indices(
        &self,
        expr: &Expr,
        env: &mut Env,
        indices: &mut Vec<usize>,
    ) -> Result<(), String> {
        match expr {
            Expr::Field { base, .. } => self.place_indices(base, env, indices),
            Expr::Index { base, index } => {
                self.place_indices(base, env, indices)?;
                indices.push(checked_index(self.eval_expr(index, env)?.as_i64()?)?);
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// The value at a place whose indices are `indices`, outermost variable first.
fn value_at<'v>(
    expr: &Expr,
    env: &'v Env,
    indices: &mut std::slice::Iter<'_, usize>,
) -> Result<&'v Value, String> {
    match expr {
        Expr::Var(name) => env
            .get(name)
            .ok_or_else(|| trap("unknown_symbol", format!("unknown symbol '{name}'"))),
        Expr::Field { base, field } => match value_at(base, env, indices)? {
            Value::Struct(_, fields) => fields
                .get(field)
                .ok_or_else(|| trap("unknown_field", format!("unknown struct field '{field}'"))),
            _ => Err(trap(
                "unknown_field",
                format!("value has no field '{field}'"),
            )),
        },
        Expr::Index { base, .. } => {
            let value = value_at(base, env, indices)?;
            let index = *indices.next().expect("one was evaluated for each");
            element_at(value, index)
        }
        _ => Err(trap("internal", "not a place")),
    }
}

/// An element of a list.
pub(super) fn element_at(value: &Value, index: usize) -> Result<&Value, String> {
    let Value::Array(values) = value else {
        return Err(trap("type_error", "indexed expression is not an array"));
    };
    values.get(index).ok_or_else(|| {
        trap(
            "index_out_of_bounds",
            format!("index {index} out of bounds for length {}", values.len()),
        )
    })
}

/// A field of a value, or the length of a list, a string, or a map.
pub(super) fn field_of(value: &Value, field: &str) -> Result<Value, String> {
    match value {
        Value::Array(values) if field == "len" => Ok(Value::Int(values.len() as i64)),
        Value::String(text) if field == "len" => Ok(Value::Int(text.len() as i64)),
        Value::Map(entries) if field == "len" => Ok(Value::Int(entries.len() as i64)),
        Value::Struct(_, fields) => fields
            .get(field)
            .cloned()
            .ok_or_else(|| trap("unknown_field", format!("unknown struct field '{field}'"))),
        _ => Err(trap(
            "unknown_field",
            format!("value has no field '{field}'"),
        )),
    }
}

impl Place<'_> {
    /// The value at this place, to read or to change where it is.
    pub(super) fn get_mut<'v>(&self, env: &'v mut Env) -> Result<&'v mut Value, String> {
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
    pub(super) fn set(&self, env: &mut Env, value: Value) -> Result<(), String> {
        if self.steps.is_empty() {
            env.insert(self.root, value);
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
