//! Rewrites a project into the shapes the native backends know, before it is
//! lowered.
//!
//! - A tuple, and a generic struct filled in with types, become a plain struct
//!   each with a name of its own: `(i64, bool)` is `Tuple2_i64_bool` and
//!   `Pair[i64, f32]` is `Pair_i64_f32`.
//! - `for x in xs:` over a slice, an array, or a list becomes a counted loop
//!   that reads `xs[i]`.
//! - What is lent only to be read, `order: &Order`, is passed as a copy, which
//!   a native struct is anyway. What is lent to be changed, `order: &mut
//!   Order`, is a slice of that one value, `order[0]` inside the function.
//!
//! It runs after functions are specialised, so every type is known. What it
//! cannot rewrite it leaves as it is, and the backend contract then says why
//! the function is not built.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{
    struct_of, Expr, FunctionDecl, Item, Lent, MatchArm, Param, Pattern, Stmt, StructDecl, Type,
    TUPLE,
};
use crate::project::Project;

/// Everything done to a project before it is lowered to native code.
pub(crate) fn prepare(project: &mut Project) -> Result<(), String> {
    settle(project);
    crate::monomorphize::monomorphize_project(project)?;
    crate::consts::inline_project(project);
    lower_shapes(project);
    crate::closure_lower::lower_non_capturing_closures(project);
    Ok(())
}

/// Make literals what their places say, and names in inner blocks their own.
fn settle(project: &mut Project) {
    let program = crate::application::combined_program(project);
    for module in &mut project.modules {
        for item in &mut module.program.items {
            if let Item::Function(function) = item {
                crate::settle::function_for_backend(&program, function);
            }
        }
    }
}

#[derive(Default)]
struct Shapes {
    structs: BTreeMap<String, StructDecl>,
    /// Each variant's payload, by `Enum::Variant`.
    variants: BTreeMap<String, Option<Type>>,
    functions: Functions,
    /// The structs made here, and the name of each by the type it is for.
    made: Vec<StructDecl>,
    made_names: BTreeMap<String, String>,
    names: BTreeSet<String>,
    /// The parameters of the function at hand that it was lent to change.
    lent: BTreeSet<String>,
    loops: usize,
}

/// The built-in that lends one place to be changed; no program can write it.
const LEND: &str = "$lend";

/// The place an argument lends, for the generators.
pub(crate) fn lent_place(expr: &Expr) -> Option<&Expr> {
    match expr {
        Expr::Call { name, args, .. } if name == LEND => args.first(),
        _ => None,
    }
}

type Locals = BTreeMap<String, Type>;
type Functions = BTreeMap<String, (Vec<Param>, Type)>;

fn lower_shapes(project: &mut Project) {
    let mut shapes = Shapes::default();
    for module in &project.modules {
        for item in &module.program.items {
            match item {
                Item::Struct(decl) => {
                    shapes.names.insert(decl.name.clone());
                    shapes.structs.insert(decl.name.clone(), decl.clone());
                }
                Item::Enum(decl) => {
                    shapes.names.insert(decl.name.clone());
                    for variant in &decl.variants {
                        let path = format!("{}::{}", decl.name, variant.name);
                        shapes.variants.insert(path, variant.payload.clone());
                    }
                }
                Item::Function(function) => {
                    let header = (function.params.clone(), function.ret.clone());
                    shapes.functions.insert(function.name.clone(), header);
                }
                _ => {}
            }
        }
    }
    for module in &mut project.modules {
        for item in &mut module.program.items {
            match item {
                Item::Struct(decl) if decl.type_params.is_empty() => {
                    for field in &mut decl.fields {
                        field.ty = shapes.shape(&field.ty);
                    }
                }
                Item::Enum(decl) => {
                    for variant in &mut decl.variants {
                        variant.payload = variant.payload.as_ref().map(|ty| shapes.shape(ty));
                    }
                }
                Item::Function(function) if function.type_params.is_empty() => {
                    shapes.function(function);
                }
                _ => {}
            }
        }
    }
    // A generic struct has no layout of its own once each way it is filled in
    // has one. One that is still named keeps the function that names it from
    // being built.
    if let Some(module) = project.modules.first_mut() {
        let made = shapes.made.into_iter().map(Item::Struct);
        module.program.items.extend(made);
    }
}

fn is_concrete(ty: &Type) -> bool {
    match ty {
        Type::Unknown => false,
        Type::Primitive(name) | Type::Named(name) => !name.starts_with('$'),
        Type::Generic { args, .. } => args.iter().all(is_concrete),
        Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
            is_concrete(elem)
        }
        Type::Bool | Type::Void => true,
    }
}

/// A type an untyped literal takes when nothing says another.
fn settled(ty: Type) -> Type {
    match &ty {
        Type::Primitive(name) if name == "$int" => Type::Primitive("i64".to_string()),
        Type::Primitive(name) if name == "$float" => Type::Primitive("f64".to_string()),
        _ => ty,
    }
}

/// A type's part in the name of a struct made for it.
fn name_part(ty: &Type) -> String {
    let text = ty.to_agent();
    let mut name = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            name.push(ch);
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
    }
    name.trim_end_matches('_').to_string()
}

fn field_name(field: &str) -> String {
    format!("part{field}")
}

fn binding_name(binding: &str) -> String {
    match crate::ast::tuple_names(binding) {
        Some(names) => format!("parts_{}", names.join("_")),
        None => binding.to_string(),
    }
}

impl Shapes {
    fn struct_of(&self, ty: &Type) -> Option<StructDecl> {
        struct_of(ty, |name| self.structs.get(name)).map(|decl| decl.into_owned())
    }

    /// Whether this names a struct that is made here: a tuple, or a generic
    /// struct with its types.
    fn is_made(&self, ty: &Type) -> bool {
        let Type::Generic { name, .. } = ty else {
            return false;
        };
        name == TUPLE || self.structs.contains_key(name)
    }

    /// A type as native code has it.
    fn shape(&mut self, ty: &Type) -> Type {
        match ty {
            Type::Generic { name, args } if self.is_made(ty) && is_concrete(ty) => {
                let own = ty.to_agent();
                if let Some(made) = self.made_names.get(&own) {
                    return Type::Named(made.clone());
                }
                let Some(mut decl) = self.struct_of(ty) else {
                    return ty.clone();
                };
                let base = match name == TUPLE {
                    true => format!("Tuple{}", args.len()),
                    false => name.clone(),
                };
                let parts = args.iter().map(name_part).collect::<Vec<_>>();
                let plain = format!("{base}_{}", parts.join("_"));
                // Two types may read alike once spelled as a name, and the
                // program may have taken one; each type still has its own.
                let made = std::iter::once(plain.clone())
                    .chain((2..).map(|number| format!("{plain}_{number}")))
                    .find(|made| !self.names.contains(made))
                    .expect("the numbers do not end");
                self.names.insert(made.clone());
                self.made_names.insert(own, made.clone());
                if name == TUPLE {
                    for field in &mut decl.fields {
                        field.name = field_name(&field.name);
                    }
                }
                for field in &mut decl.fields {
                    field.ty = self.shape(&field.ty);
                }
                decl.id = format!("@struct.{made}");
                decl.name = made.clone();
                self.made.push(decl);
                Type::Named(made)
            }
            Type::Generic { name, args } => Type::Generic {
                name: name.clone(),
                args: args.iter().map(|arg| self.shape(arg)).collect(),
            },
            Type::Array { elem, len } => Type::Array {
                elem: Box::new(self.shape(elem)),
                len: *len,
            },
            Type::Slice { mutable, elem } => Type::Slice {
                mutable: *mutable,
                elem: Box::new(self.shape(elem)),
            },
            Type::Pointer { mutable, elem } => Type::Pointer {
                mutable: *mutable,
                elem: Box::new(self.shape(elem)),
            },
            _ => ty.clone(),
        }
    }

    fn function(&mut self, function: &mut FunctionDecl) {
        let mut locals = Locals::new();
        self.lent.clear();
        for param in &mut function.params {
            locals.insert(param.name.clone(), param.ty.clone());
            param.ty = self.shape(&param.ty);
            if param.lent == Lent::Change {
                self.lent.insert(param.name.clone());
                param.ty = Type::Slice {
                    mutable: true,
                    elem: Box::new(param.ty.clone()),
                };
            }
            param.lent = Lent::No;
        }
        let ret = function.ret.clone();
        self.body(&mut function.body, &ret, &mut locals);
        function.ret = self.shape(&function.ret);
    }

    fn body(&mut self, body: &mut Vec<Stmt>, ret: &Type, locals: &mut Locals) {
        for stmt in body {
            match stmt {
                Stmt::Let { name, ty, expr } => {
                    let found = self.expr(expr, locals, ty.as_ref());
                    let bound = ty.clone().unwrap_or_else(|| settled(found));
                    locals.insert(name.clone(), bound.clone());
                    if is_concrete(&bound) {
                        *ty = Some(self.shape(&bound));
                    }
                    *name = binding_name(name);
                }
                Stmt::Return(Some(expr)) => {
                    self.expr(expr, locals, Some(ret));
                }
                Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::Asm(_) => {}
                Stmt::Require(expr) => {
                    self.expr(expr, locals, Some(&Type::Bool));
                }
                Stmt::Expr(expr) => {
                    self.expr(expr, locals, None);
                }
                Stmt::Assign { target, expr, .. } => {
                    let held = self.expr(target, locals, None);
                    self.expr(expr, locals, Some(&held));
                }
                Stmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    self.expr(cond, locals, Some(&Type::Bool));
                    self.body(then_body, ret, &mut locals.clone());
                    self.body(else_body, ret, &mut locals.clone());
                }
                Stmt::While { cond, body } => {
                    self.expr(cond, locals, Some(&Type::Bool));
                    self.body(body, ret, &mut locals.clone());
                }
                Stmt::For {
                    var,
                    var_ty,
                    start,
                    end,
                    body,
                } => {
                    let counter = Type::loop_counter(var_ty.as_ref());
                    self.expr(start, locals, Some(&counter));
                    self.expr(end, locals, Some(&counter));
                    let mut inner = locals.clone();
                    inner.insert(var.clone(), counter);
                    self.body(body, ret, &mut inner);
                }
                Stmt::ForEach { .. } => {
                    if let Some(counted) = self.counted_loop(stmt, locals) {
                        *stmt = counted;
                        let Stmt::For { var, body, .. } = stmt else {
                            unreachable!("a counted loop is a `for`");
                        };
                        let mut inner = locals.clone();
                        inner.insert(var.clone(), Type::loop_counter(None));
                        self.body(body, ret, &mut inner);
                    }
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    let taken = self.expr(scrutinee, locals, None);
                    for MatchArm { pattern, body } in arms {
                        let mut inner = locals.clone();
                        if let Pattern::Variant {
                            path,
                            binding: Some(name),
                        } = pattern
                        {
                            let held = self.held_type(&taken, path).unwrap_or(Type::Unknown);
                            inner.insert(name.clone(), held);
                            *name = binding_name(name);
                        }
                        self.body(body, ret, &mut inner);
                    }
                }
            }
        }
    }

    /// What a variant holds in a value of type `ty`.
    fn held_type(&self, ty: &Type, variant: &str) -> Option<Type> {
        match (ty, variant) {
            (Type::Generic { name, args }, "Some" | "Ok")
                if name == "Option" || name == "Result" =>
            {
                args.first().cloned()
            }
            (Type::Generic { name, args }, "Err") if name == "Result" => args.get(1).cloned(),
            _ => self.variants.get(variant).cloned().flatten(),
        }
    }

    /// `for x in xs:` as a loop over the places in `xs`. A loop visits the
    /// elements as they were when it started, so one whose body changes `xs`,
    /// or might, is left alone.
    fn counted_loop(&mut self, stmt: &Stmt, locals: &Locals) -> Option<Stmt> {
        let Stmt::ForEach {
            key,
            var,
            iterable,
            body,
        } = stmt
        else {
            return None;
        };
        let root = place_root(iterable)?;
        let element = self
            .expr(&mut iterable.clone(), locals, None)
            .iterable_element_type()
            .filter(is_concrete)?;
        let mut held = std::iter::once(var).chain(key);
        if changes(body, root, &self.functions) || held.any(|name| assigns(body, name)) {
            return None;
        }
        let index = key.clone().unwrap_or_else(|| {
            self.loops += 1;
            format!("at_{}", self.loops)
        });
        let mut inner = vec![Stmt::Let {
            name: var.clone(),
            ty: Some(element),
            expr: Expr::Index {
                base: Box::new(iterable.clone()),
                index: Box::new(Expr::Var(index.clone())),
            },
        }];
        inner.extend(body.iter().cloned());
        Some(Stmt::For {
            var: index,
            var_ty: None,
            start: Expr::Int(0),
            end: Expr::Field {
                base: Box::new(iterable.clone()),
                field: "len".to_string(),
            },
            body: inner,
        })
    }

    /// Rewrite an expression, and give the type it had before.
    fn expr(&mut self, expr: &mut Expr, locals: &Locals, expected: Option<&Type>) -> Type {
        if let Expr::Var(name) = expr {
            if self.lent.contains(name.as_str()) {
                let found = locals.get(name.as_str()).cloned().unwrap_or(Type::Unknown);
                *expr = Expr::Index {
                    base: Box::new(expr.clone()),
                    index: Box::new(Expr::Int(0)),
                };
                return found;
            }
        }
        let number = |literal: &str, fits: fn(&Type) -> bool| {
            expected
                .filter(|ty| fits(ty))
                .cloned()
                .unwrap_or_else(|| Type::Primitive(literal.to_string()))
        };
        match expr {
            Expr::Int(_) => number("$int", |ty| ty.is_integer() || ty.is_float()),
            Expr::Float(_) => number("$float", Type::is_float),
            Expr::Bool(_) => Type::Bool,
            Expr::String(_) => Type::Primitive("str".to_string()),
            Expr::TraitConst { .. } => Type::Unknown,
            Expr::Var(name) => {
                let found = match (locals.get(name.as_str()), name.split_once("::")) {
                    (Some(ty), _) => ty.clone(),
                    (None, Some((owner, _))) => Type::Named(owner.to_string()),
                    (None, None) => Type::Unknown,
                };
                *name = binding_name(name);
                found
            }
            Expr::Unary { expr, .. } => self.expr(expr, locals, expected),
            Expr::Binary { op, left, right } => {
                let compares = compares(op);
                let wanted = expected.filter(|_| !compares);
                let mut found = self.expr(left, locals, wanted);
                let other = self.expr(right, locals, Some(&found).filter(|ty| is_concrete(ty)));
                if !is_concrete(&found) {
                    found = other;
                }
                if compares {
                    Type::Bool
                } else {
                    found
                }
            }
            Expr::Conditional {
                cond,
                then_value,
                else_value,
            } => {
                self.expr(cond, locals, Some(&Type::Bool));
                let found = self.expr(then_value, locals, expected);
                let other = self.expr(else_value, locals, expected);
                if is_concrete(&found) {
                    found
                } else {
                    other
                }
            }
            Expr::Cast { ty, expr } => {
                self.expr(expr, locals, None);
                ty.clone()
            }
            Expr::Field { base, field } => {
                let base = self.expr(base, locals, None);
                if field == "len" && !matches!(base, Type::Named(_)) && !self.is_made(&base) {
                    return Type::Primitive("usize".to_string());
                }
                let decl = self.struct_of(&base);
                let found = decl
                    .and_then(|decl| decl.fields.into_iter().find(|known| known.name == *field))
                    .map_or(Type::Unknown, |found| found.ty);
                if base.tuple_parts().is_some() {
                    *field = field_name(field);
                }
                found
            }
            Expr::Index { base, index } => {
                let found = self.expr(base, locals, None);
                self.expr(index, locals, Some(&Type::loop_counter(None)));
                found.element_type().unwrap_or(Type::Unknown)
            }
            Expr::SliceRange { base, start, end } => {
                let found = self.expr(base, locals, None);
                let position = Type::loop_counter(None);
                self.expr(start, locals, Some(&position));
                self.expr(end, locals, Some(&position));
                match found.element_type() {
                    Some(elem) => Type::Slice {
                        mutable: matches!(found, Type::Slice { mutable: true, .. }),
                        elem: Box::new(elem),
                    },
                    None => Type::Unknown,
                }
            }
            Expr::Array(items) => {
                let wanted = expected.and_then(Type::iterable_element_type);
                let mut element = wanted.clone().unwrap_or(Type::Unknown);
                for item in items.iter_mut() {
                    let found = self.expr(item, locals, wanted.as_ref());
                    if !is_concrete(&element) {
                        element = settled(found);
                    }
                }
                expected.cloned().unwrap_or(Type::Generic {
                    name: "Vec".to_string(),
                    args: vec![element],
                })
            }
            Expr::Lambda { params, body } => {
                let mut inner = locals.clone();
                for param in params.iter_mut() {
                    inner.insert(param.name.clone(), param.ty.clone());
                    param.ty = self.shape(&param.ty);
                }
                self.expr(body, &inner, None);
                expected.cloned().unwrap_or(Type::Unknown)
            }
            Expr::Try(inner) => self
                .expr(inner, locals, None)
                .try_payload_type()
                .unwrap_or(Type::Unknown),
            Expr::FormatString { values, .. } => {
                for value in values {
                    self.expr(value, locals, None);
                }
                Type::Primitive("str".to_string())
            }
            Expr::Call { name, args, .. } => self.call(name, args, locals, expected),
        }
    }

    fn call(
        &mut self,
        name: &mut String,
        args: &mut Vec<Expr>,
        locals: &Locals,
        expected: Option<&Type>,
    ) -> Type {
        if name == TUPLE {
            let wanted = expected
                .and_then(Type::tuple_parts)
                .filter(|parts| parts.len() == args.len())
                .map(<[Type]>::to_vec);
            let mut parts = Vec::with_capacity(args.len());
            for (index, arg) in args.iter_mut().enumerate() {
                let part = wanted.as_ref().map(|wanted| &wanted[index]);
                let found = self.expr(arg, locals, part);
                parts.push(part.cloned().unwrap_or_else(|| settled(found)));
            }
            return self.constructor(name, Type::tuple(parts));
        }
        if let Some(decl) = self.structs.get(name.as_str()).cloned() {
            let wanted = expected
                .filter(|ty| matches!(ty, Type::Generic { name: own, .. } if own == name))
                .cloned();
            let made = match (&wanted, decl.type_params.is_empty()) {
                (_, true) => Type::Named(name.clone()),
                (Some(ty), _) if is_concrete(ty) => ty.clone(),
                _ => {
                    // Nothing says which types it is filled in with but what it
                    // is given.
                    let found = args
                        .iter()
                        .map(|arg| settled(self.expr(&mut arg.clone(), locals, None)))
                        .collect::<Vec<_>>();
                    let types = decl.type_params.iter().map(|param| {
                        let fields = decl.fields.iter().zip(&found);
                        let mut given =
                            fields.filter_map(|(field, ty)| filled(&field.ty, ty, param));
                        given.next().unwrap_or(Type::Unknown)
                    });
                    Type::Generic {
                        name: name.clone(),
                        args: types.collect(),
                    }
                }
            };
            let fields = self
                .struct_of(&made)
                .map(|decl| decl.fields)
                .unwrap_or_default();
            for (index, arg) in args.iter_mut().enumerate() {
                self.expr(arg, locals, fields.get(index).map(|field| &field.ty));
            }
            return self.constructor(name, made);
        }
        if let Some(held) = self.variants.get(name.as_str()).cloned() {
            // `Shape::Rect(w, h)` holds the struct its values make.
            let several = held.as_ref().and_then(Type::tuple_parts).map(<[Type]>::len);
            if several.is_some_and(|parts| parts > 1 && parts == args.len()) {
                let values = std::mem::take(args);
                args.push(Expr::Call {
                    name: TUPLE.to_string(),
                    args: values,
                    method: false,
                    labels: Vec::new(),
                });
            }
            for arg in args.iter_mut() {
                self.expr(arg, locals, held.as_ref());
            }
            let owner = name
                .split_once("::")
                .map_or(name.as_str(), |(owner, _)| owner);
            return Type::Named(owner.to_string());
        }
        if let Some((params, ret)) = self.functions.get(name.as_str()).cloned() {
            for (index, arg) in args.iter_mut().enumerate() {
                let param = params.get(index);
                self.expr(arg, locals, param.map(|param| &param.ty));
                if param.is_some_and(|param| param.lent == Lent::Change) {
                    *arg = Expr::Call {
                        name: LEND.to_string(),
                        args: vec![arg.clone()],
                        method: false,
                        labels: Vec::new(),
                    };
                }
            }
            return ret;
        }
        let found = args
            .iter_mut()
            .map(|arg| self.expr(arg, locals, None))
            .collect::<Vec<_>>();
        if let Some((_, ret, _)) = locals.get(name.as_str()).and_then(Type::function_parts) {
            return ret.clone();
        }
        match (name.as_str(), found.first()) {
            ("Some", Some(ty)) => expected.cloned().unwrap_or(Type::Generic {
                name: "Option".to_string(),
                args: vec![settled(ty.clone())],
            }),
            ("min" | "max" | "abs" | "clamp" | "clone", Some(ty)) => ty.clone(),
            ("pop", Some(ty)) => Type::Generic {
                name: "Option".to_string(),
                args: vec![ty.element_type().unwrap_or(Type::Unknown)],
            },
            ("unwrap_or", Some(ty)) => ty.try_payload_type().unwrap_or(Type::Unknown),
            _ => crate::typecheck::builtin_return_shape(name)
                .or_else(|| {
                    let declared = &crate::builtins::lookup(name)?.decl;
                    declared
                        .type_params
                        .is_empty()
                        .then(|| declared.ret.clone())
                })
                .or_else(|| expected.cloned())
                .unwrap_or(Type::Unknown),
        }
    }

    /// Name a constructor's call after the struct its type is made as.
    fn constructor(&mut self, name: &mut String, made: Type) -> Type {
        if let (true, Type::Named(shape)) = (self.is_made(&made), self.shape(&made)) {
            *name = shape;
        }
        made
    }
}

/// Whether an operator gives a `bool` whatever it is given.
pub(crate) fn compares(op: &str) -> bool {
    matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||")
}

/// The type a struct's parameter is filled in with, from one field.
fn filled(field: &Type, found: &Type, param: &str) -> Option<Type> {
    match (field, found) {
        (Type::Named(name), _) if name == param => Some(found.clone()),
        (
            Type::Generic {
                name: a,
                args: left,
            },
            Type::Generic {
                name: b,
                args: right,
            },
        ) if a == b => {
            let mut pairs = left.iter().zip(right);
            pairs.find_map(|(left, right)| filled(left, right, param))
        }
        (
            Type::Array { elem: left, .. } | Type::Slice { elem: left, .. },
            Type::Array { elem: right, .. } | Type::Slice { elem: right, .. },
        ) => filled(left, right, param),
        _ => None,
    }
}

/// The variable a place is in, when reading it twice reads the same thing: a
/// variable or a field of one.
fn place_root(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Var(name) if !name.contains("::") => Some(name),
        Expr::Field { base, .. } => place_root(base),
        _ => None,
    }
}

/// The variable an assignment changes.
fn target_root(target: &Expr) -> Option<&str> {
    match target {
        Expr::Var(name) => Some(name),
        Expr::Field { base, .. } | Expr::Index { base, .. } => target_root(base),
        _ => None,
    }
}

fn assigns(body: &[Stmt], name: &str) -> bool {
    any_stmt(body, &mut |stmt| {
        matches!(stmt, Stmt::Assign { target, .. } if target_root(target) == Some(name))
            || matches!(stmt, Stmt::Let { name: bound, .. } if bound == name)
    })
}

/// Whether an expression gives `name`, or a slice of it, to something that may
/// change it: a function that takes it only to read does not.
fn gives(expr: &Expr, name: &str, functions: &Functions) -> bool {
    let whole = |expr: &Expr| match expr {
        Expr::SliceRange { base, .. } => place_root(base) == Some(name),
        _ => {
            place_root(expr) == Some(name)
                && !matches!(expr, Expr::Field { field, .. } if field == "len")
        }
    };
    match expr {
        Expr::Call {
            name: callee, args, ..
        } => args.iter().enumerate().any(|(index, arg)| {
            let params = functions.get(callee.as_str()).map(|(params, _)| params);
            let param = params.and_then(|params| params.get(index));
            let reads = param.is_some_and(|param| {
                matches!(param.ty, Type::Slice { mutable: false, .. }) || param.lent == Lent::Read
            });
            (whole(arg) && !reads) || gives(arg, name, functions)
        }),
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Try(expr) => {
            gives(expr, name, functions)
        }
        Expr::Binary { left, right, .. } => {
            gives(left, name, functions) || gives(right, name, functions)
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => [cond, then_value, else_value]
            .iter()
            .any(|part| gives(part, name, functions)),
        Expr::Field { base, .. } => gives(base, name, functions),
        Expr::Index { base, index } => {
            gives(base, name, functions) || gives(index, name, functions)
        }
        Expr::SliceRange { base, start, end } => [base, start, end]
            .iter()
            .any(|part| gives(part, name, functions)),
        Expr::Array(items) => items
            .iter()
            .any(|item| whole(item) || gives(item, name, functions)),
        Expr::FormatString { values, .. } => {
            values.iter().any(|value| gives(value, name, functions))
        }
        // A closure may be run later, by anyone.
        Expr::Lambda { .. } => true,
        _ => false,
    }
}

/// Whether a block changes what `name` holds, or gives it to something that
/// might: an assignment through it, its name bound again, a slice of it kept,
/// or the whole of it as an argument.
fn changes(body: &[Stmt], name: &str, functions: &Functions) -> bool {
    let gives = |expr: &Expr, name: &str| gives(expr, name, functions);
    assigns(body, name)
        || any_stmt(body, &mut |stmt| match stmt {
            Stmt::Let { expr, .. } => {
                let kept = match expr {
                    Expr::SliceRange { base, .. } => place_root(base) == Some(name),
                    _ => matches!(expr, Expr::Var(own) if own == name),
                };
                kept || gives(expr, name)
            }
            Stmt::Assign { target, expr, .. } => gives(target, name) || gives(expr, name),
            Stmt::Return(Some(expr)) | Stmt::Require(expr) | Stmt::Expr(expr) => gives(expr, name),
            Stmt::If { cond, .. } | Stmt::While { cond, .. } => gives(cond, name),
            Stmt::For { start, end, .. } => gives(start, name) || gives(end, name),
            Stmt::ForEach { iterable, .. } => gives(iterable, name),
            Stmt::Match { scrutinee, .. } => gives(scrutinee, name),
            Stmt::Asm(_) => true,
            Stmt::Return(None) | Stmt::Break | Stmt::Continue => false,
        })
}

fn any_stmt(body: &[Stmt], test: &mut dyn FnMut(&Stmt) -> bool) -> bool {
    body.iter().any(|stmt| {
        test(stmt)
            || match stmt {
                Stmt::If {
                    then_body,
                    else_body,
                    ..
                } => any_stmt(then_body, test) || any_stmt(else_body, test),
                Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                    any_stmt(body, test)
                }
                Stmt::Match { arms, .. } => arms.iter().any(|arm| any_stmt(&arm.body, test)),
                _ => false,
            }
    })
}
