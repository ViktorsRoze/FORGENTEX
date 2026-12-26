//! Opt-in elision: a file may leave out what the compiler can restore, when it
//! says so by name at its top — `@elide(let_types)` in the human view,
//! `ELIDE let_types` in the agent view. See docs/design_charter.md.
//!
//! The language is explicit by default; this is how a file asks to be less
//! explicit, to save tokens, without becoming a different program. Right after
//! parsing, everything an elided file left out is put back, so the checker, the
//! borrow checker, the interpreter, and the backends all see the explicit
//! program, and an elided file and its explicit form have the same canonical
//! AST and the same node hashes. On the way out, the formatter leaves out again
//! exactly what would be put back, so `fgx fmt` keeps a file's declared style
//! and `fgx fmt --explicit` writes everything.
//!
//! `let_types` is the one kind so far: a `let` may leave out its type when its
//! initializer has a concrete one. An untyped literal (`0`, `1.5`) or an empty
//! list has none, so its binding keeps its type, and the checker says so if it
//! is missing.

use std::collections::BTreeMap;

use crate::ast::{Item, Program, Stmt, Type};

/// Each `let`'s place in a program: the function or cell that owns it, and its
/// position among that owner's `let`s in source order. Stable across the
/// copies the checker makes of a notebook's cells, unlike an address.
pub type LetPlace = (String, usize);

/// The type each `let`'s initializer has, by place, as the checker infers it.
pub fn initializer_types(program: &Program) -> BTreeMap<LetPlace, Type> {
    // A notebook's cells are checked as functions with the cells' own ids,
    // so places in that copy are places in the notebook.
    let cells;
    let checked = if crate::notebook::is_notebook(program) {
        cells = crate::notebook::with_cells_as_functions(program);
        &cells
    } else {
        program
    };
    let by_address = crate::typecheck::let_initializer_types(checked);
    let mut types = BTreeMap::new();
    for_each_let(checked, |place, stmt| {
        if let Some(ty) = by_address.get(&(stmt as *const Stmt as usize)) {
            types.insert(place, ty.clone());
        }
    });
    types
}

/// Put back every `let` type the file left out under `let_types` whose
/// initializer has a concrete type. A binding whose type cannot be restored
/// stays as written, for the checker to report.
pub fn restore(program: &mut Program) {
    if !program.elide.let_types || !has_untyped_let(program) {
        return;
    }
    let types = initializer_types(program);
    for_each_let_mut(program, |place, stmt| {
        if let Stmt::Let { ty: ty @ None, .. } = stmt {
            if let Some(found) = types.get(&place).filter(|found| is_concrete(found)) {
                *ty = Some(found.clone());
            }
        }
    });
}

/// The program as a file that declares `let_types` writes it: every `let`
/// type that `restore` would put back exactly is left out.
pub fn elided(program: &Program) -> Program {
    let mut out = program.clone();
    if !program.elide.let_types {
        return out;
    }
    let types = initializer_types(program);
    for_each_let_mut(&mut out, |place, stmt| {
        if let Stmt::Let { ty, .. } = stmt {
            let restorable = matches!(
                (ty.as_ref(), types.get(&place)),
                (Some(written), Some(found)) if written == found && is_concrete(found)
            );
            if restorable {
                *ty = None;
            }
        }
    });
    out
}

/// The program with every elision undone: what `fgx fmt --explicit` writes.
pub fn explicit(program: &Program) -> Program {
    let mut out = program.clone();
    restore(&mut out);
    out.elide = Default::default();
    out
}

/// A type with nothing left to decide: no untyped literal and nothing unknown
/// anywhere inside it.
pub fn is_concrete(ty: &Type) -> bool {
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

fn has_untyped_let(program: &Program) -> bool {
    let mut found = false;
    for_each_let(program, |_, stmt| {
        found |= matches!(stmt, Stmt::Let { ty: None, .. });
    });
    found
}

/// Every `let` in `program`, in source order, with its place.
fn for_each_let(program: &Program, mut visit: impl FnMut(LetPlace, &Stmt)) {
    for item in &program.items {
        if let Some((owner, body)) = owned_body(item) {
            let mut position = 0;
            walk(body, &mut |stmt| {
                if matches!(stmt, Stmt::Let { .. }) && !stmt.is_tuple_part() {
                    visit((owner.to_string(), position), stmt);
                    position += 1;
                }
            });
        }
    }
}

fn for_each_let_mut(program: &mut Program, mut visit: impl FnMut(LetPlace, &mut Stmt)) {
    for item in &mut program.items {
        let owner = crate::ast::item_node_id(item).to_string();
        if let Some(body) = owned_body_mut(item) {
            let mut position = 0;
            walk_mut(body, &mut |stmt| {
                if matches!(stmt, Stmt::Let { .. }) && !stmt.is_tuple_part() {
                    visit((owner.clone(), position), stmt);
                    position += 1;
                }
            });
        }
    }
}

fn owned_body(item: &Item) -> Option<(&str, &[Stmt])> {
    match item {
        Item::Function(function) => Some((&function.id, &function.body)),
        Item::Cell(cell) => match &cell.body {
            crate::ast::CellBody::Code { body, .. } => Some((&cell.id, body)),
            crate::ast::CellBody::Markdown(_) => None,
        },
        _ => None,
    }
}

fn owned_body_mut(item: &mut Item) -> Option<&mut Vec<Stmt>> {
    match item {
        Item::Function(function) => Some(&mut function.body),
        Item::Cell(cell) => match &mut cell.body {
            crate::ast::CellBody::Code { body, .. } => Some(body),
            crate::ast::CellBody::Markdown(_) => None,
        },
        _ => None,
    }
}

/// Statements in source order, each before the statements nested in it.
fn walk(body: &[Stmt], visit: &mut dyn FnMut(&Stmt)) {
    for stmt in body {
        visit(stmt);
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                walk(then_body, visit);
                walk(else_body, visit);
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                walk(body, visit)
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    walk(&arm.body, visit);
                }
            }
            _ => {}
        }
    }
}

fn walk_mut(body: &mut [Stmt], visit: &mut dyn FnMut(&mut Stmt)) {
    for stmt in body {
        visit(stmt);
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                walk_mut(then_body, visit);
                walk_mut(else_body, visit);
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                walk_mut(body, visit)
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    walk_mut(&mut arm.body, visit);
                }
            }
            _ => {}
        }
    }
}
