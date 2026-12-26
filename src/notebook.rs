//! Notebooks: a file's cells, in file order, checked and run as one session.
//!
//! A code cell is checked as though it were a function: its statements are
//! the body, its declared effects are the function's, and every binding an
//! earlier cell's top-level `let` made is a parameter, since that is the
//! session the cell runs in. The function takes the cell's id and a name no
//! program can call, so the checker's diagnostics land on `@cell.<name>` nodes
//! and nothing can reach a cell except running the notebook.
//!
//! One thing this does not see: a value an earlier cell moved is a fresh
//! parameter to a later one, so using it again is not reported. Jupyter does
//! not track that either; the interpreter keeps every binding a cell made.

use std::collections::BTreeSet;

use crate::ast::{CellBody, CellDecl, FunctionDecl, Item, Param, Program, Stmt, Type};
use crate::diag::Diagnostic;

/// Whether the program has any cells, so it is a notebook.
pub fn is_notebook(program: &Program) -> bool {
    program
        .items
        .iter()
        .any(|item| matches!(item, Item::Cell(_)))
}

/// The program with each code cell in place as the function the checker
/// checks it as. Markdown cells stay as they are; they have nothing to check.
pub fn with_cells_as_functions(program: &Program) -> Program {
    let mut session: Vec<Param> = Vec::new();
    let mut items = Vec::with_capacity(program.items.len());
    for item in &program.items {
        let Item::Cell(cell) = item else {
            items.push(item.clone());
            continue;
        };
        let CellBody::Code { effects, body } = &cell.body else {
            items.push(item.clone());
            continue;
        };
        items.push(Item::Function(cell_function(cell, effects, body, &session)));
        for (name, ty) in cell_bindings(body) {
            session.retain(|param| param.name != name);
            session.push(Param::new(name, ty));
        }
    }
    Program {
        items,
        elide: Default::default(),
        header: Default::default(),
    }
}

/// A code cell as a function over the session before it.
pub fn cell_function(
    cell: &CellDecl,
    effects: &[String],
    body: &[Stmt],
    session: &[Param],
) -> FunctionDecl {
    let mut function = FunctionDecl::new(
        cell.id.clone(),
        false,
        session.to_vec(),
        // A cell returns nothing to anyone, and a `?` in it stops the cell
        // with whatever kind of `None` or `Err` it met.
        Type::Unknown,
        body.to_vec(),
    );
    function.id = cell.id.clone();
    function.effects = effects.to_vec();
    function
}

/// What a code cell leaves in the session: its top-level `let` bindings with
/// their declared types. A binding inside a loop or a branch ends with it.
pub fn cell_bindings(body: &[Stmt]) -> Vec<(String, Type)> {
    body.iter()
        .flat_map(|stmt| match stmt {
            Stmt::Let {
                name, ty: Some(ty), ..
            } => match (crate::ast::tuple_names(name), ty.tuple_parts()) {
                // `let (a, b): (i64, str) = ...` leaves `a` and `b`.
                (Some(names), Some(parts)) => names
                    .into_iter()
                    .zip(parts)
                    .filter(|(name, _)| *name != "_")
                    .map(|(name, ty)| (name.to_string(), ty.clone()))
                    .collect(),
                _ => vec![(name.clone(), ty.clone())],
            },
            _ => Vec::new(),
        })
        .collect()
}

/// Problems only cells can have: a `return`, which has no caller to return
/// to, and two cells with one name, which would share an id.
pub fn validate_cells(program: &Program) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen = BTreeSet::new();
    for item in &program.items {
        let Item::Cell(cell) = item else {
            continue;
        };
        if !seen.insert(cell.id.clone()) {
            diagnostics.push(
                Diagnostic::new(
                    "duplicate_cell",
                    &cell.id,
                    format!(
                        "two cells are named '{}'; a cell's name is its id",
                        cell.name
                    ),
                )
                .suggest("rename_cell"),
            );
        }
        if let CellBody::Code { body, .. } = &cell.body {
            if contains_return(body) {
                diagnostics.push(
                    Diagnostic::new(
                        "return_in_cell",
                        &cell.id,
                        format!(
                            "cell '{}' has a `return`, but a cell has no caller to return to; `?` stops a cell with its Err or None",
                            cell.name
                        ),
                    )
                    .suggest("remove_return"),
                );
            }
        }
    }
    diagnostics
}

fn contains_return(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Return(_) => true,
        Stmt::If {
            then_body,
            else_body,
            ..
        } => contains_return(then_body) || contains_return(else_body),
        Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
            contains_return(body)
        }
        Stmt::Match { arms, .. } => arms.iter().any(|arm| contains_return(&arm.body)),
        _ => false,
    })
}
