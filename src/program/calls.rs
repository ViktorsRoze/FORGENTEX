//! Calls: which function a call reaches, for which types, and what is passed.

use super::*;
use crate::ast::{Param, TraitImplDecl};

/// What a call reaches, found as the interpreter finds it.
enum Callee<'p> {
    Builtin(String),
    Local,
    Function(&'p FunctionDecl),
    Trait(String, String),
    Variant,
    Tuple,
    Struct,
}

/// A value passed, or a place lent to be changed.
enum Operand {
    Val(Val),
    Place(Place),
}

impl<'p> Builder<'p> {
    pub(super) fn call(
        &mut self,
        call: &'p Expr,
        name: &'p str,
        args: &'p [Expr],
        method: bool,
        want: Option<&Type>,
    ) -> Made<Val> {
        match self.callee(name, args, method)? {
            Callee::Builtin(name) => self.builtin(&name, call, args, want),
            Callee::Function(function) => self.call_function(function, args, want),
            Callee::Trait(trait_name, method) => {
                let function = self.trait_method(&trait_name, &method, args)?;
                self.call_function(function, args, want)
            }
            Callee::Local => {
                let function = self.variable(name, None)?;
                let (params, _) = signature_of(&function.ty)?;
                let function = self.hold(function)?;
                let ty = self.local(name).expect("found by callee").ty.clone();
                let wanted = args.iter().zip(params.into_iter().map(Some));
                let vals = self.values(&wanted.collect::<Vec<_>>())?;
                self.apply(&function, &ty, vals)
            }
            Callee::Variant => {
                let (owner, _) = name.split_once("::").expect("a variant's path");
                let ty = plain(&Type::Named(owner.to_string()));
                let (_, variant) = self.variant(&ty, name)?;
                let held = match (variant.held, args) {
                    (None, _) => None,
                    (Some(held), [arg]) => Some(self.expr(arg, Some(&held))?),
                    (Some(held), args) => Some(self.record(&held, args)?),
                };
                self.make_variant(&ty, name, held)
            }
            Callee::Tuple | Callee::Struct => {
                let ty = match want {
                    Some(ty) => ty.clone(),
                    None => self.constructed(call, name, args)?,
                };
                self.record(&ty, args)
            }
        }
    }

    fn callee(&mut self, name: &str, args: &'p [Expr], method: bool) -> Made<Callee<'p>> {
        let local = self
            .local(name)
            .is_some_and(|var| !method || var.ty.function_parts().is_some());
        let function = self.program.find_function(name);
        let structure = self.program.structs().any(|decl| decl.name == name);
        let capsule = self.program.capsules().any(|capsule| capsule.name == name);
        let declared = function.is_some() || structure || capsule;
        let traits = self.program.traits_requiring(name);
        if method && !local && !declared {
            let receiver = args.first().and_then(|receiver| self.type_of(receiver));
            let builtin = receiver.and_then(|ty| crate::typecheck::builtin_method_name(&ty, name));
            if let Some(builtin) = builtin {
                return Ok(Callee::Builtin(builtin));
            }
        }
        let typed = crate::builtins::typed_call(name).is_some();
        let in_table = crate::builtins::lookup(name).is_some();
        let yields = in_table && (local || declared || (method && !traits.is_empty()));
        if (typed || in_table || crate::typecheck::is_builtin_call(name)) && !yields {
            return Ok(Callee::Builtin(name.to_string()));
        }
        if let Some((owner, item)) = name.split_once("::") {
            return Ok(match self.program.traits().any(|decl| decl.name == owner) {
                true => Callee::Trait(owner.to_string(), item.to_string()),
                false => Callee::Variant,
            });
        }
        if local {
            return Ok(Callee::Local);
        }
        if capsule {
            return Err(format!(
                "the capsule `{name}`, which is in another language"
            ));
        }
        if name == TUPLE {
            return Ok(Callee::Tuple);
        }
        if structure {
            return Ok(Callee::Struct);
        }
        if let Some(function) = function {
            return Ok(Callee::Function(function));
        }
        match traits.as_slice() {
            [owner] if method => Ok(Callee::Trait(owner.to_string(), name.to_string())),
            _ => Err(format!("the built-in `{name}`")),
        }
    }

    // ---- Which types

    /// The types a call fills a declaration's parameters in with, the types
    /// its arguments then have, and its result's.
    pub(super) fn bound_to(
        &mut self,
        decl: &FunctionDecl,
        args: &'p [Expr],
        want: Option<&Type>,
    ) -> Made<(Vec<Type>, Vec<Type>, Type)> {
        let mut bound = HashMap::new();
        if !decl.type_params.is_empty() {
            for (param, arg) in decl.params.iter().zip(args) {
                if let Some(found) = self.type_of(arg) {
                    unify_type_params(&plain(&param.ty), &found, &decl.type_params, &mut bound);
                }
            }
            if let Some(want) = want {
                unify_type_params(&plain(&decl.ret), want, &decl.type_params, &mut bound);
            }
        }
        self.filled_in(decl, bound)
    }

    fn filled_in(
        &self,
        decl: &FunctionDecl,
        bound: HashMap<String, Type>,
    ) -> Made<(Vec<Type>, Vec<Type>, Type)> {
        let mut types = Vec::new();
        for param in &decl.type_params {
            let ty = bound.get(param).map(closed).unwrap_or(Type::Unknown);
            if is_open(&ty) {
                return Err(format!(
                    "a call of `{}` that does not say what its {param} is",
                    decl.name
                ));
            }
            types.push(ty);
        }
        let fill = |ty: &Type| plain(&self.projected(&ty.with_params(&decl.type_params, &types)));
        let params = decl.params.iter().map(|param| fill(&param.ty)).collect();
        Ok((types.clone(), params, fill(&decl.ret)))
    }

    /// The type of a struct or a tuple made without a place that says it.
    fn constructed(&mut self, call: &Expr, name: &str, args: &'p [Expr]) -> Made<Type> {
        let mut found = Vec::new();
        for arg in args {
            let ty = self.type_of(arg).ok_or("a value of unknown type")?;
            found.push(closed(&ty));
        }
        if name == TUPLE {
            return Ok(Type::tuple(found));
        }
        let decl = self.program.structs().find(|decl| decl.name == name);
        let decl = decl.ok_or_else(|| format!("the struct {name}"))?;
        if decl.type_params.is_empty() {
            return Ok(Type::Named(name.to_string()));
        }
        let mut bound = HashMap::new();
        for (field, found) in decl.fields.iter().zip(&found) {
            unify_type_params(&plain(&field.ty), found, &decl.type_params, &mut bound);
        }
        let given = (decl.type_params.iter())
            .map(|param| bound.get(param).cloned().unwrap_or(Type::Unknown))
            .collect::<Vec<_>>();
        let ty = Type::Generic {
            name: name.to_string(),
            args: given,
        };
        match is_open(&ty) {
            true => self
                .found(call)
                .filter(|ty| !is_open(ty))
                .ok_or_else(|| format!("a {name} of unknown types")),
            false => Ok(ty),
        }
    }

    /// A struct's or a tuple's value from its fields', in order.
    fn record(&mut self, ty: &Type, args: &'p [Expr]) -> Made<Val> {
        let shape = self.shapes.shape(ty)?;
        let Kind::Record(fields) = shape.kind else {
            return Err(format!("a {} from its fields", ty.to_human()));
        };
        let wanted = args
            .iter()
            .zip(fields.iter().map(|(_, _, ty)| Some(ty.clone())));
        let vals = self.values(&wanted.collect::<Vec<_>>())?;
        let mut parts = Vec::new();
        for ((name, _, _), val) in fields.iter().zip(vals) {
            parts.push(format!(".{name} = {}", self.take(val)?));
        }
        let code = match parts.is_empty() {
            true => format!("({}){{0}}", shape.name),
            false => format!("({}){{{}}}", shape.name, parts.join(", ")),
        };
        self.made(&code, ty)
    }

    // ---- Passing

    /// A call's arguments in order: a value for each, or the place it is.
    fn operands(&mut self, items: &[(&'p Expr, Type, bool)]) -> Made<Vec<Operand>> {
        let mut operands = Vec::with_capacity(items.len());
        for (index, (expr, ty, lent)) in items.iter().enumerate() {
            if *lent {
                operands.push(Operand::Place(self.place(expr)?));
                continue;
            }
            let mut val = self.expr(expr, Some(ty))?;
            let later = &items[index + 1..];
            let changes = later.iter().any(|(expr, _, _)| self.changes(expr));
            let runs = later.iter().any(|(expr, _, _)| !self.quiet(expr));
            // What the call itself may change is read before it does.
            let shared = root_of(expr).is_some_and(|root| {
                let mut lent = items.iter().filter(|(_, _, lent)| *lent);
                lent.any(|(expr, _, _)| root_of(expr) == Some(root))
            });
            let moves = changes || shared;
            if !is_literal(expr) && (moves || (runs && !self.quiet(expr))) {
                val = self.settle(val, moves)?;
            }
            operands.push(Operand::Val(val));
        }
        Ok(operands)
    }

    pub(super) fn call_function(
        &mut self,
        function: &'p FunctionDecl,
        args: &'p [Expr],
        want: Option<&Type>,
    ) -> Made<Val> {
        let (types, params, ret) = self.bound_to(function, args, want)?;
        let name = self.instance(function, types)?;
        let items = (args.iter().zip(params).zip(&function.params))
            .map(|((arg, ty), param)| (arg, ty, is_changed_param(param)))
            .collect::<Vec<_>>();
        let operands = self.operands(&items)?;
        let mut passed = Vec::new();
        for (operand, param) in operands.into_iter().zip(&function.params) {
            passed.push(match operand {
                Operand::Place(place) => self.pointer(&place)?,
                Operand::Val(val) if is_lent(param) => self.borrow(val)?,
                Operand::Val(val) => self.take(val)?,
            });
        }
        self.result(&format!("{name}({})", passed.join(", ")), &ret)
    }

    /// Run a call, and give its result.
    fn result(&mut self, code: &str, ret: &Type) -> Made<Val> {
        if *ret == Type::Void {
            self.line(format!("{code};"));
            return Ok(Val::void());
        }
        self.made(code, ret)
    }

    /// Call a function value, which is a C name, with values it then has.
    pub(super) fn apply(&mut self, function: &str, ty: &Type, args: Vec<Val>) -> Made<Val> {
        let (_, ret) = signature_of(ty)?;
        let mut passed = vec![format!("{function}.held")];
        for arg in args {
            passed.push(self.take(arg)?);
        }
        self.result(&format!("{function}.call({})", passed.join(", ")), &ret)
    }

    // ---- Traits

    /// The implementation of a trait for a type, and what its own type
    /// parameters are there.
    pub(super) fn implementation(
        &self,
        trait_name: &str,
        ty: &Type,
    ) -> Option<(&'p TraitImplDecl, HashMap<String, Type>)> {
        let own = self.program.trait_impls();
        own.into_iter()
            .filter(|implementation| implementation.trait_name == trait_name)
            .find_map(|implementation| {
                let mut bound = HashMap::new();
                let pattern = plain(&implementation.for_type);
                fits(
                    &pattern,
                    &plain(ty),
                    &implementation.type_params,
                    &mut bound,
                )
                .then_some((implementation, bound))
            })
    }

    fn trait_method(
        &mut self,
        trait_name: &str,
        method: &str,
        args: &'p [Expr],
    ) -> Made<&'p FunctionDecl> {
        let missing = || format!("the trait method {trait_name}::{method}");
        let decl = self.program.traits().find(|decl| decl.name == trait_name);
        let decl = decl.and_then(|decl| decl.methods.iter().find(|own| own.name == method));
        let decl = decl.ok_or_else(missing)?;
        let own = |param: &Param| param.ty == Type::Named("Self".to_string());
        let receiver = decl.params.iter().position(own).and_then(|at| args.get(at));
        let implementation = match receiver {
            Some(receiver) => {
                let ty = self.type_of(receiver).map(|ty| closed(&ty));
                ty.and_then(|ty| self.implementation(trait_name, &ty))
                    .map(|(implementation, _)| implementation)
            }
            None => {
                let mut all = self
                    .program
                    .trait_impls()
                    .filter(|own| own.trait_name == trait_name);
                all.next().filter(|_| all.next().is_none())
            }
        };
        let implementation = implementation.ok_or_else(missing)?;
        let mapped = implementation
            .methods
            .iter()
            .find(|own| own.method == method);
        let function = mapped
            .map(|own| own.function.as_str())
            .or(decl.default_function.as_deref());
        function
            .and_then(|name| self.program.find_function(name))
            .ok_or_else(missing)
    }

    pub(super) fn trait_const(
        &mut self,
        trait_name: &str,
        name: &str,
        for_type: &Type,
    ) -> Made<Val> {
        let missing = || format!("the trait constant {trait_name}::{name}");
        let for_type = self.ty(for_type)?;
        let (implementation, _) = self
            .implementation(trait_name, &for_type)
            .ok_or_else(missing)?;
        let value = implementation.constants.iter().find(|own| own.name == name);
        let value = value.ok_or_else(missing)?;
        let decl = self.program.traits().find(|decl| decl.name == trait_name);
        let decl = decl.and_then(|decl| decl.constants.iter().find(|own| own.name == name));
        let ty = plain(&decl.ok_or_else(missing)?.ty);
        self.expr(&value.value, Some(&ty))
    }

    // ---- Functions as values

    /// One of the program's functions, or a built-in, as a value.
    pub(super) fn function_value(&mut self, name: &'p str, want: Option<&Type>) -> Made<Val> {
        let own = self.program.find_function(name);
        let builtin = crate::builtins::lookup(name).map(|builtin| &builtin.decl);
        let decl = own
            .or(builtin)
            .ok_or_else(|| format!("the name `{name}`"))?;
        let mut bound = HashMap::new();
        if let Some((params, ret, _)) = want.and_then(Type::function_parts) {
            for (param, ty) in decl.params.iter().zip(params) {
                unify_type_params(&plain(&param.ty), ty, &decl.type_params, &mut bound);
            }
            unify_type_params(&plain(&decl.ret), ret, &decl.type_params, &mut bound);
        }
        let (types, params, ret) = self.filled_in(decl, bound)?;
        let ty = plain(&Type::function_type(params.clone(), ret.clone(), &[]));
        let outer = std::mem::replace(
            &mut self.f,
            Frame {
                name: name.to_string(),
                ret: Type_(ret.clone()),
                ..Frame::default()
            },
        );
        let made = self.write_function_value(name, own, decl, types, &params, &ret);
        self.f = outer;
        let c = self.shapes.c(&ty)?;
        Ok(Val::read(format!("({c}){{{}, NULL}}", made?), ty))
    }

    fn write_function_value(
        &mut self,
        name: &'p str,
        own: Option<&'p FunctionDecl>,
        decl: &FunctionDecl,
        types: Vec<Type>,
        params: &[Type],
        ret: &Type,
    ) -> Made<String> {
        self.open(false);
        let mut declared = vec!["FGX_UNUSED fgx_held *held".to_string()];
        let mut vals = Vec::new();
        for ty in params {
            let c = self.shapes.c(ty)?;
            let given = self.fresh_name("a");
            declared.push(format!("{c} {given}"));
            self.owns(&given, ty)?;
            vals.push(Val {
                code: given,
                ty: ty.clone(),
                own: Own::Temp,
            });
        }
        let val = match own {
            Some(function) => {
                let target = self.instance(function, types)?;
                let mut passed = Vec::new();
                for (val, param) in vals.into_iter().zip(&decl.params) {
                    passed.push(match is_lent(param) {
                        true => self.borrow(val)?,
                        false => self.take(val)?,
                    });
                }
                self.result(&format!("{target}({})", passed.join(", ")), ret)?
            }
            None => self.library(name, None, vals, ret)?,
        };
        self.leave(val)?;
        let wrapper = unique(&mut self.names, &format!("w_{}", c_name(name)));
        let head = self.head(&wrapper, ret, &declared)?;
        self.finish(&head, ret, true);
        Ok(wrapper)
    }

    /// `|x: i64| x + step`: a C function, and what it holds of the variables
    /// around it, taken when it is made.
    pub(super) fn closure(
        &mut self,
        params: &'p [Param],
        body: &'p Expr,
        want: Option<&Type>,
    ) -> Made<Val> {
        let mut names = Vec::new();
        free_names(body, &mut names);
        let captured = (names.into_iter())
            .filter(|name| !params.iter().any(|param| param.name == *name))
            .filter_map(|name| Some((name.to_string(), self.local(name)?.clone())))
            .collect::<Vec<_>>();
        let ret = want
            .and_then(Type::function_parts)
            .map(|(_, ret, _)| ret.clone());
        let label = unique(&mut self.names, &format!("c_{}", c_name(&self.f.name)));
        let frame = Frame {
            name: self.f.name.clone(),
            params: self.f.params.clone(),
            given: self.f.given.clone(),
            whole: Some(body),
            ..Frame::default()
        };
        let outer = std::mem::replace(&mut self.f, frame);
        let written = self.write_closure(&label, params, body, &captured, ret);
        self.f = outer;
        let ty = written?;
        let c = self.shapes.c(&ty)?;
        if captured.is_empty() {
            return Ok(Val::read(format!("({c}){{{label}, NULL}}"), ty));
        }
        let mut held = Vec::new();
        for (name, var) in &captured {
            let val = Val {
                code: var.code.clone(),
                ty: var.ty.clone(),
                own: match var.owned {
                    true => Own::Var(name.clone()),
                    false => Own::Borrowed,
                },
            };
            held.push((c_name(name), self.take(val)?));
        }
        let env = self.fresh_name("e");
        self.line(format!("E_{label} *{env} = fgx_take(sizeof *{env});"));
        self.line(format!("{env}->head = (fgx_held){{1, let_go_{label}}};"));
        for (index, (name, code)) in held.into_iter().enumerate() {
            self.line(format!("{env}->h{index}_{name} = {code};"));
        }
        self.made(&format!("({c}){{{label}, &{env}->head}}"), &ty)
    }

    fn write_closure(
        &mut self,
        label: &str,
        params: &'p [Param],
        body: &'p Expr,
        captured: &[(String, Var)],
        ret: Option<Type>,
    ) -> Made<Type> {
        self.open(false);
        let (mut members, mut drops) = (String::new(), String::new());
        for (index, (name, var)) in captured.iter().enumerate() {
            let member = format!("h{index}_{}", c_name(name));
            members.push_str(&format!(" {} {member};", self.shapes.c(&var.ty)?));
            if self.shapes.is_counted(&var.ty)? {
                let tag = self.shapes.tag(&var.ty)?;
                drops.push_str(&format!(" drop_{tag}(env->{member});"));
            }
            let mut changed = false;
            each_change(self.program, body, &mut |root| {
                changed |= root == Some(name)
            });
            let code = format!("env->{member}");
            if changed {
                // Each call has its own copy to change.
                let kept = self.shapes.keep(&var.ty, &code)?;
                let own = self.temp(&var.ty, &kept)?;
                self.bind(name, own, var.ty.clone(), true);
            } else {
                self.bind(name, code, var.ty.clone(), false);
            }
        }
        let (mut declared, mut types) = (vec!["FGX_UNUSED fgx_held *held".to_string()], Vec::new());
        for param in params {
            let ty = self.ty(&param.ty)?;
            let name = self.variable_name(&param.name);
            declared.push(format!("{} {name}", self.shapes.c(&ty)?));
            self.bind(&param.name, name, ty.clone(), true);
            types.push(ty);
        }
        let ret = match ret.filter(|ty| !is_open(ty)) {
            Some(ret) => ret,
            None => closed(&self.type_of(body).ok_or("a closure of unknown result")?),
        };
        self.f.ret = Type_(ret.clone());
        let val = self.expr(body, Some(&ret))?;
        self.leave(val)?;
        self.close(false);
        let head = self.head(label, &ret, &declared)?;
        let mut open = String::new();
        if !captured.is_empty() {
            self.bodies.push_str(&format!(
                "typedef struct {{ fgx_held head;{members} }} E_{label};\nstatic void let_go_{label}(fgx_held *held) {{ FGX_UNUSED E_{label} *env = (E_{label} *)held;{drops} fgx_free(held); }}\n"
            ));
            open = format!("    E_{label} *env = (E_{label} *)held;\n");
        }
        let code = std::mem::take(&mut self.f.out);
        self.bodies
            .push_str(&format!("{head} {{\n{open}{code}}}\n\n"));
        Ok(plain(&Type::function_type(types, ret, &[])))
    }
}

/// What a function value takes and gives.
pub(super) fn signature_of(ty: &Type) -> Made<(Vec<Type>, Type)> {
    ty.function_parts()
        .map(|(params, ret, _)| (params.to_vec(), ret.clone()))
        .ok_or_else(|| format!("calling a {}", ty.to_human()))
}

/// Whether a type is one a pattern with type parameters stands for.
fn fits(pattern: &Type, ty: &Type, params: &[String], bound: &mut HashMap<String, Type>) -> bool {
    match (pattern, ty) {
        (Type::Named(name), _) if params.contains(name) => match bound.get(name) {
            Some(known) => known == ty,
            None => {
                bound.insert(name.clone(), ty.clone());
                true
            }
        },
        (
            Type::Generic { name, args },
            Type::Generic {
                name: own,
                args: given,
            },
        ) => {
            name == own
                && args.len() == given.len()
                && args
                    .iter()
                    .zip(given)
                    .all(|(a, b)| fits(a, b, params, bound))
        }
        _ => pattern == ty,
    }
}

/// The names an expression reads or calls, each once, in order.
fn free_names<'e>(expr: &'e Expr, out: &mut Vec<&'e str>) {
    if let Expr::Var(name) | Expr::Call { name, .. } = expr {
        if !out.contains(&name.as_str()) {
            out.push(name);
        }
    }
    each_part(expr, &mut |part| free_names(part, out));
}
