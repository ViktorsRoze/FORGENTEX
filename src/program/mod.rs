//! A whole program as one C file, for `fgx build app.fgx --exe`.
//!
//! The C backend in `c_backend.rs` makes libraries another program calls, with
//! types a C caller can hold. This one makes a program that stands alone: text,
//! lists, maps, closures, and everything `main` reaches, over a small runtime
//! (`runtime.c`) that is part of the file. What it builds prints what
//! `fgx run` prints and ends with the same status.
//!
//! - Every function is generated for the types it is called with, so nothing
//!   is decided while the program runs.
//! - Values have the interpreter's rule: a copy is cheap and shares, and a
//!   change first makes sure nobody else has the value (`shapes.rs`).
//! - A callee owns what it is given and lets go of it; what is lent, `&T` and
//!   `&[T]`, stays the caller's. A variable that is not used again gives its
//!   value away instead of sharing it, which is what lets a list handed from
//!   call to call be changed in place.
//! - Operands are evaluated left to right, as written. C does not promise
//!   that, so an operand goes into a variable of its own when a later one does
//!   more than read.
//!
//! What it does not cover is refused by name, with where it is used. It never
//! builds a program that would behave differently.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use crate::ast::{Expr, FunctionDecl, Lent, Pattern, Program, Stmt, Type, TUPLE};
use crate::typecheck::{address, unify_type_params, ExprTypes};

mod calls;
mod compile;
mod library;
mod shapes;
mod start;
mod text_case;
mod world;

use shapes::{c_string, is_text, list_of, number, option_of, plain, text, Kind, Op, Shapes};

pub use compile::{build, write_c};
pub use world::Allowed;
use world::{Part, Patterns};

const RUNTIME: &str = include_str!("runtime.c");

/// Why a program was not built: each a line, with where in it.
#[derive(Debug, Default)]
pub struct Refused {
    /// What a built program does not have yet.
    pub missing: Vec<String>,
    /// What it reaches that it was not given any of, by the option to add.
    pub denied: Vec<String>,
}

impl Refused {
    fn missing(what: &str) -> Self {
        Self {
            missing: vec![what.to_string()],
            ..Self::default()
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        if !self.missing.is_empty() {
            parts.push(format!(
                "this program uses what a built program does not have yet; `fgx run` runs it:\n  - {}",
                self.missing.join("\n  - ")
            ));
        }
        if !self.denied.is_empty() {
            parts.push(format!(
                "this program reaches outside itself, and what it may reach is said when it is built; add:\n  {}",
                self.denied.join("\n  ")
            ));
        }
        f.write_str(&parts.join("\n"))
    }
}

/// The C of a checked program that may reach what is `allowed`.
pub fn to_c(program: &Program, allowed: &Allowed) -> Result<String, Refused> {
    let mut settled = program.clone();
    let types = crate::settle::program(&mut settled);
    let main = settled
        .find_function("main")
        .ok_or_else(|| Refused::missing("there is no `main` function to start"))?;
    let mut builder = Builder::new(&settled, &types, allowed);
    let start = builder.start(main);
    while let Some(job) = builder.waiting.pop_front() {
        builder.function(job);
    }
    let start = match start {
        Ok(start) => start,
        Err(error) => {
            builder.report("main", error);
            String::new()
        }
    };
    let declarations = match builder.shapes.declarations() {
        Ok(declarations) => declarations,
        Err(error) => {
            builder.report("main", error);
            String::new()
        }
    };
    if !builder.missing.is_empty() || !builder.denied.is_empty() {
        let joined = |places: BTreeSet<String>| {
            let places = places.into_iter().collect::<Vec<_>>();
            places.join(", ")
        };
        let (missing, denied) = (builder.missing.into_iter(), builder.denied.into_iter());
        return Err(Refused {
            missing: missing
                .map(|(what, places)| format!("{what} (in {})", joined(places)))
                .collect(),
            denied: denied
                .map(|(option, places)| format!("{option:<24} for {}", joined(places)))
                .collect(),
        });
    }
    let parts = builder.parts_code();
    let helpers = builder.helpers.iter().map(|(_, code)| code.as_str());
    let helpers = helpers.collect::<String>();
    Ok(format!(
        "{RUNTIME}{parts}\n/* ---- The program's types */\n\n{declarations}\n/* ---- The library it uses */\n\n{helpers}\n/* ---- Its functions */\n\n{}\n{}\n{start}",
        builder.protos, builder.bodies
    ))
}

/// A function to generate, for the types it was called with.
struct Job<'p> {
    function: &'p FunctionDecl,
    types: Vec<Type>,
    name: String,
}

/// Who lets go of a value.
#[derive(Clone, Debug, PartialEq)]
enum Own {
    /// Someone else: it is only read here, and is there until the statement
    /// ends.
    Borrowed,
    /// Whoever takes it: the code makes a value nobody has yet, and stands in
    /// the output once.
    Fresh,
    /// The statement: it is in a variable that is let go of at its end, unless
    /// someone takes it first.
    Temp,
    /// A variable of the program by this name.
    Var(String),
}

/// An expression's value: C code for it, its type, and who owns it.
#[derive(Clone, Debug)]
struct Val {
    code: String,
    ty: Type,
    own: Own,
}

impl Val {
    fn read(code: impl Into<String>, ty: Type) -> Self {
        Self {
            code: code.into(),
            ty,
            own: Own::Borrowed,
        }
    }

    fn fresh(code: impl Into<String>, ty: Type) -> Self {
        Self {
            code: code.into(),
            ty,
            own: Own::Fresh,
        }
    }

    fn void() -> Self {
        Self::read("(fgx_void)0", Type::Void)
    }
}

/// A variable of the program.
#[derive(Clone, Debug)]
struct Var {
    code: String,
    ty: Type,
    /// This function lets go of it; what is lent, captured, or borrowed from a
    /// list being walked is not its own.
    owned: bool,
    /// The scope it is in.
    depth: usize,
}

#[derive(Clone, Debug, Default)]
struct Scope {
    vars: HashMap<String, Var>,
    /// What is let go of when it ends: C names and types.
    owned: Vec<(String, Type)>,
    is_loop: bool,
}

/// What a block still has to do after the statement being generated.
#[derive(Clone, Copy)]
struct Rest<'p> {
    after: &'p [Stmt],
    /// For a loop's body, the scope it opened: a variable from outside it is
    /// used again when the body runs again.
    repeats: Option<usize>,
}

/// The function being generated.
#[derive(Clone, Default)]
struct Frame<'p> {
    name: String,
    /// Its type parameters, and what they are this time.
    params: Vec<String>,
    given: Vec<Type>,
    ret: Type_,
    out: String,
    scopes: Vec<Scope>,
    names: BTreeSet<String>,
    count: usize,
    rest: Vec<Rest<'p>>,
    now: Option<&'p Stmt>,
    /// The expression being generated runs more than once, a `while`'s test.
    repeated: bool,
    /// For a closure, the expression that is all of it.
    whole: Option<&'p Expr>,
    /// Variables something bound now reads from: walked, or matched on.
    watched: Vec<String>,
}

/// `Type` with a default, for a frame that is not open.
#[derive(Clone)]
struct Type_(Type);

impl Default for Type_ {
    fn default() -> Self {
        Self(Type::Void)
    }
}

/// A step into a place, its index already evaluated.
enum Step {
    Field(String),
    Index(String, Type, String),
}

/// Somewhere a value can be changed: a variable and a way into it.
struct Place {
    root: String,
    ty: Type,
    steps: Vec<Step>,
}

struct Builder<'p> {
    program: &'p Program,
    types: &'p ExprTypes,
    shapes: Shapes<'p>,
    waiting: VecDeque<Job<'p>>,
    functions: BTreeMap<String, String>,
    names: BTreeSet<String>,
    protos: String,
    bodies: String,
    /// The library's functions this program has, in the order they were first
    /// needed.
    helpers: Vec<(String, String)>,
    parts: BTreeSet<Part>,
    patterns: Patterns,
    allowed: &'p Allowed,
    missing: BTreeMap<String, BTreeSet<String>>,
    denied: BTreeMap<String, BTreeSet<String>>,
    f: Frame<'p>,
}

type Made<T> = Result<T, String>;

impl<'p> Builder<'p> {
    fn new(program: &'p Program, types: &'p ExprTypes, allowed: &'p Allowed) -> Self {
        Self {
            program,
            types,
            shapes: Shapes::new(program),
            waiting: VecDeque::new(),
            functions: BTreeMap::new(),
            names: BTreeSet::new(),
            protos: String::new(),
            bodies: String::new(),
            helpers: Vec::new(),
            parts: BTreeSet::new(),
            patterns: Patterns::default(),
            allowed,
            missing: BTreeMap::new(),
            denied: BTreeMap::new(),
            f: Frame::default(),
        }
    }

    fn report(&mut self, place: &str, what: String) {
        let places = self.missing.entry(what).or_default();
        places.insert(place.to_string());
    }

    // ---- Functions

    /// The C function for one of the program's, for these types of its
    /// parameters; generated once.
    fn instance(&mut self, function: &'p FunctionDecl, types: Vec<Type>) -> Made<String> {
        let mut key = function.name.clone();
        for ty in &types {
            key.push('|');
            key.push_str(&ty.to_agent());
        }
        if let Some(name) = self.functions.get(&key) {
            return Ok(name.clone());
        }
        let mut wanted = format!("f_{}", c_name(&function.name));
        for ty in &types {
            wanted.push('_');
            wanted.push_str(self.shapes.tag(ty)?.trim_start_matches("T_"));
        }
        let name = unique(&mut self.names, &wanted);
        self.functions.insert(key, name.clone());
        self.waiting.push_back(Job {
            function,
            types,
            name: name.clone(),
        });
        Ok(name)
    }

    fn function(&mut self, job: Job<'p>) {
        let place = job.function.name.clone();
        if let Err(error) = self.write_function(job) {
            self.report(&place, error);
        }
    }

    fn write_function(&mut self, job: Job<'p>) -> Made<()> {
        let function = job.function;
        if function.unsafe_fn || function.has_asm() {
            return Err("unsafe and assembly code".to_string());
        }
        self.f = Frame {
            name: function.name.clone(),
            params: function.type_params.clone(),
            given: job.types,
            ..Frame::default()
        };
        let ret = self.ty(&function.ret)?;
        self.f.ret = Type_(ret.clone());
        self.open(false);
        let mut params = Vec::new();
        for param in &function.params {
            let ty = self.ty(&param.ty)?;
            let c = self.shapes.c(&ty)?;
            let name = self.variable_name(&param.name);
            let changed = is_changed_param(param);
            let (declared, code) = match changed {
                true => (format!("{c} *{name}"), format!("(*{name})")),
                false => (format!("{c} {name}"), name.clone()),
            };
            params.push(declared);
            let owned = !changed && !is_lent(param);
            self.bind(&param.name, code, ty, owned);
        }
        let head = self.head(&job.name, &ret, &params)?;
        let ends = self.body(&function.body, None);
        self.finish(&head, &ret, ends);
        self.protos.push_str(&format!("{head};\n"));
        Ok(())
    }

    fn head(&mut self, name: &str, ret: &Type, params: &[String]) -> Made<String> {
        let ret = match ret {
            Type::Void => "void".to_string(),
            ret => self.shapes.c(ret)?,
        };
        let params = match params {
            [] => "void".to_string(),
            params => params.join(", "),
        };
        Ok(format!("static {ret} {name}({params})"))
    }

    /// Close the frame's outermost scope and put the function in the output.
    fn finish(&mut self, head: &str, ret: &Type, ended: bool) {
        self.close(!ended);
        if !ended && *ret != Type::Void {
            self.line("fgx_trap(\"internal\", \"a function ended without its result\");");
        }
        let frame = std::mem::take(&mut self.f);
        self.bodies
            .push_str(&format!("{head} {{\n{}}}\n\n", frame.out));
    }

    // ---- Output, scopes, and who lets go

    fn line(&mut self, text: impl AsRef<str>) {
        self.f.out.push_str("    ");
        self.f.out.push_str(text.as_ref());
        self.f.out.push('\n');
    }

    fn fresh_name(&mut self, start: &str) -> String {
        self.f.count += 1;
        format!("{start}{}", self.f.count)
    }

    fn variable_name(&mut self, name: &str) -> String {
        let wanted = format!("v_{}", c_name(name));
        unique(&mut self.f.names, &wanted)
    }

    /// A C variable that holds a value, which nobody is told to let go of.
    fn temp(&mut self, ty: &Type, code: &str) -> Made<String> {
        let name = self.fresh_name("t");
        let c = self.shapes.c(ty)?;
        self.line(format!("{c} {name} = {code};"));
        Ok(name)
    }

    fn open(&mut self, is_loop: bool) {
        self.f.scopes.push(Scope {
            is_loop,
            ..Scope::default()
        });
    }

    /// End the innermost scope. `live` is whether the program gets there.
    fn close(&mut self, live: bool) {
        if live {
            let depth = self.f.scopes.len() - 1;
            self.let_go(depth);
        }
        self.f.scopes.pop();
    }

    /// Let go of everything in the scopes from `depth` in, without ending
    /// them.
    fn let_go(&mut self, depth: usize) {
        let mut drops = Vec::new();
        for scope in self.f.scopes[depth..].iter().rev() {
            drops.extend(scope.owned.iter().rev().cloned());
        }
        for (name, ty) in drops {
            // Its shape was asked for when it was made.
            if let Ok(tag) = self.shapes.tag(&ty) {
                self.line(format!("drop_{tag}({name});"));
            }
        }
    }

    /// Have the innermost scope let go of a C variable.
    fn owns(&mut self, name: &str, ty: &Type) -> Made<()> {
        if self.shapes.is_counted(ty)? {
            let scope = self.f.scopes.last_mut().expect("a scope is open");
            scope.owned.push((name.to_string(), ty.clone()));
        }
        Ok(())
    }

    fn bind(&mut self, name: &str, code: String, ty: Type, owned: bool) {
        let depth = self.f.scopes.len() - 1;
        let counted = self.shapes.is_counted(&ty).unwrap_or(false);
        let scope = self.f.scopes.last_mut().expect("a scope is open");
        if owned && counted {
            scope.owned.push((code.clone(), ty.clone()));
        }
        let var = Var {
            code,
            ty,
            owned,
            depth,
        };
        scope.vars.insert(name.to_string(), var);
    }

    fn local(&self, name: &str) -> Option<&Var> {
        let scopes = self.f.scopes.iter().rev();
        scopes.into_iter().find_map(|scope| scope.vars.get(name))
    }

    /// Code for a value that is only read, until the statement ends.
    fn borrow(&mut self, val: Val) -> Made<String> {
        if val.own == Own::Fresh && self.shapes.is_counted(&val.ty)? {
            let name = self.temp(&val.ty, &val.code)?;
            self.owns(&name, &val.ty)?;
            return Ok(name);
        }
        Ok(val.code)
    }

    /// The same, as a name that can stand in the output any number of times.
    fn hold(&mut self, val: Val) -> Made<String> {
        let ty = val.ty.clone();
        let code = self.borrow(val)?;
        if is_simple(&code) {
            return Ok(code);
        }
        self.temp(&ty, &code)
    }

    /// Code for a value its reader then has: one more owner, or the value
    /// itself if nobody else needs it.
    fn take(&mut self, val: Val) -> Made<String> {
        match val.own {
            Own::Fresh => Ok(val.code),
            Own::Temp => {
                for scope in self.f.scopes.iter_mut().rev() {
                    scope.owned.retain(|(name, _)| *name != val.code);
                }
                Ok(val.code)
            }
            Own::Var(name) if self.shapes.is_counted(&val.ty)? && self.is_last_use(&name) => {
                let given = self.temp(&val.ty, &val.code)?;
                let c = self.shapes.c(&val.ty)?;
                self.line(format!("memset(&{}, 0, sizeof({c}));", val.code));
                Ok(given)
            }
            Own::Borrowed | Own::Var(_) => self.shapes.keep(&val.ty, &val.code),
        }
    }

    /// Whether a variable read in the statement at hand is not read again: it
    /// can give its value away.
    fn is_last_use(&self, name: &str) -> bool {
        let Some(var) = self.local(name) else {
            return false;
        };
        if !var.owned || self.f.repeated || self.f.watched.iter().any(|own| own == name) {
            return false;
        }
        let mut seen = 0;
        let Some(now) = self.f.now else {
            if let Some(whole) = self.f.whole {
                mentions(whole, name, &mut seen);
            }
            return seen == 1;
        };
        mentions_in_stmt(now, name, &mut seen);
        match now {
            // Its old value ends here whatever comes later.
            Stmt::Assign {
                target: Expr::Var(target),
                ..
            } if target == name => return seen == 2,
            Stmt::Return(_) => return seen == 1,
            _ if seen != 1 => return false,
            _ => {}
        }
        self.f.rest.iter().all(|rest| {
            let mut later = 0;
            for stmt in rest.after {
                mentions_in_stmt(stmt, name, &mut later);
            }
            later == 0 && rest.repeats.is_none_or(|depth| var.depth >= depth)
        })
    }

    /// Fix a value where it is, before something after it runs.
    fn settle(&mut self, val: Val, changes: bool) -> Made<Val> {
        if val.ty == Type::Void {
            return Ok(val);
        }
        let counted = self.shapes.is_counted(&val.ty)?;
        let code = match counted && changes && val.own != Own::Temp {
            true => self.take(val.clone())?,
            false if val.own == Own::Temp => return Ok(val),
            false => val.code.clone(),
        };
        let name = self.temp(&val.ty, &code)?;
        let own = if counted && (changes || val.own == Own::Fresh) {
            self.owns(&name, &val.ty)?;
            Own::Temp
        } else {
            Own::Borrowed
        };
        Ok(Val {
            code: name,
            ty: val.ty,
            own,
        })
    }

    /// A value that was just made, in a variable of its own.
    fn made(&mut self, code: &str, ty: &Type) -> Made<Val> {
        let name = self.temp(ty, code)?;
        self.owns(&name, ty)?;
        Ok(Val {
            code: name,
            ty: ty.clone(),
            own: Own::Temp,
        })
    }

    // ---- Types

    /// A type as it is this time: with the function's type parameters filled
    /// in, and as a built program has it.
    fn ty(&self, ty: &Type) -> Made<Type> {
        let filled = ty.with_params(&self.f.params, &self.f.given);
        let ty = plain(&self.projected(&filled));
        Ok(ty)
    }

    /// `Iterator::Item[Words]` as the type that implementation names.
    fn projected(&self, ty: &Type) -> Type {
        if let Some((trait_name, item, subject)) = ty.associated_projection_parts() {
            let subject = self.projected(subject);
            let found = self.implementation(trait_name, &subject);
            if let Some((implementation, bound)) = found {
                let own = implementation.associated_types.iter();
                if let Some(own) = own.into_iter().find(|own| own.name == item) {
                    let given = (implementation.type_params.iter())
                        .map(|name| bound.get(name).cloned().unwrap_or(Type::Unknown))
                        .collect::<Vec<_>>();
                    return self
                        .projected(&own.ty.with_params(&implementation.type_params, &given));
                }
            }
            return ty.clone();
        }
        match ty {
            Type::Generic { name, args } => Type::Generic {
                name: name.clone(),
                args: args.iter().map(|arg| self.projected(arg)).collect(),
            },
            Type::Slice { mutable, elem } => Type::Slice {
                mutable: *mutable,
                elem: Box::new(self.projected(elem)),
            },
            Type::Array { elem, len } => Type::Array {
                elem: Box::new(self.projected(elem)),
                len: *len,
            },
            _ => ty.clone(),
        }
    }

    /// What the checker found an expression to be; a literal's type and an
    /// unknown one are still open.
    fn found(&self, expr: &Expr) -> Option<Type> {
        if let Expr::Var(name) = expr {
            if let Some(var) = self.local(name) {
                return Some(var.ty.clone());
            }
        }
        self.ty(self.types.found.get(&address(expr))?).ok()
    }

    /// The type an expression has, worked out by generating it if the checker
    /// left it open.
    fn type_of(&mut self, expr: &'p Expr) -> Option<Type> {
        let found = self.found(expr);
        if found.as_ref().is_some_and(|ty| !is_unknown(ty)) || is_literal(expr) {
            return found;
        }
        let (length, written) = (self.f.out.len(), self.bodies.len());
        let (scopes, count) = (self.f.scopes.clone(), self.f.count);
        let tried = self.expr(expr, None);
        self.f.out.truncate(length);
        self.bodies.truncate(written);
        self.f.scopes = scopes;
        self.f.count = count;
        tried.ok().map(|val| val.ty).or(found)
    }

    /// The one type several values in an expression have, by the first that
    /// says it.
    fn agreed(&mut self, expr: &Expr, values: impl IntoIterator<Item = &'p Expr>) -> Made<Type> {
        let mut open = None;
        for value in values {
            match self.type_of(value) {
                Some(ty) if !is_open(&ty) => return Ok(ty),
                Some(ty) if !is_unknown(&ty) => match &open {
                    Some(own) if is_float_literal(own) => {}
                    _ => open = Some(ty),
                },
                _ => {}
            }
        }
        open.map(|ty| closed(&ty)).ok_or_else(|| {
            let shown = crate::format::format_expr(expr);
            format!("`{shown}`, which does not say its type here")
        })
    }

    /// The type an expression's place gives it, if it is known.
    fn wanted(&self, expr: &Expr) -> Option<Type> {
        let ty = self.types.wanted.get(&address(expr))?;
        self.ty(ty).ok().filter(|ty| !is_open(ty))
    }

    // ---- Statements

    /// Generate a block's statements. Gives whether it never gets to its end.
    fn body(&mut self, body: &'p [Stmt], repeats: Option<usize>) -> bool {
        self.f.rest.push(Rest {
            after: body,
            repeats,
        });
        let mut ended = false;
        for (index, stmt) in body.iter().enumerate() {
            let level = self.f.rest.last_mut().expect("just pushed");
            level.after = &body[index + 1..];
            let outer = self.f.now.replace(stmt);
            let depth = self.f.scopes.len();
            let watched = self.f.watched.len();
            match self.stmt(stmt) {
                Ok(ends) => ended = ends,
                Err(error) => {
                    // Go on, to say everything that is missing at once.
                    self.f.watched.truncate(watched);
                    let place = self.f.name.clone();
                    self.report(&place, error);
                    self.f.scopes.truncate(depth);
                    self.bind_anyway(stmt);
                }
            }
            self.f.now = outer;
            if ended {
                break;
            }
        }
        self.f.rest.pop();
        ended
    }

    /// After a `let` that could not be generated, its variable, so that what
    /// reads it is not reported too.
    fn bind_anyway(&mut self, stmt: &'p Stmt) {
        if let Stmt::Let { name, ty, expr } = stmt {
            let ty = match ty {
                Some(ty) => self.ty(ty).ok(),
                None => self.found(expr),
            };
            if let Some(ty) = ty {
                self.bind(name, "missing".to_string(), ty, false);
            }
        }
    }

    /// A block in braces of its own.
    fn block(&mut self, body: &'p [Stmt]) -> bool {
        self.open(false);
        let ended = self.body(body, None);
        self.close(!ended);
        ended
    }

    fn stmt(&mut self, stmt: &'p Stmt) -> Made<bool> {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                let ty = match ty {
                    Some(ty) => Some(self.ty(ty)?).filter(|ty| !is_open(ty)),
                    None => None,
                };
                self.open(false);
                let val = self.expr(expr, ty.as_ref())?;
                let ty = val.ty.clone();
                let code = self.take(val)?;
                let c = self.shapes.c(&ty)?;
                let variable = self.variable_name(name);
                self.line(format!("{c} {variable} = {code};"));
                self.close(true);
                self.bind(name, variable, ty, true);
                Ok(false)
            }
            Stmt::Assign {
                target,
                expr,
                compound,
            } => {
                self.open(false);
                self.assign(target, expr, *compound)?;
                self.close(true);
                Ok(false)
            }
            Stmt::Expr(expr) => {
                self.open(false);
                let val = self.expr(expr, None)?;
                let code = self.borrow(val)?;
                if !is_simple(&code) && code != "(fgx_void)0" {
                    self.line(format!("(void)({code});"));
                }
                self.close(true);
                Ok(false)
            }
            Stmt::Return(expr) => {
                self.open(false);
                let ret = self.f.ret.0.clone();
                match expr {
                    Some(expr) => {
                        let val = self.expr(expr, Some(&ret))?;
                        self.leave(val)?;
                    }
                    None => {
                        self.let_go(0);
                        self.line("return;");
                    }
                }
                self.close(false);
                Ok(true)
            }
            Stmt::Require(expr) => {
                self.open(false);
                let val = self.expr(expr, Some(&Type::Bool))?;
                let message = c_string(&format!("require failed: {expr:?}"));
                let code = val.code;
                self.line(format!(
                    "if (!{code}) fgx_trap(\"require_failed\", \"%s\", {message});"
                ));
                self.close(true);
                Ok(false)
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let cond = self.test(cond)?;
                self.line(format!("if ({cond}) {{"));
                let then_ended = self.block(then_body);
                let mut else_ended = false;
                if !else_body.is_empty() {
                    self.line("} else {");
                    else_ended = self.block(else_body);
                }
                self.line("}");
                Ok(then_ended && else_ended)
            }
            Stmt::While { cond, body } => {
                self.line("for (;;) {");
                self.f.repeated = true;
                let cond = self.test(cond);
                self.f.repeated = false;
                let cond = cond?;
                self.line(format!("if (!{cond}) break;"));
                self.loop_body(body, &[])?;
                self.line("}");
                Ok(false)
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let counter = self.ty(&Type::loop_counter(var_ty.as_ref()))?;
                let c = self.shapes.c(&counter)?;
                self.open(false);
                let bounds = [(start, Some(counter.clone())), (end, Some(counter.clone()))];
                let bounds = self.values(&bounds)?;
                let start = self.temp(&counter, &bounds[0].code)?;
                let end = self.temp(&counter, &bounds[1].code)?;
                self.line(format!(
                    "if ({end} < {start}) fgx_trap(\"invalid_range\", \"loop end %\" PRId64 \" is before start %\" PRId64, (int64_t){end}, (int64_t){start});"
                ));
                let at = self.fresh_name("at");
                self.line(format!("for ({c} {at} = {start}; {at} < {end}; {at}++) {{"));
                let bound = Bound {
                    name: var,
                    code: at,
                    ty: counter,
                };
                self.loop_body(body, &[bound])?;
                self.line("}");
                self.close(true);
                Ok(false)
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                self.open(false);
                self.for_each(key.as_deref(), var, iterable, body)?;
                self.close(true);
                Ok(false)
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.open(false);
                let ended = self.choose(scrutinee, arms)?;
                self.close(!ended);
                Ok(ended)
            }
            Stmt::Break | Stmt::Continue => {
                let depth = (self.f.scopes.iter())
                    .rposition(|scope| scope.is_loop)
                    .ok_or("`break` outside a loop")?;
                self.let_go(depth);
                self.line(match stmt {
                    Stmt::Break => "break;",
                    _ => "continue;",
                });
                Ok(true)
            }
            Stmt::Asm(_) => Err("assembly".to_string()),
        }
    }

    /// Return a value: it is had first, and then everything else let go of.
    fn leave(&mut self, val: Val) -> Made<()> {
        if val.ty == Type::Void {
            self.let_go(0);
            self.line("return;");
            return Ok(());
        }
        let ty = val.ty.clone();
        let code = self.take(val)?;
        let result = self.temp(&ty, &code)?;
        self.let_go(0);
        self.line(format!("return {result};"));
        Ok(())
    }

    /// A condition, with what it needed let go of again.
    fn test(&mut self, cond: &'p Expr) -> Made<String> {
        self.open(false);
        let length = self.f.out.len();
        let val = self.expr(cond, Some(&Type::Bool))?;
        let owns = !self.f.scopes.last().expect("just opened").owned.is_empty();
        let code = match owns || self.f.out.len() > length {
            true => self.temp(&Type::Bool, &val.code)?,
            false => val.code,
        };
        self.close(true);
        Ok(code)
    }

    fn loop_body(&mut self, body: &'p [Stmt], bound: &[Bound<'_>]) -> Made<()> {
        self.open(true);
        let depth = self.f.scopes.len() - 1;
        for item in bound {
            self.bind_read(item, body)?;
        }
        let ended = self.body(body, Some(depth));
        self.close(!ended);
        Ok(())
    }

    /// A variable for something that is there anyway, an element or a payload:
    /// a copy of its own only if the body changes it.
    fn bind_read(&mut self, bound: &Bound<'_>, body: &'p [Stmt]) -> Made<()> {
        let c = self.shapes.c(&bound.ty)?;
        let variable = self.variable_name(bound.name);
        let changed = changes_name(self.program, body, bound.name);
        let code = match changed {
            true => self.shapes.keep(&bound.ty, &bound.code)?,
            false => bound.code.clone(),
        };
        self.line(format!("FGX_UNUSED {c} {variable} = {code};"));
        self.bind(bound.name, variable, bound.ty.clone(), changed);
        Ok(())
    }

    /// A list or a map to walk, or a value to match, that stays as it is
    /// while the body runs: one that is let go of after, or a variable's that
    /// nothing in the body changes or gives away.
    fn watched(&mut self, expr: &'p Expr, bodies: &[&'p [Stmt]]) -> Made<Val> {
        let val = self.expr(expr, None)?;
        let root = root_of(expr);
        let safe = match &val.own {
            Own::Temp => true,
            Own::Fresh => false,
            Own::Borrowed | Own::Var(_) => root.is_none_or(|root| {
                let changed = |body: &&[Stmt]| changes_name(self.program, body, root);
                self.local(root).is_some() && !bodies.iter().any(changed)
            }),
        };
        let val = if safe { val } else { self.settle(val, true)? };
        self.f.watched.push(root.unwrap_or_default().to_string());
        let code = match is_simple(&val.code) {
            true => val.code,
            false => self.temp(&val.ty, &val.code)?,
        };
        Ok(Val::read(code, val.ty))
    }

    fn for_each(
        &mut self,
        key: Option<&'p str>,
        var: &'p str,
        iterable: &'p Expr,
        body: &'p [Stmt],
    ) -> Made<()> {
        let walked = self.watched(iterable, &[body])?;
        let shape = self.shapes.shape(&walked.ty)?;
        let (list, name) = (walked.code, shape.name);
        let at = self.fresh_name("at");
        let mut bound = Vec::new();
        match shape.kind {
            Kind::List(item) => {
                self.line(format!(
                    "for (uint64_t {at} = 0; {at} < len_{name}({list}); {at}++) {{"
                ));
                if let Some(key) = key {
                    bound.push(Bound {
                        name: key,
                        code: at.clone(),
                        ty: number("usize"),
                    });
                }
                bound.push(Bound {
                    name: var,
                    code: format!("{list}->at[{at}]"),
                    ty: item,
                });
            }
            Kind::Map(from, to) => {
                self.line(format!(
                    "for (uint64_t {at} = 0; {at} < len_{name}({list}); {at}++) {{"
                ));
                bound.push(Bound {
                    name: key.ok_or("a map walked by one name")?,
                    code: format!("{list}->at[{at}].key"),
                    ty: from,
                });
                bound.push(Bound {
                    name: var,
                    code: format!("{list}->at[{at}].value"),
                    ty: to,
                });
            }
            _ => return Err(format!("walking a {}", walked.ty.to_human())),
        }
        self.loop_body(body, &bound)?;
        self.f.watched.pop();
        self.line("}");
        Ok(())
    }

    fn choose(&mut self, scrutinee: &'p Expr, arms: &'p [crate::ast::MatchArm]) -> Made<bool> {
        let bodies = arms.iter().map(|arm| arm.body.as_slice());
        let chosen = self.watched(scrutinee, &bodies.collect::<Vec<_>>())?;
        let value = chosen.code;
        let mut all_end = true;
        let mut covered = false;
        for (index, arm) in arms.iter().enumerate() {
            let otherwise = if index > 0 { "} else " } else { "" };
            let mut bound = None;
            match &arm.pattern {
                Pattern::Wildcard => {
                    covered = true;
                    self.line(format!("{otherwise}{{"));
                }
                Pattern::Literal(literal) => {
                    let wanted = self.expr(literal, Some(&chosen.ty))?;
                    let test = match &chosen.ty {
                        ty if is_text(ty) => format!("eq_str({value}, {})", wanted.code),
                        Type::Bool => format!("{value} == {}", wanted.code),
                        ty if ty.is_integer() => format!("{value} == {}", wanted.code),
                        ty => return Err(format!("a pattern for a {}", ty.to_human())),
                    };
                    self.line(format!("{otherwise}if ({test}) {{"));
                }
                Pattern::Variant { path, binding } => {
                    let (at, variant) = self.variant(&chosen.ty, path)?;
                    self.line(format!("{otherwise}if ({value}.tag == {at}) {{"));
                    if let (Some(name), Some(ty)) = (binding, variant.held) {
                        let arrow = if variant.boxed { "->it" } else { "" };
                        bound = Some(Bound {
                            name,
                            code: format!("{value}.u.at{at}{arrow}"),
                            ty,
                        });
                    }
                }
            }
            self.open(false);
            if let Some(bound) = bound {
                self.bind_read(&bound, &arm.body)?;
            }
            let ended = self.body(&arm.body, None);
            self.close(!ended);
            all_end &= ended;
            if covered {
                break;
            }
        }
        if !covered {
            // The checker proves this is not reached.
            self.line("} else {");
            self.line("fgx_trap(\"non_exhaustive_match\", \"no match arm covered the value\");");
        }
        self.line("}");
        self.f.watched.pop();
        Ok(all_end)
    }

    /// The variant a path names in a type, and its number.
    fn variant(&mut self, ty: &Type, path: &str) -> Made<(usize, shapes::Variant)> {
        let name = path.rsplit("::").next().unwrap_or(path);
        let Kind::Union(variants) = self.shapes.shape(ty)?.kind else {
            return Err(format!("the variant {path} of a {}", ty.to_human()));
        };
        let found = variants.into_iter().enumerate();
        found
            .into_iter()
            .find(|(_, variant)| variant.name == name)
            .ok_or_else(|| format!("the variant {path} of a {}", ty.to_human()))
    }

    // ---- Places

    /// Where a place expression is, its indices evaluated in order.
    fn place(&mut self, expr: &'p Expr) -> Made<Place> {
        match expr {
            Expr::Var(name) => {
                let var = self.local(name).ok_or("changing what is not a variable")?;
                Ok(Place {
                    root: var.code.clone(),
                    ty: var.ty.clone(),
                    steps: Vec::new(),
                })
            }
            Expr::Field { base, field } => {
                let mut place = self.place(base)?;
                let (name, ty) = self.field(&place.ty, field)?;
                place.steps.push(Step::Field(name));
                place.ty = ty;
                Ok(place)
            }
            Expr::Index { base, index } => {
                let mut place = self.place(base)?;
                let ty = place.ty.clone();
                let Kind::List(item) = self.shapes.shape(&ty)?.kind else {
                    return Err(format!("changing an element of a {}", ty.to_human()));
                };
                let index = self.expr(index, Some(&number("usize")))?;
                let index = self.hold(index)?;
                let text = crate::format::format_expr(base);
                place.steps.push(Step::Index(index, ty, text));
                place.ty = item;
                Ok(place)
            }
            _ => Err("changing what is not a variable, a field, or an element".to_string()),
        }
    }

    /// A C pointer to a place, with nobody else sharing what is on the way.
    fn pointer(&mut self, place: &Place) -> Made<String> {
        let mut code = format!("&{}", place.root);
        for step in &place.steps {
            code = match step {
                Step::Field(name) => format!("&({code})->{name}"),
                Step::Index(index, list, text) => {
                    let list = self.shapes.tag(list)?;
                    format!("change_{list}({code}, {index}, {})", c_string(text))
                }
            };
        }
        if place.steps.is_empty() {
            return Ok(code);
        }
        let c = self.shapes.c(&place.ty)?;
        let name = self.fresh_name("p");
        self.line(format!("{c} *{name} = {code};"));
        Ok(name)
    }

    /// Put an owned value where another was.
    fn store(&mut self, to: &str, ty: &Type, code: &str) -> Made<()> {
        if self.shapes.is_counted(ty)? {
            let old = self.temp(ty, to)?;
            self.line(format!("{to} = {code};"));
            let tag = self.shapes.tag(ty)?;
            self.line(format!("drop_{tag}({old});"));
        } else {
            self.line(format!("{to} = {code};"));
        }
        Ok(())
    }

    fn assign(&mut self, target: &'p Expr, expr: &'p Expr, compound: bool) -> Made<()> {
        // `name += more`: the text grows where it is, unless what is added
        // changes it on the way.
        if let Expr::Binary { op, left, right } = expr {
            let own = matches!((target, left.as_ref()), (Expr::Var(a), Expr::Var(b)) if a == b);
            let grows = op == "+" && (own || compound) && !self.changes(right);
            if grows && self.type_of(target).is_some_and(|ty| is_text(&ty)) {
                let place = self.place(target)?;
                let to = self.pointer(&place)?;
                let more = self.expr(right, Some(&text()))?;
                let more = self.borrow(more)?;
                self.line(format!("fgx_append({to}, {more});"));
                return Ok(());
            }
            // `target op= value`: the target is found once, read, and then
            // stored into.
            if compound && !matches!(target, Expr::Var(_)) {
                let place = self.place(target)?;
                let to = self.pointer(&place)?;
                let mut now = Val::read(format!("(*{to})"), place.ty.clone());
                let changes = self.changes(right);
                if !self.quiet(right) {
                    now = self.settle(now, changes)?;
                }
                let shift = matches!(op.as_str(), "<<" | ">>");
                let amount = self.type_of(right).filter(|_| shift);
                let amount = amount.map(|ty| closed(&ty));
                let right = self.expr(right, Some(amount.as_ref().unwrap_or(&place.ty)))?;
                let val = self.binary(op, now, right)?;
                let code = self.take(val)?;
                let code = self.temp(&place.ty, &code)?;
                let to = if changes { self.pointer(&place)? } else { to };
                return self.store(&format!("(*{to})"), &place.ty, &code);
            }
        }
        let ty = match target {
            Expr::Var(name) => self.local(name).map(|var| var.ty.clone()),
            _ => self.type_of(target),
        };
        let ty = ty.ok_or("assigning to a place of unknown type")?;
        let val = self.expr(expr, Some(&ty))?;
        let code = self.take(val)?;
        if let Expr::Var(name) = target {
            let to = self.local(name).expect("found above").code.clone();
            return self.store(&to, &ty, &code);
        }
        let code = self.temp(&ty, &code)?;
        let place = self.place(target)?;
        let to = self.pointer(&place)?;
        self.store(&format!("(*{to})"), &ty, &code)
    }

    // ---- Expressions

    /// Several operands, evaluated left to right.
    fn values(&mut self, items: &[(&'p Expr, Option<Type>)]) -> Made<Vec<Val>> {
        let mut vals = Vec::with_capacity(items.len());
        for (index, (expr, ty)) in items.iter().enumerate() {
            let mut val = self.expr(expr, ty.as_ref())?;
            let later = &items[index + 1..];
            let changes = later.iter().any(|(expr, _)| self.changes(expr));
            let runs = later.iter().any(|(expr, _)| !self.quiet(expr));
            if !is_literal(expr) && (changes || (runs && !self.quiet(expr))) {
                val = self.settle(val, changes)?;
            }
            vals.push(val);
        }
        Ok(vals)
    }

    /// Whether evaluating an expression only reads: it runs nothing and cannot
    /// stop the program.
    fn quiet(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::String(_) => true,
            Expr::Var(name) => match self.program.find_const(name) {
                Some(decl) if self.local(name).is_none() => is_literal(&decl.expr),
                _ => true,
            },
            Expr::Field { base, .. } => self.quiet(base),
            Expr::Unary { op, expr } => op == "!" && self.quiet(expr),
            _ => false,
        }
    }

    /// Whether evaluating an expression may change a variable.
    fn changes(&self, expr: &Expr) -> bool {
        let mut found = false;
        each_change(self.program, expr, &mut |_| found = true);
        found
    }

    fn expr(&mut self, expr: &'p Expr, want: Option<&Type>) -> Made<Val> {
        let want = want.cloned().or_else(|| self.wanted(expr));
        let val = self.expr_as(expr, want.as_ref())?;
        match want {
            // A mistake of this generator's, said instead of built.
            Some(want) if want != val.ty => Err(format!(
                "`{}`, a {} where a {} goes",
                crate::format::format_expr(expr),
                val.ty.to_human(),
                want.to_human()
            )),
            _ => Ok(val),
        }
    }

    fn expr_as(&mut self, expr: &'p Expr, want: Option<&Type>) -> Made<Val> {
        match expr {
            Expr::Int(value) => Ok(match want {
                Some(ty) if ty.is_float() => Val::read(c_float(*value as f64), ty.clone()),
                Some(ty) if ty.is_integer() => Val::read(c_integer(*value), ty.clone()),
                _ => Val::read(c_integer(*value), number("i64")),
            }),
            Expr::Float(value) => Ok(Val::read(c_float(*value), number("f64"))),
            Expr::Bool(value) => Ok(Val::read(value.to_string(), Type::Bool)),
            Expr::String(value) => Ok(Val::read(text_literal(value), text())),
            Expr::Var(name) => self.variable(name, want),
            Expr::TraitConst {
                trait_name,
                name,
                for_type,
            } => self.trait_const(trait_name, name, for_type),
            Expr::Unary { op, expr: inner } => {
                if op == "!" {
                    let val = self.expr(inner, Some(&Type::Bool))?;
                    return Ok(Val::read(format!("(!{})", val.code), Type::Bool));
                }
                if let Expr::Int(value) = inner.as_ref() {
                    let ty = want.cloned().unwrap_or_else(|| number("i64"));
                    let code = match ty.is_float() {
                        true => c_float(-(*value as f64)),
                        false => c_integer(value.wrapping_neg()),
                    };
                    return Ok(Val::read(code, ty));
                }
                let val = self.expr(inner, want)?;
                let code = match val.ty.is_float() {
                    true => format!("(-{})", val.code),
                    false => format!("fgx_sub_{}(0, {})", self.shapes.tag(&val.ty)?, val.code),
                };
                Ok(Val::read(code, val.ty))
            }
            Expr::Binary { op, left, right } => self.binary_expr(op, left, right, want),
            Expr::Conditional {
                cond,
                then_value,
                else_value,
            } => {
                let ty = match want {
                    Some(ty) => ty.clone(),
                    None => self.agreed(expr, [then_value.as_ref(), else_value.as_ref()])?,
                };
                let test = self.test(cond)?;
                let result = self.fresh_name("t");
                let c = self.shapes.c(&ty)?;
                self.line(format!("{c} {result};"));
                for (index, value) in [then_value, else_value].into_iter().enumerate() {
                    self.line(match index {
                        0 => format!("if ({test}) {{"),
                        _ => "} else {".to_string(),
                    });
                    self.open(false);
                    let val = self.expr(value, Some(&ty))?;
                    let code = self.take(val)?;
                    self.line(format!("{result} = {code};"));
                    self.close(true);
                }
                self.line("}");
                self.owns(&result, &ty)?;
                let own = match self.shapes.is_counted(&ty)? {
                    true => Own::Temp,
                    false => Own::Borrowed,
                };
                Ok(Val {
                    code: result,
                    ty,
                    own,
                })
            }
            Expr::Array(items) => self.list(expr, items, want),
            Expr::FormatString {
                texts,
                values,
                specs,
            } => self.format_string(texts, values, specs),
            Expr::Call {
                name, args, method, ..
            } => self.call(expr, name, args, *method, want),
            Expr::Cast { ty, expr } => {
                let ty = self.ty(ty)?;
                self.convert(&ty, expr)
            }
            Expr::Field { base, field } => {
                let base = self.expr(base, None)?;
                let ty = base.ty.clone();
                let from_variable = matches!(base.own, Own::Var(_));
                let code = self.borrow(base)?;
                if field == "len" {
                    let length = match is_text(&ty) {
                        true => Some(format!("(uint64_t){code}.len")),
                        false => match self.shapes.shape(&ty)? {
                            shape if matches!(shape.kind, Kind::List(_) | Kind::Map(..)) => {
                                Some(format!("len_{}({code})", shape.name))
                            }
                            _ => None,
                        },
                    };
                    if let Some(length) = length {
                        return Ok(Val::read(length, number("usize")));
                    }
                }
                let (name, field_ty) = self.field(&ty, field)?;
                let code = match is_simple(&code) || from_variable {
                    true => format!("{code}.{name}"),
                    false => format!("({code}).{name}"),
                };
                Ok(Val::read(code, field_ty))
            }
            Expr::Index { base, index } => {
                let vals = self.values(&[
                    (base.as_ref(), None),
                    (index.as_ref(), Some(number("usize"))),
                ])?;
                let [list, index] = two(vals);
                let Kind::List(item) = self.shapes.shape(&list.ty)?.kind else {
                    return Err(format!("an element of a {}", list.ty.to_human()));
                };
                let tag = self.shapes.tag(&list.ty)?;
                let list = self.borrow(list)?;
                Ok(Val::read(
                    format!("(*at_{tag}({list}, {}))", index.code),
                    item,
                ))
            }
            Expr::SliceRange { base, start, end } => {
                let bound = Some(number("usize"));
                let vals = self.values(&[
                    (base.as_ref(), None),
                    (start.as_ref(), bound.clone()),
                    (end.as_ref(), bound),
                ])?;
                let ty = vals[0].ty.clone();
                if !matches!(self.shapes.shape(&ty)?.kind, Kind::List(_)) {
                    return Err(format!("a part of a {}", ty.to_human()));
                }
                let tag = self.shapes.tag(&ty)?;
                let [list, start, end] = three(vals);
                let list = self.borrow(list)?;
                let code = format!("part_{tag}({list}, {}, {})", start.code, end.code);
                Ok(Val::fresh(code, ty))
            }
            Expr::Try(operand) => self.or_return(operand),
            Expr::Lambda { params, body } => self.closure(params, body, want),
        }
    }

    fn variable(&mut self, name: &'p str, want: Option<&Type>) -> Made<Val> {
        if let Some(var) = self.local(name) {
            let own = match var.owned {
                true => Own::Var(name.to_string()),
                false => Own::Borrowed,
            };
            return Ok(Val {
                code: var.code.clone(),
                ty: var.ty.clone(),
                own,
            });
        }
        if let Some((owner, _)) = name.split_once("::") {
            let ty = plain(&Type::Named(owner.to_string()));
            return self.make_variant(&ty, name, None);
        }
        if let Some(decl) = self.program.find_const(name) {
            let ty = self.ty(&decl.ty)?;
            return self.expr(&decl.expr, Some(&ty));
        }
        self.function_value(name, want)
    }

    fn field(&mut self, ty: &Type, field: &str) -> Made<(String, Type)> {
        let Kind::Record(fields) = self.shapes.shape(ty)?.kind else {
            return Err(format!("the field .{field} of a {}", ty.to_human()));
        };
        fields
            .into_iter()
            .find(|(_, own, _)| own == field)
            .map(|(name, _, ty)| (name, ty))
            .ok_or_else(|| format!("the field .{field} of a {}", ty.to_human()))
    }

    /// A value of an enum, an `Option`, or a `Result`.
    fn make_variant(&mut self, ty: &Type, path: &str, held: Option<Val>) -> Made<Val> {
        let (at, variant) = self.variant(ty, path)?;
        let c = self.shapes.c(ty)?;
        let code = match (held, &variant.held) {
            (Some(val), Some(held)) => {
                let tag = self.shapes.tag(held)?;
                let held = self.take(val)?;
                let held = match variant.boxed {
                    true => format!("hold_{tag}({held})"),
                    false => held,
                };
                format!("({c}){{.tag = {at}, .u.at{at} = {held}}}")
            }
            _ => format!("({c}){{.tag = {at}}}"),
        };
        Ok(Val::fresh(code, ty.clone()))
    }

    fn list(&mut self, expr: &'p Expr, items: &'p [Expr], want: Option<&Type>) -> Made<Val> {
        let ty = match want {
            Some(ty) => ty.clone(),
            None => match self.found(expr).filter(|ty| !is_unknown(ty)) {
                Some(ty) => closed(&ty),
                None => list_of(self.agreed(expr, items)?),
            },
        };
        let Kind::List(item) = self.shapes.shape(&ty)?.kind else {
            return Err(format!("a list where a {} goes", ty.to_human()));
        };
        if items.is_empty() {
            return Ok(Val::read("NULL", ty));
        }
        let tag = self.shapes.tag(&ty)?;
        let list = self.made(&format!("new_{tag}({})", items.len()), &ty)?;
        for value in items {
            let val = self.expr(value, Some(&item))?;
            let code = self.take(val)?;
            self.line(format!("{0}->at[{0}->len++] = {code};", list.code));
        }
        Ok(list)
    }

    fn format_string(
        &mut self,
        texts: &'p [String],
        values: &'p [Expr],
        specs: &'p [String],
    ) -> Made<Val> {
        let out = self.fresh_name("b");
        self.line(format!("fgx_buffer {out} = {{0}};"));
        for (index, piece) in texts.iter().enumerate() {
            if !piece.is_empty() {
                let length = piece.len();
                self.line(format!("fgx_put(&{out}, {}, {length});", c_string(piece)));
            }
            if let Some(value) = values.get(index) {
                let val = self.expr(value, None)?;
                let spec = specs.get(index).filter(|spec| !spec.is_empty());
                self.put(&out, val, spec.map(String::as_str))?;
            }
        }
        self.made(&format!("fgx_finish(&{out})"), &text())
    }

    /// Add a value to a buffer as a format string shows it.
    fn put(&mut self, out: &str, val: Val, spec: Option<&str>) -> Made<()> {
        let spec = match spec {
            Some(spec) => Some(crate::format_spec::FormatSpec::parse(spec)?),
            None => None,
        };
        let ty = val.ty.clone();
        let code = self.borrow(val)?;
        let kind = spec.as_ref().and_then(|spec| spec.kind);
        let precision = spec.as_ref().and_then(|spec| spec.precision);
        let put = match &ty {
            ty if is_text(ty) => format!("fgx_put_text(&{out}, {code});"),
            Type::Bool => format!("fgx_put_bool(&{out}, {code});"),
            ty if ty.is_float() => match (kind, precision) {
                (Some('e'), precision) => {
                    let digits = precision.map_or(-1, |digits| digits as i64);
                    format!("fgx_put_laid(&{out}, {code}, {digits}, true);")
                }
                (_, Some(digits)) => format!("fgx_put_laid(&{out}, {code}, {digits}, false);"),
                _ => format!("fgx_put_float(&{out}, {code});"),
            },
            ty if ty.is_integer() => match kind {
                Some(kind @ ('x' | 'X' | 'b' | 'o')) => {
                    format!("fgx_put_based(&{out}, {code}, '{kind}');")
                }
                _ => format!("fgx_put_int(&{out}, {code});"),
            },
            ty => return Err(format!("showing a {}", ty.to_human())),
        };
        let Some(spec) = spec else {
            self.line(put);
            return Ok(());
        };
        let from = self.fresh_name("n");
        self.line(format!("size_t {from} = {out}.len;"));
        self.line(put);
        let fill = c_string(&spec.fill.unwrap_or(' ').to_string());
        let align = spec
            .align
            .map_or("0".to_string(), |align| format!("'{align}'"));
        self.line(format!(
            "fgx_lay_out(&{out}, {from}, {}, {fill}, {align}, {}, {});",
            ty.is_numeric(),
            spec.zero,
            spec.width
        ));
        Ok(())
    }

    fn binary_expr(
        &mut self,
        op: &'p str,
        left: &'p Expr,
        right: &'p Expr,
        want: Option<&Type>,
    ) -> Made<Val> {
        if matches!(op, "&&" | "||") {
            return self.either(op, left, right);
        }
        let shift = matches!(op, "<<" | ">>");
        let (from_left, from_right) = (self.type_of(left), self.type_of(right));
        let open = |ty: &Option<Type>| ty.as_ref().is_none_or(is_open);
        let arithmetic = !matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=");
        let operands = if !open(&from_left) {
            from_left.clone()
        } else if !shift && !open(&from_right) {
            from_right.clone()
        } else if arithmetic && want.is_some() {
            want.cloned()
        } else {
            let float = [&from_left, &from_right]
                .into_iter()
                .flatten()
                .find(|ty| !shift && is_float_literal(ty));
            float.or(from_left.as_ref()).map(closed)
        };
        let amount = from_right.filter(|_| shift).map(|ty| closed(&ty));
        let vals = self.values(&[
            (left, operands.clone()),
            (right, if shift { amount } else { operands }),
        ])?;
        let [left, right] = two(vals);
        self.binary(op, left, right)
    }

    /// `&&` and `||`: the right side only when the left does not decide.
    fn either(&mut self, op: &str, left: &'p Expr, right: &'p Expr) -> Made<Val> {
        let left = self.expr(left, Some(&Type::Bool))?;
        // The right side on its own first, to see whether it needs anything.
        let before = std::mem::take(&mut self.f.out);
        self.open(false);
        let val = self.expr(right, Some(&Type::Bool));
        let inner = std::mem::take(&mut self.f.out);
        self.f.out = before;
        let val = val?;
        let owns = !self.f.scopes.last().expect("just opened").owned.is_empty();
        if inner.is_empty() && !owns {
            self.close(false);
            let code = format!("({} {op} {})", left.code, val.code);
            return Ok(Val::read(code, Type::Bool));
        }
        let result = self.temp(&Type::Bool, &left.code)?;
        let test = if op == "&&" { "" } else { "!" };
        self.line(format!("if ({test}{result}) {{"));
        self.f.out.push_str(&inner);
        self.line(format!("{result} = {};", val.code));
        self.close(true);
        self.line("}");
        Ok(Val::read(result, Type::Bool))
    }

    fn binary(&mut self, op: &str, left: Val, right: Val) -> Made<Val> {
        let ty = left.ty.clone();
        let compares = matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=");
        if ty.is_integer() {
            if compares {
                let code = format!("({} {op} {})", left.code, right.code);
                return Ok(Val::read(code, Type::Bool));
            }
            let tag = self.shapes.tag(&ty)?;
            let c = self.shapes.c(&ty)?;
            let (a, b) = (left.code, right.code);
            let named = match op {
                "+" => "add",
                "-" => "sub",
                "*" => "mul",
                "/" => "div",
                "%" => "rem",
                "<<" => "shl",
                ">>" => "shr",
                "&" | "|" | "^" => return Ok(Val::read(format!("(({c})({a} {op} {b}))"), ty)),
                _ => return Err(format!("the operator `{op}`")),
            };
            return Ok(Val::read(format!("fgx_{named}_{tag}({a}, {b})"), ty));
        }
        if ty.is_float() {
            let (a, b) = (left.code, right.code);
            return Ok(match op {
                _ if compares => Val::read(format!("(fgx_order({a}, {b}) {op} 0)"), Type::Bool),
                "+" | "-" | "*" => Val::read(format!("({a} {op} {b})"), ty),
                "/" => Val::read(format!("fgx_fdiv({a}, {b})"), ty),
                _ => return Err(format!("the operator `{op}` on floats")),
            });
        }
        if compares {
            let (what, test) = match op {
                "==" => (Op::Eq, ""),
                "!=" => (Op::Eq, "!"),
                _ => (Op::Order, ""),
            };
            let name = self.shapes.op(what, &ty)?;
            let (a, b) = (self.borrow(left)?, self.borrow(right)?);
            let code = match what {
                Op::Eq => format!("({test}{name}({a}, {b}))"),
                _ => format!("({name}({a}, {b}) {op} 0)"),
            };
            return Ok(Val::read(code, Type::Bool));
        }
        if op == "+" && is_text(&ty) {
            let (a, b) = (self.borrow(left)?, self.borrow(right)?);
            return Ok(Val::fresh(format!("fgx_join({a}, {b})"), ty));
        }
        Err(format!("the operator `{op}` on a {}", ty.to_human()))
    }

    /// `u8(n)`: the number at another type, which must hold it.
    fn convert(&mut self, to: &Type, expr: &'p Expr) -> Made<Val> {
        let from = self.type_of(expr).map(|ty| closed(&ty));
        let val = self.expr(expr, from.as_ref())?;
        if val.ty == *to {
            return Ok(val);
        }
        let numbers = val.ty.is_numeric() && to.is_numeric();
        if !numbers {
            return Err(format!(
                "converting a {} to {}",
                val.ty.to_human(),
                to.to_human()
            ));
        }
        if to.is_float() {
            return Ok(Val::read(format!("((double){})", val.code), to.clone()));
        }
        let tag = self.shapes.tag(to)?;
        let how = if val.ty.is_float() { "float_to" } else { "to" };
        Ok(Val::read(
            format!("fgx_{how}_{tag}({})", val.code),
            to.clone(),
        ))
    }

    /// `operand?`: what it holds, or an early return of the `None` or `Err`.
    fn or_return(&mut self, operand: &'p Expr) -> Made<Val> {
        let val = self.expr(operand, None)?;
        let ty = val.ty.clone();
        let Type::Generic { name, args } = &ty else {
            return Err(format!("`?` on a {}", ty.to_human()));
        };
        let value = self.hold(val)?;
        let ret = self.f.ret.0.clone();
        let (good, bad) = if name == "Option" { (1, 0) } else { (0, 1) };
        self.line(format!("if ({value}.tag == {bad}) {{"));
        let early = match name.as_str() {
            "Option" => self.make_variant(&ret, "None", None)?,
            _ => {
                let error = args.get(1).cloned().unwrap_or(Type::Void);
                let held = Val::read(format!("{value}.u.at{bad}"), error);
                self.make_variant(&ret, "Err", Some(held))?
            }
        };
        self.leave(early)?;
        self.line("}");
        let held = args.first().cloned().unwrap_or(Type::Void);
        Ok(Val::read(format!("{value}.u.at{good}"), held))
    }
}

/// Something a loop or an arm binds: a name for code that reads it.
struct Bound<'a> {
    name: &'a str,
    code: String,
    ty: Type,
}

/// The program's functions take what is lent without letting go of it.
fn is_lent(param: &crate::ast::Param) -> bool {
    param.lent == Lent::Read || matches!(param.ty, Type::Slice { mutable: false, .. })
}

/// Whether a parameter is a place in the caller, which the call may change.
fn is_changed_param(param: &crate::ast::Param) -> bool {
    param.lent == Lent::Change || param.ty.is_mutable_slice()
}

fn two(vals: Vec<Val>) -> [Val; 2] {
    vals.try_into().expect("two were asked for")
}

fn three(vals: Vec<Val>) -> [Val; 3] {
    vals.try_into().expect("three were asked for")
}

/// A name as part of a C identifier.
fn c_name(name: &str) -> String {
    let plain = |ch: char| if ch.is_ascii_alphanumeric() { ch } else { '_' };
    name.chars().map(plain).collect()
}

/// A name nobody has yet, close to the one wanted.
fn unique(taken: &mut BTreeSet<String>, wanted: &str) -> String {
    let name = std::iter::once(wanted.to_string())
        .chain((2..).map(|number| format!("{wanted}_{number}")))
        .find(|name| !taken.contains(name))
        .expect("the numbers do not end");
    taken.insert(name.clone());
    name
}

/// Whether code is a name, a member of one, or a constant: it can stand in the
/// output more than once, and costs nothing each time.
fn is_simple(code: &str) -> bool {
    let code = code
        .strip_prefix("(*")
        .and_then(|code| code.strip_suffix(')'))
        .unwrap_or(code);
    let name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.');
    if code == "NULL" {
        return false;
    }
    code.chars().all(name) || code.replace("->", ".").chars().all(name)
}

fn is_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::String(_) => true,
        Expr::Unary { op, expr } => op == "-" && is_literal(expr),
        _ => false,
    }
}

/// Whether a type is not settled: an untyped literal's, or unknown, somewhere
/// in it.
fn is_open(ty: &Type) -> bool {
    match ty {
        Type::Primitive(name) => name.starts_with('$'),
        Type::Generic { args, .. } => args.iter().any(is_open),
        Type::Unknown => true,
        _ => false,
    }
}

/// Whether a type is unknown somewhere in it.
fn is_unknown(ty: &Type) -> bool {
    match ty {
        Type::Generic { args, .. } => args.iter().any(is_unknown),
        ty => *ty == Type::Unknown,
    }
}

fn is_float_literal(ty: &Type) -> bool {
    matches!(ty, Type::Primitive(name) if name == "$float")
}

/// A type with every untyped literal in it what it is by itself: an `i64` or
/// an `f64`.
fn closed(ty: &Type) -> Type {
    match ty {
        Type::Primitive(name) if name == "$int" => number("i64"),
        Type::Primitive(name) if name == "$float" => number("f64"),
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args.iter().map(closed).collect(),
        },
        _ => ty.clone(),
    }
}

fn c_integer(value: i64) -> String {
    match value {
        i64::MIN => "INT64_MIN".to_string(),
        -2147483647..=-1 => format!("({value})"),
        0..=2147483647 => value.to_string(),
        _ => format!("INT64_C({value})"),
    }
}

fn c_float(value: f64) -> String {
    let code = format!("{value:?}");
    if value < 0.0 {
        format!("({code})")
    } else {
        code
    }
}

fn text_literal(value: &str) -> String {
    format!("FGX_TEXT({})", c_string(value))
}

/// The variable a place expression is in.
fn root_of(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Var(name) => Some(name),
        Expr::Field { base, .. } | Expr::Index { base, .. } => root_of(base),
        _ => None,
    }
}

/// Tell `seen` the variable of each place an expression may change: the first
/// argument of a built-in that changes it, and what is lent to be changed.
fn each_change<'e>(program: &Program, expr: &'e Expr, seen: &mut dyn FnMut(Option<&'e str>)) {
    if let Expr::Call {
        name, args, method, ..
    } = expr
    {
        let mutates = |name: &str| {
            matches!(name, "push" | "pop" | "map_set")
                || crate::builtins::lookup(name).is_some_and(|builtin| builtin.mutates)
        };
        let own = program.find_function(name);
        if let Some(function) = own {
            for (param, arg) in function.params.iter().zip(args) {
                if is_changed_param(param) {
                    seen(root_of(arg));
                }
            }
        }
        let by_type = || {
            let methods = crate::typecheck::builtin_methods(name);
            methods.into_iter().flatten().any(|name| mutates(&name))
        };
        if own.is_none() && (mutates(name) || (*method && by_type())) {
            seen(args.first().and_then(root_of));
        }
    }
    each_part(expr, &mut |part| each_change(program, part, seen));
}

/// Whether statements may change a variable: assign to it or into it, or hand
/// it to something that does.
fn changes_name(program: &Program, body: &[Stmt], name: &str) -> bool {
    let mut found = false;
    for stmt in body {
        if let Stmt::Assign { target, .. } = stmt {
            found |= root_of(target) == Some(name);
        }
        each_expr(stmt, &mut |expr| {
            each_change(program, expr, &mut |root| found |= root == Some(name));
        });
        each_block(stmt, &mut |inner| {
            found = found || changes_name(program, inner, name);
        });
    }
    found
}

/// How often a statement names a variable, what is in it included.
fn mentions_in_stmt(stmt: &Stmt, name: &str, count: &mut usize) {
    each_expr(stmt, &mut |expr| mentions(expr, name, count));
    each_block(stmt, &mut |body| {
        for stmt in body {
            mentions_in_stmt(stmt, name, count);
        }
    });
}

fn mentions(expr: &Expr, name: &str, count: &mut usize) {
    match expr {
        Expr::Var(own) if own == name => *count += 1,
        Expr::Call { name: own, .. } if own == name => *count += 1,
        _ => {}
    }
    each_part(expr, &mut |part| mentions(part, name, count));
}

/// The expressions a statement has of its own, not those of its blocks.
fn each_expr<'e>(stmt: &'e Stmt, visit: &mut dyn FnMut(&'e Expr)) {
    match stmt {
        Stmt::Let { expr, .. } | Stmt::Return(Some(expr)) => visit(expr),
        Stmt::Require(expr) | Stmt::Expr(expr) => visit(expr),
        Stmt::If { cond, .. } | Stmt::While { cond, .. } => visit(cond),
        Stmt::For { start, end, .. } => {
            visit(start);
            visit(end);
        }
        Stmt::ForEach { iterable, .. } => visit(iterable),
        Stmt::Match { scrutinee, .. } => visit(scrutinee),
        Stmt::Assign { target, expr, .. } => {
            visit(target);
            visit(expr);
        }
        Stmt::Return(None) | Stmt::Asm(_) | Stmt::Break | Stmt::Continue => {}
    }
}

fn each_block<'e>(stmt: &'e Stmt, visit: &mut dyn FnMut(&'e [Stmt])) {
    match stmt {
        Stmt::If {
            then_body,
            else_body,
            ..
        } => {
            visit(then_body);
            visit(else_body);
        }
        Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
            visit(body)
        }
        Stmt::Match { arms, .. } => {
            for arm in arms {
                visit(&arm.body);
            }
        }
        _ => {}
    }
}

fn each_part<'e>(expr: &'e Expr, visit: &mut dyn FnMut(&'e Expr)) {
    match expr {
        Expr::Unary { expr, .. }
        | Expr::Cast { expr, .. }
        | Expr::Try(expr)
        | Expr::Field { base: expr, .. }
        | Expr::Lambda { body: expr, .. } => visit(expr),
        Expr::Binary { left, right, .. } => {
            visit(left);
            visit(right);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            visit(cond);
            visit(then_value);
            visit(else_value);
        }
        Expr::Array(items)
        | Expr::FormatString { values: items, .. }
        | Expr::Call { args: items, .. } => items.iter().for_each(visit),
        Expr::Index { base, index } => {
            visit(base);
            visit(index);
        }
        Expr::SliceRange { base, start, end } => {
            visit(base);
            visit(start);
            visit(end);
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Var(_)
        | Expr::TraitConst { .. } => {}
    }
}
