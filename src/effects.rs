use std::collections::{BTreeSet, HashMap};

use crate::ast::{Expr, FunctionDecl, Program, Stmt, StructDecl, Type};
use crate::simd::{check_intrinsic_call, is_simd_intrinsic};
use crate::targets::is_cpu_feature_probe;

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionEffects {
    pub id: String,
    pub name: String,
    pub unsafe_fn: bool,
    pub declared: Vec<String>,
    pub inferred: Vec<String>,
    pub missing: Vec<String>,
    pub invalid: Vec<String>,
    pub capabilities: Vec<String>,
}

pub fn analyze(program: &Program) -> Vec<FunctionEffects> {
    let functions = with_builtins(program);
    let structs = program
        .structs()
        .map(|decl| (decl.name.clone(), decl))
        .collect::<HashMap<_, _>>();

    // A const is read by name in any function, so its type is known in each,
    // as a method call on one needs.
    let consts = program
        .consts()
        .map(|decl| (decl.name.clone(), decl.ty.clone()))
        .collect::<Vec<_>>();
    program
        .functions()
        .map(|function| analyze_function(function, &functions, &structs, &consts))
        .collect()
}

/// The functions a call can reach: the program's, and each built-in from the
/// table whose name the program has not taken. A built-in's declaration
/// carries its effects, so a call to one is read like a call to any function.
struct Callables<'a> {
    functions: HashMap<String, &'a FunctionDecl>,
    /// The method names the program's traits require. In method form, one of
    /// these reaches its trait's method before a built-in of the same name.
    trait_methods: BTreeSet<String>,
}

impl<'a> std::ops::Deref for Callables<'a> {
    type Target = HashMap<String, &'a FunctionDecl>;

    fn deref(&self) -> &Self::Target {
        &self.functions
    }
}

fn with_builtins(program: &Program) -> Callables<'_> {
    let mut functions = program
        .functions()
        .map(|function| (function.name.clone(), function))
        .collect::<HashMap<_, _>>();
    for builtin in crate::builtins::all() {
        let name = &builtin.decl.name;
        if !program.structs().any(|decl| decl.name == *name)
            && !program.capsules().any(|capsule| capsule.name == *name)
        {
            functions.entry(name.clone()).or_insert(&builtin.decl);
        }
    }
    Callables {
        functions,
        trait_methods: program
            .traits()
            .flat_map(|decl| decl.methods.iter().map(|method| method.name.clone()))
            .collect(),
    }
}

/// Whether this declaration is the program's own, not a built-in's.
fn is_own(function: &FunctionDecl) -> bool {
    !crate::builtins::lookup(&function.name)
        .is_some_and(|builtin| std::ptr::eq(&builtin.decl, function))
}

pub fn effects_to_json(functions: &[FunctionEffects]) -> String {
    let mut out = String::new();
    out.push_str("{\n  \"schema\": \"forgentex.effects.v1\",\n  \"functions\": [");
    for (idx, function) in functions.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("\n    {");
        out.push_str(&format!(
            "\n      \"id\": \"{}\",\n      \"name\": \"{}\",\n      \"unsafe\": {},",
            escape(&function.id),
            escape(&function.name),
            function.unsafe_fn
        ));
        push_string_array(&mut out, 6, "declared", &function.declared, true);
        push_string_array(&mut out, 6, "inferred", &function.inferred, true);
        push_string_array(&mut out, 6, "missing", &function.missing, true);
        push_string_array(&mut out, 6, "invalid", &function.invalid, true);
        push_string_array(&mut out, 6, "capabilities", &function.capabilities, false);
        out.push_str("\n    }");
    }
    out.push_str("\n  ]\n}");
    out
}

pub fn is_known_effect(effect: &str) -> bool {
    matches!(
        effect,
        "alloc"
            | "io.read"
            | "io.write"
            | "clock.read"
            | "env.read"
            | "random"
            | "fs.read"
            | "fs.write"
            | "network.read"
            | "network.write"
            | "network.connect"
            | "network.udp"
            | "network.http"
            | "network.websocket"
            | "process.run"
            | "ai"
            | "serialize"
            | "stream"
            | "crypto.sign"
            | "crypto.verify"
            | "crypto.hash"
            | "crypto.secret"
            | "crypto.derive"
            | "crypto.nonce"
            | "ledger.mock"
            | "agent.payment"
            | "agent.patch"
            | "concurrency.task"
            | "concurrency.channel"
            | "concurrency.timer"
            | "gpu.render"
            | "gpu.compute"
            | "media.encode"
            | "memory.raw"
            | "cpu.simd"
            | "cpu.asm"
    ) || effect.starts_with("cpu.")
        || effect.starts_with("target.")
}

pub fn effect_requires_unsafe(effect: &str) -> bool {
    matches!(effect, "memory.raw" | "cpu.asm")
}

pub fn infer_expression_effects(
    program: &Program,
    expr: &Expr,
    bindings: &HashMap<String, Type>,
) -> Vec<String> {
    let functions = with_builtins(program);
    let structs = program
        .structs()
        .map(|decl| (decl.name.clone(), decl))
        .collect::<HashMap<_, _>>();
    let mut effects = BTreeSet::new();
    collect_expr_effects(expr, bindings, &functions, &structs, &mut effects);
    effects.into_iter().collect()
}

fn analyze_function(
    function: &FunctionDecl,
    functions: &Callables<'_>,
    structs: &HashMap<String, &StructDecl>,
    consts: &[(String, Type)],
) -> FunctionEffects {
    let declared = sorted_unique(function.effects.iter().cloned());
    let declared_set = declared.iter().cloned().collect::<BTreeSet<_>>();
    let mut inferred = BTreeSet::new();
    let mut env = consts
        .iter()
        .cloned()
        .chain(
            function
                .params
                .iter()
                .map(|param| (param.name.clone(), param.ty.clone())),
        )
        .collect::<HashMap<_, _>>();

    for param in &function.params {
        collect_type_effects(&param.ty, &mut inferred);
    }
    collect_type_effects(&function.ret, &mut inferred);
    collect_body_effects(&function.body, &mut env, functions, structs, &mut inferred);

    let inferred = inferred.into_iter().collect::<Vec<_>>();
    let missing = inferred
        .iter()
        .filter(|effect| effect_requires_declaration(effect, function.unsafe_fn))
        .filter(|effect| !declared_set.contains(*effect))
        .cloned()
        .collect::<Vec<_>>();
    let invalid = declared
        .iter()
        .filter(|effect| !is_known_effect(effect))
        .cloned()
        .collect::<Vec<_>>();
    let mut capabilities = declared_set;
    for effect in &inferred {
        if !effect_requires_unsafe(effect) || !function.unsafe_fn {
            capabilities.insert(effect.clone());
        }
    }

    FunctionEffects {
        id: function.id.clone(),
        name: function.name.clone(),
        unsafe_fn: function.unsafe_fn,
        declared,
        inferred,
        missing,
        invalid,
        capabilities: capabilities.into_iter().collect(),
    }
}

fn collect_body_effects(
    body: &[Stmt],
    env: &mut HashMap<String, Type>,
    functions: &Callables<'_>,
    structs: &HashMap<String, &StructDecl>,
    effects: &mut BTreeSet<String>,
) {
    for stmt in body {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                match (ty, expr) {
                    // A list literal that initialises a fixed `[T; N]` is the
                    // array itself, built in place: it allocates nothing, so
                    // only its elements' effects count.
                    (Some(Type::Array { .. }), Expr::Array(items)) => {
                        for item in items {
                            collect_expr_effects(item, env, functions, structs, effects);
                        }
                    }
                    _ => collect_expr_effects(expr, env, functions, structs, effects),
                }
                let expr_ty = expr_type(expr, env, functions, structs);
                env.insert(name.clone(), ty.clone().unwrap_or(expr_ty));
            }
            Stmt::Return(Some(expr)) | Stmt::Require(expr) | Stmt::Expr(expr) => {
                collect_expr_effects(expr, env, functions, structs, effects);
            }
            Stmt::Return(None) | Stmt::Break | Stmt::Continue => {}
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_expr_effects(cond, env, functions, structs, effects);
                let mut then_env = env.clone();
                collect_body_effects(then_body, &mut then_env, functions, structs, effects);
                let mut else_env = env.clone();
                collect_body_effects(else_body, &mut else_env, functions, structs, effects);
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                collect_expr_effects(start, env, functions, structs, effects);
                collect_expr_effects(end, env, functions, structs, effects);
                let mut loop_env = env.clone();
                loop_env.insert(var.clone(), Type::loop_counter(var_ty.as_ref()));
                collect_body_effects(body, &mut loop_env, functions, structs, effects);
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                collect_expr_effects(iterable, env, functions, structs, effects);
                let (key_ty, element) = expr_type(iterable, env, functions, structs)
                    .loop_entry_types()
                    .unwrap_or((Type::Unknown, Type::Unknown));
                let mut loop_env = env.clone();
                if let Some(key) = key {
                    loop_env.insert(key.clone(), key_ty);
                }
                loop_env.insert(var.clone(), element);
                collect_body_effects(body, &mut loop_env, functions, structs, effects);
            }
            Stmt::While { cond, body } => {
                collect_expr_effects(cond, env, functions, structs, effects);
                let mut loop_env = env.clone();
                collect_body_effects(body, &mut loop_env, functions, structs, effects);
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                collect_expr_effects(scrutinee, env, functions, structs, effects);
                for arm in arms {
                    let mut arm_env = env.clone();
                    collect_body_effects(&arm.body, &mut arm_env, functions, structs, effects);
                }
            }
            Stmt::Assign { target, expr, .. } => {
                collect_expr_effects(target, env, functions, structs, effects);
                collect_expr_effects(expr, env, functions, structs, effects);
            }
            Stmt::Asm(asm) => {
                effects.insert("cpu.asm".to_string());
                effects.insert("memory.raw".to_string());
                effects.insert(format!("target.{}", asm.target));
                for output in &asm.outputs {
                    env.insert(output.value.clone(), Type::Unknown);
                }
            }
        }
    }
}

fn collect_expr_effects(
    expr: &Expr,
    env: &HashMap<String, Type>,
    functions: &Callables<'_>,
    structs: &HashMap<String, &StructDecl>,
    effects: &mut BTreeSet<String>,
) {
    match expr {
        // Constructing a closure does not execute its body. The type checker
        // records body effects in the closure's Fn contract; an indirect call
        // below then materializes them at the actual execution site.
        Expr::Lambda { .. } => {}
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Var(_)
        | Expr::TraitConst { .. } => {}
        Expr::Unary { expr, .. }
        | Expr::Try(expr)
        | Expr::Cast { expr, .. }
        | Expr::Field { base: expr, .. } => {
            collect_expr_effects(expr, env, functions, structs, effects);
        }
        Expr::Binary { left, right, .. } => {
            collect_expr_effects(left, env, functions, structs, effects);
            collect_expr_effects(right, env, functions, structs, effects);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            collect_expr_effects(cond, env, functions, structs, effects);
            collect_expr_effects(then_value, env, functions, structs, effects);
            collect_expr_effects(else_value, env, functions, structs, effects);
        }
        // A list literal builds a growable vector, so it allocates, as `vec_new`
        // does. (A literal that initialises a fixed array is handled at its `let`.)
        Expr::Array(items) => {
            effects.insert("alloc".to_string());
            for item in items {
                collect_expr_effects(item, env, functions, structs, effects);
            }
        }
        // Rendering text has no effect of its own, as `str_concat` has none.
        Expr::FormatString { values, .. } => {
            for value in values {
                collect_expr_effects(value, env, functions, structs, effects);
            }
        }
        Expr::Call {
            name, args, method, ..
        } => {
            // A method call that reaches a built-in for its receiver's type is
            // that built-in, here as everywhere else.
            let own_function = functions.get(name).is_some_and(|function| is_own(function));
            let local_takes = env
                .get(name)
                .is_some_and(|ty| ty.function_parts().is_some());
            let resolved = if *method && !local_takes && !own_function {
                args.first()
                    .and_then(|receiver| {
                        let receiver_ty = expr_type(receiver, env, functions, structs);
                        crate::typecheck::builtin_method_name(&receiver_ty, name)
                    })
                    .unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            };
            // `ask[Invoice](...)` is `ask`, whatever it is told to make.
            let resolved = match crate::builtins::typed_call(&resolved) {
                Some((base, _)) => base.to_string(),
                None => resolved,
            };
            for effect in builtin_effects(&resolved) {
                effects.insert(effect.to_string());
            }
            // A clone of something that owns a list or a map makes new ones;
            // a clone of plain data allocates nothing.
            if resolved == "clone" {
                if let Some(value) = args.first() {
                    let ty = expr_type(value, env, functions, structs);
                    if owns_heap(&ty, structs, &mut BTreeSet::new()) {
                        effects.insert("alloc".to_string());
                    }
                }
            }
            // A built-in that calls the function it is given performs that
            // function's effects: a spawned task's, or a list function's.
            let callable = match resolved.as_str() {
                "task_spawn" | "task_spawn_parked" => args.first(),
                "task_spawn_on"
                | "task_then"
                | "task_group_spawn"
                | "task_group_spawn_wait"
                | "vec_map"
                | "vec_filter"
                | "vec_any"
                | "vec_all"
                | "vec_find" => args.get(1),
                "vec_fold" => args.get(2),
                _ => None,
            };
            {
                match callable {
                    Some(Expr::Var(target)) => {
                        if let Some(callable) = env.get(target) {
                            if let Some(callable_effects) = callable.function_effect_names() {
                                effects.extend(callable_effects);
                            }
                        } else if let Some(function) = functions.get(target) {
                            for effect in &function.effects {
                                effects.insert(effect.clone());
                            }
                        }
                    }
                    Some(Expr::Lambda { body, .. }) => {
                        collect_expr_effects(body, env, functions, structs, effects);
                    }
                    _ => {}
                }
            }
            if let Some(callable) = env.get(name) {
                if let Some(callable_effects) = callable.function_effect_names() {
                    effects.extend(callable_effects);
                }
            } else if let Some(function) = functions.get(&resolved).filter(|function| {
                // In method form a trait's method is found before a built-in
                // of the same name, as the checker and the interpreter find it.
                is_own(function)
                    || !(*method && resolved == *name && functions.trait_methods.contains(name))
            }) {
                for effect in &function.effects {
                    effects.insert(effect.clone());
                }
                // A built-in that takes a function calls it, and so performs
                // its effects.
                if !is_own(function) {
                    for (param, arg) in function.params.iter().zip(args) {
                        if param.ty.function_parts().is_none() {
                            continue;
                        }
                        match arg {
                            Expr::Var(target) => {
                                if let Some(callable) = env.get(target) {
                                    if let Some(names) = callable.function_effect_names() {
                                        effects.extend(names);
                                    }
                                } else if let Some(passed) = functions.get(target) {
                                    effects.extend(passed.effects.iter().cloned());
                                }
                            }
                            Expr::Lambda { body, .. } => {
                                collect_expr_effects(body, env, functions, structs, effects);
                            }
                            _ => {}
                        }
                    }
                }
            }
            for arg in args {
                collect_expr_effects(arg, env, functions, structs, effects);
            }
        }
        Expr::Index { base, index } => {
            let base_ty = expr_type(base, env, functions, structs);
            if matches!(base_ty, Type::Pointer { .. }) {
                effects.insert("memory.raw".to_string());
            }
            collect_expr_effects(base, env, functions, structs, effects);
            collect_expr_effects(index, env, functions, structs, effects);
        }
        Expr::SliceRange { base, start, end } => {
            collect_expr_effects(base, env, functions, structs, effects);
            collect_expr_effects(start, env, functions, structs, effects);
            collect_expr_effects(end, env, functions, structs, effects);
        }
    }
}

/// Whether a value of this type owns a growable list or map, directly or
/// through a struct's fields. An unknown type is assumed to, since a clone of
/// it may well allocate.
fn owns_heap(
    ty: &Type,
    structs: &HashMap<String, &StructDecl>,
    visiting: &mut BTreeSet<String>,
) -> bool {
    match ty {
        Type::Generic { name, .. } if name == "Vec" || name == "Map" => true,
        Type::Generic { name, args } => {
            let fields = structs
                .get(name)
                .filter(|_| visiting.insert(name.clone()))
                .is_some_and(|decl| {
                    decl.fields
                        .iter()
                        .any(|field| owns_heap(&field.ty, structs, visiting))
                });
            fields || args.iter().any(|arg| owns_heap(arg, structs, visiting))
        }
        Type::Array { elem, .. } => owns_heap(elem, structs, visiting),
        Type::Named(name) => match structs.get(name) {
            Some(decl) if visiting.insert(name.clone()) => decl
                .fields
                .iter()
                .any(|field| owns_heap(&field.ty, structs, visiting)),
            Some(_) => false,
            None => false,
        },
        Type::Unknown => true,
        _ => false,
    }
}

fn expr_type(
    expr: &Expr,
    env: &HashMap<String, Type>,
    functions: &Callables<'_>,
    structs: &HashMap<String, &StructDecl>,
) -> Type {
    match expr {
        Expr::Lambda { .. } => Type::Unknown,
        Expr::Int(_) => Type::Primitive("$int".to_string()),
        Expr::Float(_) => Type::Primitive("$float".to_string()),
        Expr::Bool(_) => Type::Bool,
        Expr::String(_) => Type::Primitive("str".to_string()),
        Expr::TraitConst { .. } => Type::Unknown,
        Expr::Var(name) => env
            .get(name)
            .cloned()
            .or_else(|| functions.get(name).map(|function| fn_value_type(function)))
            .unwrap_or(Type::Unknown),
        Expr::Unary { op, expr } => {
            if op == "!" {
                Type::Bool
            } else {
                expr_type(expr, env, functions, structs)
            }
        }
        Expr::Try(expr) => expr_type(expr, env, functions, structs)
            .try_payload_type()
            .unwrap_or(Type::Unknown),
        Expr::Binary { op, left, right } => match op.as_str() {
            "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => Type::Bool,
            _ => {
                let left_ty = expr_type(left, env, functions, structs);
                if !left_ty.is_literal() {
                    left_ty
                } else {
                    expr_type(right, env, functions, structs)
                }
            }
        },
        Expr::Conditional {
            then_value,
            else_value,
            ..
        } => {
            let then_ty = expr_type(then_value, env, functions, structs);
            if then_ty.is_literal() || then_ty == Type::Unknown {
                expr_type(else_value, env, functions, structs)
            } else {
                then_ty
            }
        }
        Expr::Array(items) => Type::Generic {
            name: "Vec".to_string(),
            args: vec![items
                .first()
                .map(|item| expr_type(item, env, functions, structs))
                .unwrap_or(Type::Unknown)],
        },
        Expr::FormatString { .. } => Type::Primitive("str".to_string()),
        Expr::Call { name, args, .. } => {
            if is_cpu_feature_probe(name) || name == "aligned" {
                Type::Bool
            } else if is_simd_intrinsic(name) {
                let arg_types = args
                    .iter()
                    .map(|arg| expr_type(arg, env, functions, structs))
                    .collect::<Vec<_>>();
                check_intrinsic_call(name, &arg_types, "@effects").0
            } else if let Some((_, ret, _)) = env.get(name).and_then(Type::function_parts) {
                ret.clone()
            } else if name == crate::ast::TUPLE {
                Type::tuple(
                    args.iter()
                        .map(|arg| expr_type(arg, env, functions, structs))
                        .collect(),
                )
            } else if let Some(decl) = structs.get(name) {
                // What a generic one is filled in with is not needed here; a
                // field of an unknown type is assumed to allocate.
                match decl.type_params.len() {
                    0 => Type::Named(name.clone()),
                    count => Type::Generic {
                        name: name.clone(),
                        args: vec![Type::Unknown; count],
                    },
                }
            } else {
                // A method call that reaches a built-in for its receiver's
                // type returns what that built-in returns, so the next call
                // in a chain, `line.split(",").map(f)`, is resolved too.
                let own = functions.get(name).is_some_and(|function| is_own(function));
                let resolved = match (expr, args.first()) {
                    (Expr::Call { method: true, .. }, Some(receiver)) if !own => {
                        let receiver_ty = expr_type(receiver, env, functions, structs);
                        crate::typecheck::builtin_method_name(&receiver_ty, name)
                    }
                    _ => None,
                };
                let name = resolved.as_deref().unwrap_or(name.as_str());
                functions
                    .get(name)
                    .map(|function| function.ret.clone())
                    .or_else(|| crate::typecheck::builtin_return_shape(name))
                    .unwrap_or(Type::Unknown)
            }
        }
        Expr::Cast { ty, .. } => ty.clone(),
        Expr::Field { base, field } => {
            let base_ty = expr_type(base, env, functions, structs);
            if field == "len" && matches!(base_ty, Type::Slice { .. } | Type::Array { .. }) {
                return Type::Primitive("usize".to_string());
            }
            crate::ast::struct_of(&base_ty, |name| structs.get(name).copied())
                .and_then(|decl| {
                    let field = decl.fields.iter().find(|known| known.name == *field)?;
                    Some(field.ty.clone())
                })
                .unwrap_or(Type::Unknown)
        }
        Expr::Index { base, .. } => expr_type(base, env, functions, structs)
            .element_type()
            .unwrap_or(Type::Unknown),
        Expr::SliceRange { base, .. } => match expr_type(base, env, functions, structs) {
            Type::Slice { mutable, elem } => Type::Slice { mutable, elem },
            Type::Array { elem, .. } => Type::Slice {
                mutable: false,
                elem,
            },
            _ => Type::Unknown,
        },
    }
}

fn fn_value_type(function: &FunctionDecl) -> Type {
    Type::generic_function_type(
        &function.type_params,
        &function.type_bounds,
        function
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect(),
        function.ret.clone(),
        &function.effects,
    )
}

fn collect_type_effects(ty: &Type, effects: &mut BTreeSet<String>) {
    match ty {
        Type::Pointer { elem, .. } => {
            effects.insert("memory.raw".to_string());
            collect_type_effects(elem, effects);
        }
        Type::Slice { elem, .. } | Type::Array { elem, .. } => collect_type_effects(elem, effects),
        Type::Generic { name, args } => {
            if name == "SecretKey" {
                effects.insert("crypto.secret".to_string());
            }
            for arg in args {
                collect_type_effects(arg, effects);
            }
        }
        Type::Bool | Type::Primitive(_) | Type::Named(_) | Type::Void | Type::Unknown => {}
    }
}

fn effect_requires_declaration(effect: &str, unsafe_fn: bool) -> bool {
    !(unsafe_fn && (matches!(effect, "cpu.asm" | "memory.raw") || effect.starts_with("target.")))
}

fn builtin_effects(name: &str) -> Vec<&'static str> {
    if is_simd_intrinsic(name) {
        return vec!["cpu.simd"];
    }
    match name {
        "task_spawn"
        | "task_spawn_parked"
        | "task_spawn_on"
        | "task_then"
        | "task_wait_on"
        | "task_await"
        | "task_poll"
        | "task_cancel"
        | "task_wake"
        | "wake_token_new"
        | "wake_token_signal"
        | "wake_token_select"
        | "readiness_arm_token"
        | "readiness_arm_task"
        | "task_group_new"
        | "task_group_spawn"
        | "task_group_spawn_wait"
        | "task_group_await_next"
        | "task_group_await_all"
        | "task_group_cancel" => vec!["concurrency.task"],
        "wake_token_wait" | "task_wait" | "task_race" | "task_timeout" => {
            vec!["concurrency.task", "concurrency.timer"]
        }
        "readiness_wait" | "readiness_wait_timeout" => vec![
            "concurrency.task",
            "concurrency.channel",
            "concurrency.timer",
        ],
        "clock_new"
        | "clock_now"
        | "timer_after"
        | "timer_cancel"
        | "timer_reschedule"
        | "timer_interval"
        | "timer_interval_next"
        | "timer_interval_cancel"
        | "clock_advance" => {
            vec!["concurrency.timer"]
        }
        "channel_new"
        | "channel_send"
        | "channel_recv"
        | "channel_close"
        | "readiness_arm_channel"
        | "readiness_arm_channel_send" => {
            vec!["concurrency.channel"]
        }
        "readiness_arm_file_read" => vec!["fs.read"],
        "readiness_arm_file_create" => vec!["fs.write"],
        "push" => vec!["alloc"],
        // A new list grown element by element, as `push` grows one.
        "vec_map" | "vec_filter" => vec!["alloc"],
        "core_fs_scope_read"
        | "core_runtime_fs_scope_read"
        | "core_fs_read_text"
        | "core_runtime_fs_read_text" => vec!["fs.read"],
        "core_fs_scope_write"
        | "core_runtime_fs_scope_write"
        | "core_fs_write_text"
        | "core_runtime_fs_write_text" => vec!["fs.write"],
        "core_fs_copy_text" | "core_runtime_fs_copy_text" => vec!["fs.read", "fs.write"],
        "core_io_read_file"
        | "core_runtime_io_read_file"
        | "core_io_read_bytes"
        | "core_runtime_io_read_bytes"
        | "core_io_list_dir"
        | "core_runtime_io_list_dir" => vec!["fs.read"],
        "core_io_write_file"
        | "core_runtime_io_write_file"
        | "core_io_write_file_atomic"
        | "core_runtime_io_write_file_atomic"
        | "core_io_write_bytes_atomic"
        | "core_runtime_io_write_bytes_atomic"
        | "core_io_publish_text_artifact"
        | "core_runtime_io_publish_text_artifact"
        | "core_io_publish_bytes_artifact"
        | "core_runtime_io_publish_bytes_artifact" => vec!["fs.write"],
        "core_io_copy_file"
        | "core_runtime_io_copy_file"
        | "core_io_copy_file_atomic"
        | "core_runtime_io_copy_file_atomic" => vec!["fs.read", "fs.write"],
        "core_socket_tcp_request" => vec!["network.connect", "network.write", "network.read"],
        "core_socket_tcp_send" => vec!["network.connect", "network.write"],
        "core_hash_sha256" | "core_hash_hmac_sha256" => vec!["crypto.hash"],
        "core_hash_ct_eq" => Vec::new(),
        "core_net_http_get" | "core_runtime_net_http_get" => {
            vec!["network.connect", "network.read", "network.http"]
        }
        "core_net_http_post" | "core_runtime_net_http_post" => {
            vec![
                "network.connect",
                "network.write",
                "network.read",
                "network.http",
            ]
        }
        "core_net_tcp_send" | "core_runtime_net_tcp_send" => {
            vec!["network.connect", "network.write"]
        }
        "core_net_udp_send" | "core_runtime_net_udp_send" => {
            vec!["network.udp", "network.write"]
        }
        "core_net_websocket_send" | "core_runtime_net_websocket_send" => {
            vec!["network.connect", "network.write", "network.websocket"]
        }
        "core_serialize_text_len" | "core_runtime_serialize_text_len" => vec!["serialize"],
        "core_stream_count_bytes" | "core_runtime_stream_count_bytes" => vec!["stream"],
        "core_crypto_mock_secret_key" | "core_runtime_crypto_mock_secret_key" => {
            vec!["crypto.secret"]
        }
        "core_crypto_public_key_ed25519" | "core_runtime_crypto_public_key_ed25519" => {
            vec!["crypto.derive", "crypto.secret"]
        }
        "core_crypto_hash_blake3" | "core_runtime_crypto_hash_blake3" => vec!["crypto.hash"],
        "core_crypto_sign_ed25519" | "core_runtime_crypto_sign_ed25519" => {
            vec!["crypto.sign", "crypto.secret"]
        }
        "core_crypto_verify_ed25519" | "core_runtime_crypto_verify_ed25519" => {
            vec!["crypto.verify"]
        }
        "core_crypto_nonce" | "core_runtime_crypto_nonce" => vec!["crypto.nonce"],
        "core_crypto_export_secret_key" | "core_runtime_crypto_export_secret_key" => {
            vec!["crypto.secret", "serialize"]
        }
        "core_crypto_clone_secret_key" | "core_runtime_crypto_clone_secret_key" => {
            vec!["crypto.secret"]
        }
        "core_agent_log_secret" | "core_runtime_agent_log_secret" => {
            vec!["crypto.secret", "io.write"]
        }
        "core_agent_token_amount" | "core_runtime_agent_token_amount" => vec!["ledger.mock"],
        "core_agent_payment_receipt" | "core_runtime_agent_payment_receipt" => {
            vec!["agent.payment", "ledger.mock"]
        }
        "core_agent_receipt_ok" | "core_runtime_agent_receipt_ok" => Vec::new(),
        "core_agent_signed_patch_hash" | "core_runtime_agent_signed_patch_hash" => {
            vec!["agent.patch", "crypto.hash"]
        }
        _ => Vec::new(),
    }
}

fn sorted_unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    values
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn push_string_array(
    out: &mut String,
    indent: usize,
    key: &str,
    values: &[String],
    trailing: bool,
) {
    out.push('\n');
    out.push_str(&" ".repeat(indent));
    out.push_str(&format!("\"{key}\": ["));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!("\"{}\"", escape(value)));
    }
    out.push(']');
    if trailing {
        out.push(',');
    }
}

use crate::json::escape;
