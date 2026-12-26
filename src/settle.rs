//! What the types of a checked body decide about how it runs.
//!
//! Three things in a source file depend on more than where they are written:
//!
//! - **A whole number where a float goes.** `let half: f64 = 1` holds `1.0`,
//!   and `area(3)` gives a float parameter `3.0`: an untyped literal has the
//!   type of its place, and so has arithmetic on nothing but literals.
//! - **A name used again in an inner block.** `let x` in the body of an `if`
//!   is another variable than the `x` around it, which has its value again
//!   when the block ends.
//! - **The width of integer arithmetic.** `point.x + 1` overflows as the type
//!   of `x` does.
//!
//! The interpreter's variables are one map of names to values, and its values
//! know neither their width nor whether a `1` was meant as a float. So a body
//! is settled once before it first runs: such literals become floats, such
//! names get names of their own, `x′`, and the widths are written down by node.
//! The nodes stay where they are, so what the checker found out about them
//! still holds after.

use std::collections::HashMap;

use crate::ast::{Expr, FunctionDecl, Pattern, Program, Stmt, Type};
use crate::typecheck::{address, builtin_method_name, unify_type_params, ExprTypes};

/// The width of every integer operation of a body, by its node's address.
pub(crate) type Widths = crate::interp::QuickMap<usize, &'static str>;

/// Settle one function's body for the interpreter, and give the widths of its
/// arithmetic.
pub(crate) fn function(program: &Program, function: &mut FunctionDecl) -> Widths {
    let types = crate::typecheck::expression_types(program, [&*function]);
    settle(program, &types, function, OWN, true)
}

/// Settle one function's body for a backend, which knows its types: names are
/// told apart in letters every language takes.
pub(crate) fn function_for_backend(program: &Program, function: &mut FunctionDecl) {
    let types = crate::typecheck::expression_types(program, [&*function]);
    settle(program, &types, function, "_own", false);
}

/// Settle every function of a program, and give what is known of the types in
/// it.
pub(crate) fn program(program: &mut Program) -> ExprTypes {
    let types = crate::typecheck::expression_types(program, program.functions());
    for index in 0..program.items.len() {
        let crate::ast::Item::Function(function) = &mut program.items[index] else {
            continue;
        };
        // Its body is moved, not copied, so that its nodes stay where they are.
        let body = std::mem::take(&mut function.body);
        let mut own = function.clone();
        own.body = body;
        settle(program, &types, &mut own, "_own", false);
        program.items[index] = crate::ast::Item::Function(own);
    }
    types
}

/// The mark a name gets when an inner block uses it for a variable of its own.
const OWN: &str = "′";

/// A function with every variable under a name of its own, for a pass that
/// knows variables by name alone; `None` if they have that already.
pub(crate) fn with_own_names(program: &Program, function: &FunctionDecl) -> Option<FunctionDecl> {
    let mut names = function
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect();
    if !reuses(&function.body, &mut names) {
        return None;
    }
    let mut own = function.clone();
    self::function(program, &mut own);
    Some(own)
}

/// Text about such a function, with its names as they were written.
pub(crate) fn as_written(text: &str) -> String {
    text.replace(OWN, "")
}

/// Whether a block binds a name that is bound around it.
fn reuses<'a>(body: &'a [Stmt], names: &mut Vec<&'a str>) -> bool {
    let start = names.len();
    let mut found = false;
    for stmt in body {
        let mut inside = |body: &'a [Stmt], bound: &[&'a str]| {
            let outer = names.len();
            // What a block binds itself, a second time too, is its own.
            let clash = |name: &&str| names.contains(name);
            found |= bound.iter().any(clash) || body.iter().filter_map(bound_by).any(|n| clash(&n));
            names.extend(bound);
            found |= reuses(body, names);
            names.truncate(outer);
        };
        match stmt {
            Stmt::Let { name, .. } => names.push(name),
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                inside(then_body, &[]);
                inside(else_body, &[]);
            }
            Stmt::While { body, .. } => inside(body, &[]),
            Stmt::For { var, body, .. } => inside(body, &[var]),
            Stmt::ForEach { key, var, body, .. } => match key {
                Some(key) => inside(body, &[key, var]),
                None => inside(body, &[var]),
            },
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    match &arm.pattern {
                        Pattern::Variant {
                            binding: Some(name),
                            ..
                        } => inside(&arm.body, &[name]),
                        _ => inside(&arm.body, &[]),
                    }
                }
            }
            _ => {}
        }
    }
    names.truncate(start);
    found
}

fn bound_by(stmt: &Stmt) -> Option<&str> {
    match stmt {
        Stmt::Let { name, .. } => Some(name),
        _ => None,
    }
}

fn settle(
    program: &Program,
    types: &ExprTypes,
    function: &mut FunctionDecl,
    mark: &'static str,
    widen: bool,
) -> Widths {
    let mut pass = Settle {
        program,
        types,
        ret: function.ret.clone(),
        scopes: vec![HashMap::new()],
        widths: Widths::default(),
        mark,
        widen,
    };
    for param in &function.params {
        pass.declare(&param.name, param.ty.function_parts().is_some());
    }
    pass.body(&mut function.body);
    pass.widths
}

/// A variable a body can see: what it is called once settled, and whether it
/// holds a function, which a method call may reach.
struct Local {
    name: String,
    callable: bool,
}

struct Settle<'p> {
    program: &'p Program,
    types: &'p ExprTypes,
    ret: Type,
    scopes: Vec<HashMap<String, Local>>,
    widths: Widths,
    /// What a name gets when an inner block uses it for its own.
    mark: &'static str,
    /// Whether a sum and the like, which the interpreter computes at 64 bits,
    /// is made the type it has.
    widen: bool,
}

impl Settle<'_> {
    /// Bind a name in the innermost scope, and give what it is called there.
    fn declare(&mut self, name: &str, callable: bool) -> String {
        let mark = self.mark;
        let (inner, outer) = self.scopes.split_last_mut().expect("a scope is open");
        let settled = match inner.get(name) {
            // The same block binds it again: the same variable.
            Some(local) => local.name.clone(),
            None => {
                let taken = |settled: &str| {
                    outer
                        .iter()
                        .flat_map(HashMap::values)
                        .any(|local| local.name == settled)
                };
                let mut settled = name.to_string();
                while taken(&settled) {
                    settled.push_str(mark);
                }
                settled
            }
        };
        let local = Local {
            name: settled.clone(),
            callable,
        };
        inner.insert(name.to_string(), local);
        settled
    }

    /// Bind a closure's parameter, exactly as it is written: a closure has
    /// variables of its own.
    fn declare_as_written(&mut self, name: &str, callable: bool) {
        let local = Local {
            name: name.to_string(),
            callable,
        };
        let inner = self.scopes.last_mut().expect("a scope is open");
        inner.insert(name.to_string(), local);
    }

    fn local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn rename(&self, name: &mut String) {
        if let Some(local) = self.local(name) {
            if local.name != *name {
                *name = local.name.clone();
            }
        }
    }

    fn block(&mut self, body: &mut [Stmt]) {
        self.scopes.push(HashMap::new());
        self.body(body);
        self.scopes.pop();
    }

    fn body(&mut self, body: &mut [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                self.expr(expr, ty.as_ref());
                let callable = match ty.as_ref().or_else(|| self.found(expr)) {
                    Some(ty) => ty.function_parts().is_some(),
                    None => false,
                };
                let settled = self.declare(name, callable);
                *name = settled;
            }
            Stmt::Return(Some(expr)) => {
                let ret = self.ret.clone();
                self.expr(expr, Some(&ret));
            }
            Stmt::Require(expr) | Stmt::Expr(expr) => self.expr(expr, None),
            Stmt::Assign { target, expr, .. } => {
                let ty = self.found(target).cloned();
                self.expr(target, None);
                self.expr(expr, ty.as_ref());
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.expr(cond, None);
                self.block(then_body);
                self.block(else_body);
            }
            Stmt::While { cond, body } => {
                self.expr(cond, None);
                self.block(body);
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let counter = Type::loop_counter(var_ty.as_ref());
                self.expr(start, Some(&counter));
                self.expr(end, Some(&counter));
                self.scopes.push(HashMap::new());
                let settled = self.declare(var, false);
                *var = settled;
                self.body(body);
                self.scopes.pop();
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                self.expr(iterable, None);
                let item = self.found(iterable).and_then(Type::iterable_element_type);
                let callable = item.is_some_and(|ty| ty.function_parts().is_some());
                self.scopes.push(HashMap::new());
                if let Some(key) = key {
                    let settled = self.declare(key, false);
                    *key = settled;
                }
                let settled = self.declare(var, callable);
                *var = settled;
                self.body(body);
                self.scopes.pop();
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee, None);
                for arm in arms {
                    self.scopes.push(HashMap::new());
                    if let Pattern::Variant {
                        binding: Some(binding),
                        ..
                    } = &mut arm.pattern
                    {
                        let settled = self.declare(binding, true);
                        *binding = settled;
                    }
                    self.body(&mut arm.body);
                    self.scopes.pop();
                }
            }
            Stmt::Return(None) | Stmt::Asm(_) | Stmt::Break | Stmt::Continue => {}
        }
    }

    fn found(&self, expr: &Expr) -> Option<&Type> {
        self.types.found.get(&address(expr))
    }

    /// The type an expression's value has where it stands: the one its place
    /// gives it, or its own if that is settled.
    fn place_type(&self, expr: &Expr, given: Option<&Type>) -> Option<Type> {
        let settled = |ty: Option<&Type>| ty.map(with_floats).filter(|ty| !has_literal(ty));
        settled(given)
            .or_else(|| settled(self.types.wanted.get(&address(expr))))
            .or_else(|| self.found(expr).map(with_floats))
    }

    fn expr(&mut self, expr: &mut Expr, given: Option<&Type>) {
        let place = self.place_type(expr, given);
        let node = address(expr);
        match expr {
            Expr::Int(value) => {
                if place.as_ref().is_some_and(is_float) {
                    *expr = Expr::Float(*value as f64);
                }
            }
            Expr::Float(_) | Expr::Bool(_) | Expr::String(_) | Expr::TraitConst { .. } => {}
            Expr::Var(name) => self.rename(name),
            Expr::Unary { op, expr } => {
                let own = self.found(expr).filter(|ty| !has_literal(ty)).cloned();
                let operand = own.or(place);
                if op == "-" {
                    if let Some(width) = operand.as_ref().and_then(integer_name) {
                        self.widths.insert(node, width);
                    }
                }
                self.expr(expr, operand.as_ref());
            }
            Expr::Binary { op, left, right } => {
                let operands = self.operand_type(op, left, right, place.as_ref());
                if matches!(op.as_str(), "+" | "-" | "*" | "/" | "%" | "<<" | ">>") {
                    if let Some(width) = operands.as_ref().and_then(integer_name) {
                        self.widths.insert(node, width);
                    }
                }
                self.expr(left, operands.as_ref());
                // The amount of a shift is a number of its own.
                let shift = matches!(op.as_str(), "<<" | ">>");
                self.expr(right, operands.as_ref().filter(|_| !shift));
            }
            Expr::Conditional {
                cond,
                then_value,
                else_value,
            } => {
                self.expr(cond, None);
                self.expr(then_value, place.as_ref());
                self.expr(else_value, place.as_ref());
            }
            Expr::Array(items) => {
                let item = place.as_ref().and_then(element);
                for value in items {
                    self.expr(value, item.as_ref());
                }
            }
            Expr::Call {
                name, args, method, ..
            } => {
                let takes = self.argument_types(name, args, *method, place.as_ref());
                let result = match self.reaches(name, args, *method).as_str() {
                    "abs" | "vec_sum" if self.widen => place.clone(),
                    _ => None,
                };
                if self
                    .local(name)
                    .is_some_and(|local| local.callable || !*method)
                {
                    self.rename(name);
                }
                for (index, arg) in args.iter_mut().enumerate() {
                    let ty = takes.get(index).and_then(Option::as_ref);
                    self.expr(arg, ty);
                }
                // These compute at 64 bits, and know no more of their type than
                // the values say: the sum of no floats would be a whole `0`.
                let own = result.filter(|ty| ty.is_numeric() && !has_literal(ty));
                if let Some(ty) = own.filter(|ty| *ty != Type::Primitive("i64".to_string())) {
                    let call = std::mem::replace(expr, Expr::Bool(false));
                    *expr = Expr::Cast {
                        ty,
                        expr: Box::new(call),
                    };
                }
            }
            Expr::Lambda { params, body } => {
                self.scopes.push(HashMap::new());
                for param in params.iter() {
                    self.declare_as_written(&param.name, param.ty.function_parts().is_some());
                }
                let ret = place.as_ref().and_then(Type::function_parts);
                let ret = ret.map(|(_, ret, _)| ret.clone());
                self.expr(body, ret.as_ref());
                self.scopes.pop();
            }
            Expr::FormatString { values, .. } => {
                for value in values {
                    self.expr(value, None);
                }
            }
            Expr::Cast { expr, .. } | Expr::Try(expr) | Expr::Field { base: expr, .. } => {
                self.expr(expr, None)
            }
            Expr::Index { base, index } => {
                self.expr(base, None);
                self.expr(index, None);
            }
            Expr::SliceRange { base, start, end } => {
                self.expr(base, None);
                self.expr(start, None);
                self.expr(end, None);
            }
        }
    }

    /// The type two operands have: the one either of them has by itself, or
    /// for two literals the one their place gives the result.
    fn operand_type(
        &self,
        op: &str,
        left: &Expr,
        right: &Expr,
        place: Option<&Type>,
    ) -> Option<Type> {
        let (left, right) = (self.found(left)?, self.found(right)?);
        if matches!(op, "<<" | ">>") {
            let own = Some(left).filter(|ty| !has_literal(ty));
            return own.or(place).cloned();
        }
        if !has_literal(left) || !has_literal(right) {
            return Some(if has_literal(left) { right } else { left }.clone());
        }
        let result = matches!(op, "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^");
        let place = place.filter(|ty| result && !has_literal(ty));
        let float = [left, right].into_iter().find(|ty| is_float(ty));
        place.or(float).map(with_floats)
    }

    /// The built-in a call reaches, or the name it has.
    fn reaches(&self, name: &str, args: &[Expr], method: bool) -> String {
        if self.program.find_function(name).is_some() {
            return format!("own {name}");
        }
        args.first()
            .filter(|_| method)
            .and_then(|receiver| builtin_method_name(self.found(receiver)?, name))
            .unwrap_or_else(|| name.to_string())
    }

    /// The types a call's arguments take from where its result goes, for a
    /// call that leaves them open: `Pair(1, 2)` where a `Pair[f64, f64]` goes,
    /// `vec_of(0, 9)` where a `Vec[f64]` does.
    fn argument_types(
        &self,
        name: &str,
        args: &[Expr],
        method: bool,
        place: Option<&Type>,
    ) -> Vec<Option<Type>> {
        let place = place.filter(|ty| !has_literal(ty));
        let part = |index: usize| match place {
            Some(Type::Generic { args, .. }) => args.get(index).cloned(),
            _ => None,
        };
        let builtin = args
            .first()
            .filter(|_| method && self.program.find_function(name).is_none())
            .and_then(|receiver| builtin_method_name(self.found(receiver)?, name));
        let name = builtin.as_deref().unwrap_or(name);
        match name {
            "Some" | "Ok" => return vec![part(0)],
            "Err" => return vec![part(1)],
            "ok_or" => {
                let option = part(0).map(|item| generic("Option", vec![item]));
                return vec![option, part(1)];
            }
            "unwrap_or" => return vec![None, place.cloned()],
            "clone" => return vec![place.cloned()],
            "vec_map" => {
                let item = args.first().and_then(|list| element(self.found(list)?));
                let ret = place.and_then(element);
                let function = item
                    .zip(ret)
                    .map(|(item, ret)| Type::function_type(vec![item], ret, &[]));
                return vec![None, function];
            }
            "vec_fold" => {
                let given = args.get(2).and_then(|function| self.found(function));
                let ret = given.and_then(|ty| Some(ty.function_parts()?.1.clone()));
                return vec![None, ret.or_else(|| place.cloned())];
            }
            "map_of" => {
                let list = |index| part(index).map(|item| generic("Vec", vec![item]));
                return vec![list(0), list(1)];
            }
            _ => {}
        }
        // A struct filled in with types, and a tuple.
        if let Some(Type::Generic { name: own, .. }) = place.filter(|_| !method) {
            if own == name {
                let decl = place.and_then(|ty| self.program.struct_of(ty));
                return decl.map_or_else(Vec::new, |decl| {
                    decl.fields
                        .iter()
                        .map(|field| Some(field.ty.clone()))
                        .collect()
                });
            }
        }
        let table = || crate::builtins::lookup(name).map(|builtin| &builtin.decl);
        let Some(callee) = self.program.find_function(name).or_else(table) else {
            return Vec::new();
        };
        let Some(place) = place.filter(|_| !callee.type_params.is_empty()) else {
            return Vec::new();
        };
        let mut bound = HashMap::new();
        for (param, arg) in callee.params.iter().zip(args) {
            if let Some(found) = self.found(arg).filter(|ty| !has_literal(ty)) {
                unify_type_params(&param.ty, found, &callee.type_params, &mut bound);
            }
        }
        unify_type_params(&callee.ret, place, &callee.type_params, &mut bound);
        let known = (callee.type_params.iter())
            .map(|name| bound.get(name).cloned().unwrap_or(Type::Unknown))
            .collect::<Vec<_>>();
        (callee.params.iter())
            .map(|param| Some(param.ty.with_params(&callee.type_params, &known)))
            .collect()
    }
}

fn generic(name: &str, args: Vec<Type>) -> Type {
    Type::Generic {
        name: name.to_string(),
        args,
    }
}

/// What a list of this type holds.
fn element(ty: &Type) -> Option<Type> {
    match ty {
        Type::Generic { name, args } if name == "Vec" => args.first().cloned(),
        Type::Array { elem, .. } | Type::Slice { elem, .. } => Some((**elem).clone()),
        _ => None,
    }
}

/// A type with the untyped fractions in it as the `f64` they are: beside one,
/// a whole number is a fraction too.
fn with_floats(ty: &Type) -> Type {
    match ty {
        Type::Primitive(name) if name == "$float" => Type::Primitive("f64".to_string()),
        Type::Generic { name, args } => generic(name, args.iter().map(with_floats).collect()),
        _ => ty.clone(),
    }
}

fn is_float(ty: &Type) -> bool {
    matches!(ty, Type::Primitive(name) if matches!(name.as_str(), "f32" | "f64" | "$float"))
}

/// Whether a type is still open: an untyped literal's, or one that has such a
/// type or an unknown one in it.
fn has_literal(ty: &Type) -> bool {
    match ty {
        Type::Primitive(name) => name.starts_with('$'),
        Type::Generic { args, .. } => args.iter().any(has_literal),
        Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
            has_literal(elem)
        }
        Type::Unknown => true,
        Type::Bool | Type::Named(_) | Type::Void => false,
    }
}

/// An integer type's name, without a copy of it per node.
fn integer_name(ty: &Type) -> Option<&'static str> {
    const NAMES: [&str; 10] = [
        "i64", "i32", "i16", "i8", "isize", "u64", "u32", "u16", "u8", "usize",
    ];
    let Type::Primitive(name) = ty else {
        return None;
    };
    NAMES.into_iter().find(|known| known == name)
}
