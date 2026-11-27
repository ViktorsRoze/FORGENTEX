//! Consts in native code: each read of a const becomes its value.
//!
//! The checker types a const by name and the interpreter evaluates it where
//! it is read, so neither needs this. Native code is lowered from text one
//! function at a time, where a const's name would be an undeclared identifier,
//! so before lowering every read is replaced by the const's value at its
//! declared width, `i64(10)`, with consts inside it replaced too. No local or
//! parameter takes a const's name (`const_shadowed`), so every `Var` with one
//! is the const.

use crate::ast::{Expr, Item, Program, Stmt};
use crate::project::Project;

/// Replace every const read in every module's functions with its value.
pub(crate) fn inline_project(project: &mut Project) {
    for module in &mut project.modules {
        inline_program(&mut module.program);
    }
}

/// Replace every const read in a program's functions with its value.
pub(crate) fn inline_program(program: &mut Program) {
    if program.consts().next().is_none() {
        return;
    }
    let values = program
        .consts()
        .map(|decl| (decl.name.clone(), value_of(program, &decl.name)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for item in &mut program.items {
        if let Item::Function(function) = item {
            for stmt in &mut function.body {
                inline_stmt(stmt, &values);
            }
        }
    }
}

/// A const's value with the consts it reads replaced, at its declared width
/// for a number. The checker refuses a cycle, so this ends.
fn value_of(program: &Program, name: &str) -> Expr {
    let decl = program.find_const(name).expect("a declared const");
    let mut expr = decl.expr.clone();
    replace(&mut expr, &|read: &str| {
        program.find_const(read).map(|_| value_of(program, read))
    });
    if decl.ty.is_integer() || decl.ty.is_float() {
        Expr::Cast {
            ty: decl.ty.clone(),
            expr: Box::new(expr),
        }
    } else {
        expr
    }
}

fn inline_stmt(stmt: &mut Stmt, values: &std::collections::BTreeMap<String, Expr>) {
    let lookup = |name: &str| values.get(name).cloned();
    match stmt {
        Stmt::Let { expr, .. } | Stmt::Require(expr) | Stmt::Expr(expr) => replace(expr, &lookup),
        Stmt::Return(expr) => {
            if let Some(expr) = expr {
                replace(expr, &lookup);
            }
        }
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            replace(cond, &lookup);
            for stmt in then_body.iter_mut().chain(else_body.iter_mut()) {
                inline_stmt(stmt, values);
            }
        }
        Stmt::For {
            start, end, body, ..
        } => {
            replace(start, &lookup);
            replace(end, &lookup);
            for stmt in body {
                inline_stmt(stmt, values);
            }
        }
        Stmt::ForEach { iterable, body, .. } => {
            replace(iterable, &lookup);
            for stmt in body {
                inline_stmt(stmt, values);
            }
        }
        Stmt::While { cond, body } => {
            replace(cond, &lookup);
            for stmt in body {
                inline_stmt(stmt, values);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            replace(scrutinee, &lookup);
            for arm in arms {
                for stmt in &mut arm.body {
                    inline_stmt(stmt, values);
                }
            }
        }
        Stmt::Assign { target, expr, .. } => {
            replace(target, &lookup);
            replace(expr, &lookup);
        }
        Stmt::Break | Stmt::Continue | Stmt::Asm(_) => {}
    }
}

/// Replace each `Var` that `value` answers for, everywhere in `expr`.
fn replace(expr: &mut Expr, value: &dyn Fn(&str) -> Option<Expr>) {
    match expr {
        Expr::Var(name) => {
            if let Some(replacement) = value(name) {
                *expr = replacement;
            }
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::TraitConst { .. } => {}
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Try(expr) => {
            replace(expr, value)
        }
        Expr::Field { base, .. } => replace(base, value),
        Expr::Binary { left, right, .. } => {
            replace(left, value);
            replace(right, value);
        }
        Expr::Index { base, index } => {
            replace(base, value);
            replace(index, value);
        }
        Expr::SliceRange { base, start, end } => {
            replace(base, value);
            replace(start, value);
            replace(end, value);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            replace(cond, value);
            replace(then_value, value);
            replace(else_value, value);
        }
        Expr::Call { args, .. } => {
            for arg in args {
                replace(arg, value);
            }
        }
        Expr::Array(items) | Expr::FormatString { values: items, .. } => {
            for item in items {
                replace(item, value);
            }
        }
        Expr::Lambda { body, .. } => replace(body, value),
    }
}
