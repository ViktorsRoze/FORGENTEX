use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use crate::ast::{
    body_has_asm, Expr, FunctionDecl, Item, Lent, Pattern, Program, Stmt, StructDecl, Type,
};
use crate::diag::Diagnostic;
use crate::effects::{
    analyze as analyze_effects, effect_requires_unsafe, infer_expression_effects, is_known_effect,
};
use crate::lifetimes;
use crate::simd::{check_intrinsic_call, is_simd_intrinsic};
use crate::stdlib::{standard_builtin_arg_types, standard_builtin_call_type};
use crate::targets::is_cpu_feature_probe;

/// `break`/`continue` are only valid inside a loop.
fn validate_loop_control(program: &Program) -> Vec<Diagnostic> {
    fn walk(body: &[Stmt], in_loop: bool, id: &str, out: &mut Vec<Diagnostic>) {
        for stmt in body {
            match stmt {
                Stmt::Break | Stmt::Continue if !in_loop => {
                    let (code, word) = if matches!(stmt, Stmt::Break) {
                        ("break_outside_loop", "break")
                    } else {
                        ("continue_outside_loop", "continue")
                    };
                    out.push(
                        Diagnostic::new(code, id, format!("'{word}' is only valid inside a loop"))
                            .suggest("remove the statement or wrap it in a loop"),
                    );
                }
                Stmt::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    walk(then_body, in_loop, id, out);
                    walk(else_body, in_loop, id, out);
                }
                Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                    walk(body, true, id, out)
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for function in program.functions() {
        walk(&function.body, false, &function.id, &mut out);
    }
    out
}

/// The type each `let`'s initializer has in `program`, by the statement's
/// address, as the checker infers it: what `@elide(let_types)` puts back.
/// Nothing else of the check is kept.
pub fn let_initializer_types(program: &Program) -> HashMap<usize, Type> {
    let mut checker = Checker::new(program);
    checker.check_consts();
    for function in program.functions() {
        checker.check_function(function);
    }
    checker.let_initializers
}

pub fn check(program: &Program) -> Vec<Diagnostic> {
    // A notebook's code cells are checked as functions over the session
    // before them; everything below then sees ordinary functions.
    let cells = crate::notebook::validate_cells(program);
    let notebook;
    let program = if crate::notebook::is_notebook(program) {
        notebook = crate::notebook::with_cells_as_functions(program);
        &notebook
    } else {
        program
    };
    let mut checker = Checker::new(program);
    checker.check_program();
    let mut diagnostics = checker.diagnostics;
    // A `return` in a cell is one mistake, reported as `return_in_cell`;
    // checked as a function, the cell would also report its type.
    diagnostics.retain(|diagnostic| {
        !(diagnostic.code == "return_type_mismatch" && diagnostic.node.starts_with("@cell."))
    });
    diagnostics.extend(cells);
    diagnostics.extend(validate_loop_control(program));
    // The CFG dataflow borrow checker runs behind the staged rules as a
    // second net: it adds a diagnostic only when the staged checker found
    // nothing of the same code in the same function, so it can close
    // control-flow shapes the staged rules miss without changing any
    // existing diagnostic output.
    let staged: BTreeSet<(String, String)> = diagnostics
        .iter()
        .map(|diagnostic| (function_prefix(&diagnostic.node), diagnostic.code.clone()))
        .collect();
    for diagnostic in crate::borrowck::check_program(program) {
        let key = (function_prefix(&diagnostic.node), diagnostic.code.clone());
        if !staged.contains(&key) {
            diagnostics.push(diagnostic);
        }
    }
    // Foreign capsule contract validation (v2.0): unpinned dependencies,
    // missing sandbox policy, missing typed boundary, and empty bodies are
    // rejected at check time.
    diagnostics.extend(crate::capsule::validate(program));
    // Shared typed namespace validation (v2.2): unknown bindings, multiple
    // writers, and default type mismatches.
    diagnostics.extend(crate::share::validate(program));
    // Sandbox policy reconciliation (v2.3): declared effects must be
    // covered by a matching sandbox grant; resource limits must be valid.
    diagnostics.extend(crate::sandbox::validate(program));
    // Managed runtime reconciliation (v2.5): a capsule's dependencies must
    // come from its language's package ecosystem (or a generic source).
    diagnostics.extend(crate::runtime::validate(program));
    // Native/GPU capsule review (v2.6): a CUDA capsule must declare a GPU
    // architecture target.
    diagnostics.extend(crate::native_capsule::validate(program));
    // Shell capsule hardening (v2.7): shell capsules must declare an
    // explicit, non-wildcard command allowlist.
    diagnostics.extend(crate::shell::validate(program));
    // Exact-arithmetic opt-in: a function marked @exact must not use float.
    diagnostics.extend(crate::numeric::validate(program));
    // Carried sections: names, note targets, and payload integrity.
    diagnostics.extend(crate::section::validate(program));
    // Prelude aliases are reserved: a user function may not take one.
    diagnostics.extend(crate::prelude::validate(program));
    // Smart-contract capsule review (v2.8): require an ABI hash and deny
    // secret-key/wallet access.
    diagnostics.extend(crate::contract::validate(program));
    // A tuple binding's own variable is spelled as the binding is written.
    for diagnostic in &mut diagnostics {
        let spelled = crate::ast::spell_bindings_in(&diagnostic.message).into_owned();
        diagnostic.message = spelled;
    }
    diagnostics
}

/// The ids of the functions that join or order text with an operator. The
/// native backends lower `+` and `<` as arithmetic, so they refuse these
/// functions by name rather than emit something with another meaning.
pub(crate) fn text_operator_functions(program: &Program) -> BTreeSet<String> {
    let mut checker = Checker::new(program);
    checker.check_program();
    checker.text_operators
}

/// The `@function.name` prefix of a node ID, used to scope deduplication
/// between the staged borrow rules and the CFG dataflow checker.
fn function_prefix(node: &str) -> String {
    node.split('.').take(2).collect::<Vec<_>>().join(".")
}

struct TypeEnvironment<'a> {
    _modules: Vec<String>,
    _imports: Vec<String>,
    functions: HashMap<String, &'a FunctionDecl>,
    structs: HashMap<String, &'a StructDecl>,
}

impl<'a> TypeEnvironment<'a> {
    fn from_program(program: &'a Program) -> Self {
        let mut functions = HashMap::new();
        let mut structs = HashMap::new();
        for item in &program.items {
            match item {
                // Carried sections have no types to check; `section::validate`
                // checks what they do have.
                Item::Data(_) | Item::Blob(_) | Item::Note(_) | Item::Cell(_) => {}
                Item::Function(function) => {
                    functions.insert(function.name.clone(), function);
                }
                Item::Struct(decl) => {
                    structs.insert(decl.name.clone(), decl);
                }
                // Enums are looked up directly via `program.enums()`; named
                // enum types are accepted leniently like other named types.
                // A const is found by name through `program.find_const`.
                Item::Const(_)
                | Item::Enum(_)
                | Item::Trait(_)
                | Item::TraitImpl(_)
                | Item::Test(_)
                | Item::Capsule(_)
                | Item::Share(_)
                | Item::Pipeline(_) => {}
            }
        }
        // The built-ins declared in `builtins.rs` are functions like any
        // other to the checker. A program's own function, struct, or capsule of
        // the same name is found first, so a built-in never takes a name away.
        for builtin in crate::builtins::all() {
            let name = &builtin.decl.name;
            if !structs.contains_key(name)
                && !program.capsules().any(|capsule| capsule.name == *name)
            {
                functions.entry(name.clone()).or_insert(&builtin.decl);
            }
        }
        Self {
            _modules: vec!["root".to_string()],
            _imports: Vec::new(),
            functions,
            structs,
        }
    }
}

#[derive(Clone, Default)]
struct LocalTypeEnv {
    bindings: HashMap<String, Type>,
    /// The parameters that are lent to this function, and how.
    lent: HashMap<String, Lent>,
    type_params: BTreeSet<String>,
    trait_bounds: HashMap<String, BTreeSet<String>>,
}

impl LocalTypeEnv {
    fn for_function(function: &FunctionDecl) -> Self {
        let mut bindings = HashMap::new();
        for param in &function.params {
            bindings.insert(param.name.clone(), param.ty.clone());
        }
        let lent = function
            .params
            .iter()
            .filter(|param| param.lent != Lent::No)
            .map(|param| (param.name.clone(), param.lent))
            .collect();
        let type_params = function.type_params.iter().cloned().collect();
        let trait_bounds = function
            .type_bounds
            .iter()
            .map(|bound| {
                (
                    bound.type_param.clone(),
                    bound.traits.iter().cloned().collect(),
                )
            })
            .collect();
        Self {
            bindings,
            lent,
            type_params,
            trait_bounds,
        }
    }

    fn get(&self, name: &str) -> Option<&Type> {
        self.bindings.get(name)
    }

    /// Whether `ty` is one of the function's type parameters.
    fn names_type_param(&self, ty: &Type) -> bool {
        matches!(ty, Type::Named(name) if self.type_params.contains(name))
    }

    /// Whether `ty` is one of the function's type parameters bound by the
    /// closed bound `bound`: `T: Ord`. `Num` admits only numbers, which are
    /// ordered and shown, and `Ord` only what is shown, so a `Num` parameter
    /// is `Ord` and `Show` too, and an `Ord` one is `Show`.
    fn bound_by(&self, ty: &Type, bound: &str) -> bool {
        let Type::Named(name) = ty else {
            return false;
        };
        if !self.type_params.contains(name) {
            return false;
        }
        let Some(bounds) = self.trait_bounds.get(name) else {
            return false;
        };
        match bound {
            "Num" => bounds.contains("Num"),
            "Ord" => bounds.contains("Ord") || bounds.contains("Num"),
            "Show" => bounds.contains("Show") || bounds.contains("Ord") || bounds.contains("Num"),
            _ => false,
        }
    }

    fn insert(&mut self, name: String, ty: Type) {
        // A local that takes a lent parameter's name is its own value.
        self.lent.remove(&name);
        self.bindings.insert(name, ty);
    }

    fn is_type_param(&self, name: &str) -> bool {
        self.type_params.contains(name)
    }

    fn has_trait_bound(&self, type_param: &str, trait_name: &str) -> bool {
        self.trait_bounds
            .get(type_param)
            .is_some_and(|bounds| bounds.contains(trait_name))
    }
}

struct TypeDiagnostic<'a> {
    code: &'a str,
    message: String,
    suggestions: &'a [&'a str],
}

impl<'a> TypeDiagnostic<'a> {
    fn new(code: &'a str, message: impl Into<String>, suggestions: &'a [&'a str]) -> Self {
        Self {
            code,
            message: message.into(),
            suggestions,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum ReferenceOrigin {
    Parameter,
    Local,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PlaceProjection {
    Field(String),
    IndexConst(i128),
    IndexUnknown,
    RangeConst(i128, i128),
    RangeUnknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BorrowPlace {
    root: String,
    projections: Vec<PlaceProjection>,
}

impl BorrowPlace {
    fn root(root: String) -> Self {
        Self {
            root,
            projections: Vec::new(),
        }
    }

    fn with_projection(&self, projection: PlaceProjection) -> Self {
        let mut place = self.clone();
        place.projections.push(projection);
        place
    }

    fn label(&self) -> String {
        let mut label = self.root.clone();
        for projection in &self.projections {
            match projection {
                PlaceProjection::Field(field) => {
                    label.push('.');
                    label.push_str(field);
                }
                PlaceProjection::IndexConst(index) => {
                    label.push('[');
                    label.push_str(&index.to_string());
                    label.push(']');
                }
                PlaceProjection::IndexUnknown => label.push_str("[*]"),
                PlaceProjection::RangeConst(start, end) => {
                    label.push_str(&format!("[{start}..{end}]"));
                }
                PlaceProjection::RangeUnknown => label.push_str("[*..*]"),
            }
        }
        label
    }
}

#[derive(Clone, Debug)]
struct OwnershipBinding {
    ty: Type,
    /// A parameter lent for the call, which this function cannot give away.
    lent: Lent,
    moved: bool,
    moved_paths: BTreeSet<String>,
    origin: ReferenceOrigin,
    borrow_root: Option<String>,
    borrow_place: Option<BorrowPlace>,
    borrow_alternates: Vec<BorrowPlace>,
    borrow_parent: Option<String>,
}

#[derive(Clone, Default)]
struct OwnershipEnv {
    bindings: HashMap<String, OwnershipBinding>,
}

impl OwnershipEnv {
    fn for_function(function: &FunctionDecl) -> Self {
        let mut bindings = HashMap::new();
        for param in &function.params {
            bindings.insert(
                param.name.clone(),
                OwnershipBinding {
                    ty: param.ty.clone(),
                    lent: param.lent,
                    moved: false,
                    moved_paths: BTreeSet::new(),
                    origin: ReferenceOrigin::Parameter,
                    borrow_root: if type_contains_borrow(&param.ty) {
                        Some(param.name.clone())
                    } else {
                        None
                    },
                    borrow_place: if type_contains_borrow(&param.ty) {
                        Some(BorrowPlace::root(param.name.clone()))
                    } else {
                        None
                    },
                    borrow_alternates: Vec::new(),
                    borrow_parent: None,
                },
            );
        }
        Self { bindings }
    }

    fn get(&self, name: &str) -> Option<&OwnershipBinding> {
        self.bindings.get(name)
    }

    fn insert(
        &mut self,
        name: String,
        ty: Type,
        origin: ReferenceOrigin,
        borrow_root: Option<String>,
        borrow_place: Option<BorrowPlace>,
        borrow_parent: Option<String>,
    ) {
        self.bindings.insert(
            name,
            OwnershipBinding {
                ty,
                lent: Lent::No,
                moved: false,
                moved_paths: BTreeSet::new(),
                origin,
                borrow_root,
                borrow_place,
                borrow_alternates: Vec::new(),
                borrow_parent,
            },
        );
    }

    fn mark_moved(&mut self, name: &str) {
        if let Some(binding) = self.bindings.get_mut(name) {
            binding.moved = true;
            binding.moved_paths.clear();
        }
    }

    fn mark_path_moved(&mut self, name: &str, path: &[String]) {
        if path.is_empty() {
            self.mark_moved(name);
            return;
        }
        if let Some(binding) = self.bindings.get_mut(name) {
            let moved_path = encode_move_path(path);
            binding
                .moved_paths
                .retain(|existing| !encoded_path_is_descendant(existing, &moved_path));
            binding.moved_paths.insert(moved_path);
        }
    }

    fn mark_initialized(
        &mut self,
        name: &str,
        origin: ReferenceOrigin,
        borrow_root: Option<String>,
        borrow_place: Option<BorrowPlace>,
        borrow_parent: Option<String>,
    ) {
        if let Some(binding) = self.bindings.get_mut(name) {
            binding.moved = false;
            binding.moved_paths.clear();
            binding.origin = origin;
            binding.borrow_root = borrow_root;
            binding.borrow_place = borrow_place;
            binding.borrow_alternates.clear();
            binding.borrow_parent = borrow_parent;
        }
    }

    fn mark_path_initialized(&mut self, name: &str, path: &[String]) {
        if path.is_empty() {
            return;
        }
        if let Some(binding) = self.bindings.get_mut(name) {
            let initialized_path = encode_move_path(path);
            binding.moved_paths.retain(|existing| {
                existing != &initialized_path
                    && !encoded_path_is_descendant(existing, &initialized_path)
            });
        }
    }

    fn merge_moved_from(&mut self, other: &OwnershipEnv) {
        for (name, binding) in &other.bindings {
            if binding.moved {
                self.mark_moved(name);
            }
            for moved_path in &binding.moved_paths {
                let path = split_move_path(moved_path);
                self.mark_path_moved(name, &path);
            }
        }
    }

    fn merge_branch_borrows_from(&mut self, other: &OwnershipEnv) {
        for (name, other_binding) in &other.bindings {
            let Some(binding) = self.bindings.get_mut(name) else {
                continue;
            };
            if !type_contains_borrow(&binding.ty) && !type_contains_borrow(&other_binding.ty) {
                continue;
            }

            let base_origin = binding.origin.clone();
            let other_origin = other_binding.origin.clone();
            let mut places = binding_borrow_places(name, binding);
            for place in binding_borrow_places(name, other_binding) {
                push_unique_place(&mut places, place);
            }

            binding.origin = if base_origin == other_origin {
                base_origin
            } else {
                ReferenceOrigin::Unknown
            };
            binding.borrow_place = places.first().cloned();
            binding.borrow_root = binding
                .borrow_place
                .as_ref()
                .map(|place| place.root.clone());
            binding.borrow_alternates = places.into_iter().skip(1).collect();
            if binding.borrow_parent != other_binding.borrow_parent {
                binding.borrow_parent = None;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ValueUse {
    Read,
    Move,
}

#[derive(Clone, Copy)]
struct BorrowLiveness<'a> {
    current: &'a BTreeSet<String>,
    future: &'a BTreeSet<String>,
}

struct Checker<'a> {
    program: &'a Program,
    type_env: TypeEnvironment<'a>,
    diagnostics: Vec<Diagnostic>,
    /// The declared return type of the function being checked, which a `?`
    /// returns its `None` or `Err` as.
    return_type: Option<Type>,
    /// How many closure bodies enclose the expression being checked. A `?`
    /// returns from the enclosing function, so it cannot appear in one.
    lambda_depth: usize,
    /// The structs marked `@copy`, whose values are copied rather than moved.
    copy_structs: BTreeSet<String>,
    /// The functions that join or order text with an operator (`a + b`,
    /// `a < b` on strings). Only a type tells these from arithmetic, so the
    /// native backends ask here which functions they must refuse.
    text_operators: BTreeSet<String>,
    /// The type each `let`'s initializer has, by the statement's address, for
    /// `elide.rs` to put back a `let` type a file left out.
    let_initializers: HashMap<usize, Type>,
}

impl<'a> Checker<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            type_env: TypeEnvironment::from_program(program),
            diagnostics: Vec::new(),
            return_type: None,
            lambda_depth: 0,
            text_operators: BTreeSet::new(),
            let_initializers: HashMap::new(),
            copy_structs: program
                .structs()
                .filter(|decl| decl.is_copy())
                .map(|decl| decl.name.clone())
                .chain([crate::ast::TUPLE.to_string()])
                .collect(),
        }
    }

    /// Whether a value of this type moves when it is used: everything that is
    /// not copied (numbers, bools, strings, function values, `@copy` structs)
    /// and not a borrow.
    fn moves_into_type(&self, ty: &Type) -> bool {
        !self.is_copied(ty) && !is_borrow_type(ty)
    }

    /// Whether a value of this type is copied where it is used. A tuple, and
    /// a `@copy` struct filled in with types, is when each of those is.
    fn is_copied(&self, ty: &Type) -> bool {
        is_copy_type(ty)
            || match ty {
                Type::Named(name) => self.copy_structs.contains(name),
                Type::Generic { name, args } if self.copy_structs.contains(name) => {
                    args.iter().all(|arg| self.is_copied(arg))
                }
                _ => false,
            }
    }

    /// The struct a type names, with its type arguments in place.
    fn struct_of(&self, ty: &Type) -> Option<Cow<'a, StructDecl>> {
        crate::ast::struct_of(ty, |name| self.type_env.structs.get(name).copied())
    }

    /// The type of a field, or of a tuple's part.
    fn field_type(&self, ty: &Type, field: &str) -> Option<Type> {
        let decl = self.struct_of(ty)?;
        let field = decl.fields.iter().find(|known| known.name == field)?;
        Some(field.ty.clone())
    }

    /// The type a constructor's call makes from arguments of these types:
    /// `Pair(1, "a")` is a `Pair[i64, str]`, and `(1, "a")` an `(i64, str)`.
    fn constructed_type(&self, name: &str, found: &[Type]) -> Option<Type> {
        if name == crate::ast::TUPLE {
            return Some(Type::tuple(found.to_vec()));
        }
        let decl = self.type_env.structs.get(name)?;
        let mut bindings = HashMap::new();
        for (field, found) in decl.fields.iter().zip(found) {
            unify_type_params(&field.ty, found, &decl.type_params, &mut bindings);
        }
        Some(substitute_type_params(
            &decl.own_type(),
            &decl.type_params,
            &bindings,
        ))
    }

    /// Struct types written with the wrong number of types: a generic one
    /// without them, `Pair`, or with too many or too few.
    fn check_struct_type_args(&mut self) {
        let mut written = Vec::new();
        for item in &self.program.items {
            match item {
                Item::Function(function) => {
                    let mut types = function
                        .params
                        .iter()
                        .map(|param| (format!("'{}'", param.name), param.ty.clone()))
                        .collect::<Vec<_>>();
                    types.push(("the return type".to_string(), function.ret.clone()));
                    collect_let_types(&function.body, &mut types);
                    written.extend(types.into_iter().map(|(at, ty)| (at, ty, &function.id)));
                }
                Item::Struct(decl) => written.extend(decl.fields.iter().map(|field| {
                    let at = format!("'{}.{}'", decl.name, field.name);
                    (at, field.ty.clone(), &decl.id)
                })),
                Item::Enum(decl) => written.extend(decl.variants.iter().filter_map(|variant| {
                    let at = format!("'{}::{}'", decl.name, variant.name);
                    Some((at, variant.payload.clone()?, &decl.id))
                })),
                _ => {}
            }
        }
        for (at, ty, node) in written {
            // In a declaration it is the field or the variant that is refused.
            let declared = node.starts_with("@struct.") || node.starts_with("@enum.");
            if let Some(filled) = self.filled_with_a_borrow(&ty).filter(|_| !declared) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "reference_not_a_parameter",
                        node,
                        format!(
                            "{at} fills in '{}' with a borrowed slice, and it holds values; use the owned type, `Vec[T]` for `&[T]`",
                            filled.to_human()
                        ),
                    )
                    .suggest("use_owned_type"),
                );
            }
            let Some((decl, given)) = self.wrong_type_args(&ty) else {
                continue;
            };
            let own = decl.own_type().to_human();
            let message = match (decl.type_params.len(), given) {
                (0, _) => format!("{at} fills in '{}', which takes no types", decl.name),
                (_, 0) => format!("{at} needs the types '{own}' is filled in with",),
                (takes, _) => format!("{at} gives '{own}' {given} type(s), and it takes {takes}"),
            };
            self.diagnostics.push(
                Diagnostic::new("struct_type_arguments", node, message)
                    .suggest("fix_type_arguments"),
            );
        }
    }

    /// A generic struct or a tuple in this type that would hold a slice.
    fn filled_with_a_borrow<'t>(&self, ty: &'t Type) -> Option<&'t Type> {
        match ty {
            Type::Generic { name, args } => {
                let holds = name == crate::ast::TUPLE || self.type_env.structs.contains_key(name);
                if holds && args.iter().any(|arg| borrow_held_in(arg).is_some()) {
                    return Some(ty);
                }
                args.iter().find_map(|arg| self.filled_with_a_borrow(arg))
            }
            Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
                self.filled_with_a_borrow(elem)
            }
            _ => None,
        }
    }

    /// A struct in this type that is given the wrong number of types, and how
    /// many it is given.
    fn wrong_type_args(&self, ty: &Type) -> Option<(&'a StructDecl, usize)> {
        let wrong = |name: &str, given: usize| {
            let decl = self.type_env.structs.get(name).copied()?;
            (decl.type_params.len() != given).then_some((decl, given))
        };
        match ty {
            Type::Named(name) => wrong(name, 0),
            Type::Generic { name, args } => wrong(name, args.len())
                .or_else(|| args.iter().find_map(|arg| self.wrong_type_args(arg))),
            Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
                self.wrong_type_args(elem)
            }
            _ => None,
        }
    }

    /// A `@copy` struct is copied wherever it is used, so every field must be
    /// copied too: a moving field would be duplicated by the copy. A borrow
    /// is refused as well, since a copy would outlive what it borrows from
    /// without the checker seeing it.
    fn validate_copy_structs(&mut self) {
        for decl in self.program.structs().filter(|decl| decl.is_copy()) {
            for field in &decl.fields {
                // A slice is refused in any struct, and reported as that.
                if borrow_held_in(&field.ty).is_some() {
                    continue;
                }
                // A type parameter is judged where the struct is filled in.
                let copied = self.is_copied(&field.ty.with_params(&decl.type_params, &[]))
                    && !type_contains_borrow(&field.ty);
                if !copied {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "copy_struct_field",
                            &decl.id,
                            format!(
                                "struct '{}' is marked @copy, but its field '{}' is {}, which is not copied; a @copy struct holds only numbers, bools, strings, function values, and other @copy structs",
                                decl.name,
                                field.name,
                                field.ty.to_human()
                            ),
                        )
                        .suggest("remove_copy_attribute"),
                    );
                }
            }
        }
    }

    fn check_program(&mut self) {
        self.check_consts();
        self.validate_builtin_type_names();
        self.validate_copy_structs();
        self.check_struct_type_args();
        self.validate_traits();
        for function in self.program.functions() {
            self.check_function(function);
        }
        for function in self.program.functions() {
            self.check_safety_function(function);
        }
        self.check_effects();
        self.check_declared_lending();
    }

    /// A const has a written scalar or text type and a value known before the
    /// program runs, and its name is its own: no other const, function, local,
    /// or parameter has it.
    fn check_consts(&mut self) {
        let program = self.program;
        let mut seen = BTreeSet::new();
        for decl in program.consts() {
            let node = decl.id.as_str();
            let name = decl.name.as_str();
            if !seen.insert(name) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "const_name_taken",
                        node,
                        format!("const '{name}' is declared twice"),
                    )
                    .suggest("rename_const"),
                );
            } else if program.find_function(name).is_some()
                || crate::builtins::lookup(name).is_some()
            {
                self.diagnostics.push(
                    Diagnostic::new(
                        "const_name_taken",
                        node,
                        format!("const '{name}' has the name of a function"),
                    )
                    .suggest("rename_const"),
                );
            }
            let ty = &decl.ty;
            if !(ty.is_integer() || ty.is_float() || *ty == Type::Bool || is_text(ty)) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "const_type",
                        node,
                        format!(
                            "a const is an integer, a float, a bool, or str, not {}",
                            ty.to_human()
                        ),
                    )
                    .suggest("change_const_type"),
                );
                continue;
            }
            if let Some(part) = non_constant_part(&decl.expr, program) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "const_not_constant",
                        node,
                        format!(
                            "a const's value is known before the program runs, made of literals, other consts, and operators; `{part}` is not"
                        ),
                    )
                    .suggest("compute_it_in_a_function"),
                );
                continue;
            }
            if let Some(cycle) = const_cycle(decl, program) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "const_cycle",
                        node,
                        format!(
                            "const '{name}' is defined by itself: {}",
                            cycle.join(" -> ")
                        ),
                    )
                    .suggest("break_the_cycle"),
                );
                continue;
            }
            let found = self.infer_expr(&decl.expr, &LocalTypeEnv::default(), node);
            self.check_expr_assignable(
                ty,
                &decl.expr,
                &found,
                node,
                TypeDiagnostic::new(
                    "const_type_mismatch",
                    format!("const '{name}' has incompatible type"),
                    &["change_const_type"],
                ),
            );
        }
        // A local or parameter with a const's name would make `NAME` mean two
        // things in one function.
        if seen.is_empty() {
            return;
        }
        for function in program.functions() {
            let mut bound = Vec::new();
            bound.extend(function.params.iter().map(|param| param.name.clone()));
            collect_bound_names(&function.body, &mut bound);
            for name in bound {
                if seen.contains(name.as_str()) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "const_shadowed",
                            &function.id,
                            format!("'{name}' is a const; a local or parameter takes another name"),
                        )
                        .suggest("rename_local"),
                    );
                }
            }
        }
    }

    fn validate_builtin_type_names(&mut self) {
        for item in &self.program.items {
            let (name, node) = match item {
                Item::Struct(decl) => (&decl.name, &decl.id),
                Item::Enum(decl) => (&decl.name, &decl.id),
                _ => continue,
            };
            if matches!(
                name.as_str(),
                "WakeToken" | "AsyncClock" | "IntervalTimer" | "ReadinessArm" | "Path"
            ) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "reserved_type_name",
                        node,
                        format!("{name} is a built-in runtime type and cannot be redeclared"),
                    )
                    .suggest("rename_type"),
                );
            }
        }
    }

    fn validate_traits(&mut self) {
        let mut traits = BTreeSet::new();
        for decl in self.program.traits() {
            if decl.name == "Eq" {
                self.diagnostics.push(
                    Diagnostic::new(
                        "reserved_trait_name",
                        &decl.id,
                        "Eq is a built-in trait and cannot be redeclared",
                    )
                    .suggest("rename_trait"),
                );
            } else if !traits.insert(decl.name.clone()) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "duplicate_trait",
                        &decl.id,
                        format!("trait '{}' is declared more than once", decl.name),
                    )
                    .suggest("remove_duplicate_trait"),
                );
            }
            let mut methods = BTreeSet::new();
            for method in &decl.methods {
                if !methods.insert(method.name.clone()) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_trait_method",
                            &decl.id,
                            format!("trait method '{}' is duplicated", method.name),
                        )
                        .suggest("remove_duplicate_trait_method"),
                    );
                }
                if let Some(default) = &method.default_function {
                    match self.program.find_function(default) {
                        None => self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_trait_default_function",
                                &decl.id,
                                format!(
                                    "default for trait method '{}::{}' references unknown function '{default}'",
                                    decl.name, method.name
                                ),
                            )
                            .suggest("declare_default_function"),
                        ),
                        Some(function)
                            if function.unsafe_fn || !function.effects.is_empty() =>
                        {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "trait_default_not_pure",
                                    &decl.id,
                                    format!(
                                        "default function '{default}' for '{}::{}' must be safe and pure",
                                        decl.name, method.name
                                    ),
                                )
                                .suggest("use_pure_default_function"),
                            );
                        }
                        Some(_) => {}
                    }
                }
            }
            for constant in &decl.constants {
                if !methods.insert(constant.name.clone()) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_trait_item",
                            &decl.id,
                            format!("trait item '{}' is duplicated", constant.name),
                        )
                        .suggest("remove_duplicate_trait_item"),
                    );
                }
            }
            for associated_type in &decl.associated_types {
                if !methods.insert(associated_type.name.clone()) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_trait_item",
                            &decl.id,
                            format!("trait item '{}' is duplicated", associated_type.name),
                        )
                        .suggest("remove_duplicate_trait_item"),
                    );
                }
            }
        }
        let mut impls: Vec<&crate::ast::TraitImplDecl> = Vec::new();
        for decl in self.program.trait_impls() {
            self.validate_impl_type_params(decl);
            if decl.trait_name == "Eq" {
                self.diagnostics.push(
                    Diagnostic::new(
                        "builtin_trait_impl",
                        &decl.id,
                        "Eq conformance is structural and cannot be implemented explicitly",
                    )
                    .suggest("remove_builtin_trait_impl"),
                );
            } else if !traits.contains(&decl.trait_name) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_impl_trait",
                        &decl.id,
                        format!(
                            "implementation references unknown trait '{}'",
                            decl.trait_name
                        ),
                    )
                    .suggest("declare_trait"),
                );
            }
            if let Some(previous) = impls.iter().copied().find(|previous| {
                previous.trait_name == decl.trait_name
                    && impl_patterns_overlap(
                        &previous.for_type,
                        &previous.type_params,
                        &decl.for_type,
                        &decl.type_params,
                    )
            }) {
                let (code, message, suggestion) = if previous.type_params.is_empty()
                    && decl.type_params.is_empty()
                    && previous.for_type == decl.for_type
                {
                    (
                        "duplicate_trait_impl",
                        format!(
                            "trait '{}' is implemented more than once for '{}'",
                            decl.trait_name,
                            decl.for_type.to_human()
                        ),
                        "remove_duplicate_trait_impl",
                    )
                } else {
                    (
                        "overlapping_trait_impl",
                        format!(
                            "implementation of trait '{}' for '{}' overlaps an existing implementation",
                            decl.trait_name,
                            decl.for_type.to_human()
                        ),
                        "make_trait_impl_disjoint",
                    )
                };
                self.diagnostics
                    .push(Diagnostic::new(code, &decl.id, message).suggest(suggestion));
            }
            impls.push(decl);
            if let Some(trait_decl) = self
                .program
                .traits()
                .find(|item| item.name == decl.trait_name)
            {
                let mut type_params = vec!["Self".to_string()];
                let mut type_bindings =
                    HashMap::from([("Self".to_string(), decl.for_type.clone())]);
                for type_param in &decl.type_params {
                    type_params.push(type_param.clone());
                    type_bindings.insert(type_param.clone(), Type::Named(type_param.clone()));
                }
                let mut associated_types = BTreeSet::new();
                for binding in &decl.associated_types {
                    if !associated_types.insert(binding.name.clone()) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "duplicate_trait_type_impl",
                                &decl.id,
                                format!(
                                    "trait associated type '{}' is defined more than once",
                                    binding.name
                                ),
                            )
                            .suggest("remove_duplicate_trait_type"),
                        );
                        continue;
                    }
                    if !trait_decl
                        .associated_types
                        .iter()
                        .any(|item| item.name == binding.name)
                    {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_trait_type",
                                &decl.id,
                                format!(
                                    "trait '{}' has no associated type '{}'",
                                    decl.trait_name, binding.name
                                ),
                            )
                            .suggest("replace_trait_type_name"),
                        );
                        continue;
                    }
                    let projection = format!("Self::{}", binding.name);
                    let resolved =
                        substitute_type_params(&binding.ty, &type_params, &type_bindings);
                    type_params.push(projection.clone());
                    type_bindings.insert(projection, resolved);
                }
                for associated_type in &trait_decl.associated_types {
                    if !associated_types.contains(&associated_type.name) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "missing_trait_type_impl",
                                &decl.id,
                                format!(
                                    "implementation is missing associated type '{}::{}'",
                                    decl.trait_name, associated_type.name
                                ),
                            )
                            .suggest("add_trait_type_binding"),
                        );
                    }
                }

                let mut mapped = BTreeSet::new();
                for mapping in &decl.methods {
                    if !mapped.insert(mapping.method.clone()) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "duplicate_trait_method_impl",
                                &decl.id,
                                format!(
                                    "trait method '{}' is mapped more than once",
                                    mapping.method
                                ),
                            )
                            .suggest("remove_duplicate_method_mapping"),
                        );
                        continue;
                    }
                    let Some(contract) = trait_decl
                        .methods
                        .iter()
                        .find(|method| method.name == mapping.method)
                    else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_trait_method",
                                &decl.id,
                                format!(
                                    "trait '{}' has no method '{}'",
                                    decl.trait_name, mapping.method
                                ),
                            )
                            .suggest("replace_trait_method_name"),
                        );
                        continue;
                    };
                    let Some(function) = self.program.find_function(&mapping.function) else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_trait_method_function",
                                &decl.id,
                                format!(
                                    "method '{}' maps to unknown function '{}'",
                                    mapping.method, mapping.function
                                ),
                            )
                            .suggest("declare_method_function"),
                        );
                        continue;
                    };
                    let expected_params = contract
                        .params
                        .iter()
                        .map(|param| {
                            substitute_type_params(&param.ty, &type_params, &type_bindings)
                        })
                        .collect::<Vec<_>>();
                    let expected_ret =
                        substitute_type_params(&contract.ret, &type_params, &type_bindings);
                    let signature_matches = self.trait_default_signature_matches(
                        function,
                        &expected_params,
                        &expected_ret,
                    ) && same_lending(&function.params, &contract.params);
                    if !signature_matches {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "trait_method_signature_mismatch",
                                &decl.id,
                                format!(
                                    "function '{}' does not match method '{}::{}'",
                                    mapping.function, decl.trait_name, mapping.method
                                ),
                            )
                            .suggest("fix_trait_method_function"),
                        );
                    }
                }
                for method in &trait_decl.methods {
                    if !mapped.contains(&method.name) {
                        if let Some(default) = &method.default_function {
                            if let Some(function) = self.program.find_function(default) {
                                let expected_params = method
                                    .params
                                    .iter()
                                    .map(|param| {
                                        substitute_type_params(
                                            &param.ty,
                                            &type_params,
                                            &type_bindings,
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                let expected_ret = substitute_type_params(
                                    &method.ret,
                                    &type_params,
                                    &type_bindings,
                                );
                                if !self.trait_default_signature_matches(
                                    function,
                                    &expected_params,
                                    &expected_ret,
                                ) {
                                    self.diagnostics.push(
                                        Diagnostic::new(
                                            "trait_default_signature_mismatch",
                                            &decl.id,
                                            format!(
                                                "default function '{default}' does not match method '{}::{}' for '{}'",
                                                decl.trait_name,
                                                method.name,
                                                decl.for_type.to_human()
                                            ),
                                        )
                                        .suggest("fix_trait_default_function"),
                                    );
                                }
                            }
                        } else {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "missing_trait_method_impl",
                                    &decl.id,
                                    format!(
                                        "implementation is missing method '{}::{}'",
                                        decl.trait_name, method.name
                                    ),
                                )
                                .suggest("add_trait_method_mapping"),
                            );
                        }
                    }
                }
                let contracts = trait_decl.constants.clone();
                let mut constants = BTreeSet::new();
                for binding in &decl.constants {
                    if !constants.insert(binding.name.clone()) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "duplicate_trait_const_impl",
                                &decl.id,
                                format!(
                                    "trait constant '{}' is defined more than once",
                                    binding.name
                                ),
                            )
                            .suggest("remove_duplicate_trait_constant"),
                        );
                        continue;
                    }
                    let Some(contract) = contracts.iter().find(|item| item.name == binding.name)
                    else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_trait_const",
                                &decl.id,
                                format!(
                                    "trait '{}' has no constant '{}'",
                                    decl.trait_name, binding.name
                                ),
                            )
                            .suggest("replace_trait_constant_name"),
                        );
                        continue;
                    };
                    if !is_const_expr(&binding.value) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "trait_const_not_constant",
                                &decl.id,
                                format!(
                                    "trait constant '{}' must use a literal constant expression",
                                    binding.name
                                ),
                            )
                            .suggest("replace_with_constant_expression"),
                        );
                        continue;
                    }
                    let expected =
                        substitute_type_params(&contract.ty, &type_params, &type_bindings);
                    let found = self.infer_expr(&binding.value, &LocalTypeEnv::default(), &decl.id);
                    self.check_expr_assignable(
                        &expected,
                        &binding.value,
                        &found,
                        &decl.id,
                        TypeDiagnostic::new(
                            "trait_const_type_mismatch",
                            format!("trait constant '{}' has the wrong type", binding.name),
                            &["replace_trait_constant_value"],
                        ),
                    );
                }
                for constant in &contracts {
                    if !constants.contains(&constant.name) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "missing_trait_const_impl",
                                &decl.id,
                                format!(
                                    "implementation is missing constant '{}::{}'",
                                    decl.trait_name, constant.name
                                ),
                            )
                            .suggest("add_trait_constant"),
                        );
                    }
                }
            }
        }
    }

    fn validate_impl_type_params(&mut self, implementation: &crate::ast::TraitImplDecl) {
        let mut params = BTreeSet::new();
        for param in &implementation.type_params {
            if matches!(
                param.as_str(),
                "WakeToken" | "AsyncClock" | "IntervalTimer" | "ReadinessArm" | "Path"
            ) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "reserved_type_name",
                        &implementation.id,
                        format!(
                            "{param} is a built-in runtime type and cannot be a type parameter"
                        ),
                    )
                    .suggest("rename_type_parameter"),
                );
            }
            if !params.insert(param.clone()) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "duplicate_impl_type_param",
                        &implementation.id,
                        format!("implementation type parameter '{param}' is duplicated"),
                    )
                    .suggest("remove_duplicate_type_param"),
                );
            }
            if !type_mentions_param(&implementation.for_type, param) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unconstrained_impl_type_param",
                        &implementation.id,
                        format!(
                            "implementation type parameter '{param}' does not appear in its target type"
                        ),
                    )
                    .suggest("use_type_param_in_impl_target"),
                );
            }
        }
        for bound in &implementation.type_bounds {
            if !params.contains(&bound.type_param) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_impl_bound_param",
                        &implementation.id,
                        format!(
                            "implementation bound references unknown type parameter '{}'",
                            bound.type_param
                        ),
                    )
                    .suggest("replace_bound_type_param"),
                );
            }
            let mut traits = BTreeSet::new();
            for trait_name in &bound.traits {
                if !is_known_trait(self.program, trait_name) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "unknown_trait",
                            &implementation.id,
                            format!("unknown trait '{trait_name}'"),
                        )
                        .suggest("replace_trait_bound"),
                    );
                } else if !traits.insert(trait_name) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_impl_trait_bound",
                            &implementation.id,
                            format!("implementation trait bound '{trait_name}' is duplicated"),
                        )
                        .suggest("remove_duplicate_trait_bound"),
                    );
                }
            }
        }
    }

    fn trait_default_signature_matches(
        &self,
        function: &FunctionDecl,
        expected_params: &[Type],
        expected_ret: &Type,
    ) -> bool {
        if function.unsafe_fn
            || !function.effects.is_empty()
            || !function.type_bounds.is_empty()
            || function.params.len() != expected_params.len()
        {
            return false;
        }
        if function.type_params.is_empty() {
            return function
                .params
                .iter()
                .map(|param| &param.ty)
                .eq(expected_params.iter())
                && function.ret == *expected_ret;
        }
        if expected_params.iter().any(Type::is_mutable_slice) {
            return false;
        }
        let mut bindings = HashMap::new();
        for (param, expected) in function.params.iter().zip(expected_params) {
            unify_type_params(&param.ty, expected, &function.type_params, &mut bindings);
        }
        unify_type_params(
            &function.ret,
            expected_ret,
            &function.type_params,
            &mut bindings,
        );
        function
            .type_params
            .iter()
            .all(|param| bindings.contains_key(param))
            && function
                .params
                .iter()
                .zip(expected_params)
                .all(|(param, expected)| {
                    substitute_type_params(&param.ty, &function.type_params, &bindings) == *expected
                })
            && substitute_type_params(&function.ret, &function.type_params, &bindings)
                == *expected_ret
    }

    /// A `&T` anywhere but on a parameter, and a lent parameter whose name
    /// the body takes for something else.
    fn check_lending(&mut self, function: &FunctionDecl) {
        let mut named = Vec::new();
        collect_let_types(&function.body, &mut named);
        named.push(("what it returns".to_string(), function.ret.clone()));
        for (place, ty) in named {
            self.refuse_stored_reference(&ty, &place, &function.id);
        }
        let mut bound = Vec::new();
        collect_bound_names(&function.body, &mut bound);
        for param in &function.params {
            if param.lent == Lent::Change && bound.contains(&param.name) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "lent_parameter_shadowed",
                        &function.id,
                        format!(
                            "'{}' is lent to be changed, so its name cannot be taken for another value; call that something else",
                            param.name
                        ),
                    )
                    .suggest("rename_local"),
                );
            }
        }
    }

    /// A struct owns what it holds. A slice in one would be a borrow that no
    /// signature shows, and could outlive what it was taken from.
    fn refuse_held_slice(&mut self, ty: &Type, place: &str, node: &str) {
        let Some(slice) = borrow_held_in(ty) else {
            return;
        };
        let owned = match slice {
            Type::Slice { elem, .. } if is_text(elem) => "a `str`".to_string(),
            Type::Slice { elem, .. } => format!("a `Vec[{}]`", elem.to_human()),
            other => format!("a `{}`", other.to_human()),
        };
        self.diagnostics.push(
            Diagnostic::new(
                "reference_not_a_parameter",
                node,
                format!(
                    "{place} cannot hold `{}`, which is borrowed: hold {owned}, or pass the slice to the functions that read it and hold a position in it",
                    slice.to_human()
                ),
            )
            .suggest("use_owned_type"),
        );
    }

    fn refuse_stored_reference(&mut self, ty: &Type, place: &str, node: &str) {
        if let Some(name) = names_a_reference(ty) {
            self.diagnostics.push(
                Diagnostic::new(
                    "reference_not_a_parameter",
                    node,
                    format!(
                        "{place} cannot be `{name}`: only a parameter is lent a value; hold the value itself"
                    ),
                )
                .suggest("use_owned_type"),
            );
        }
    }

    fn check_function(&mut self, function: &FunctionDecl) {
        self.validate_type_param_bounds(function);
        self.check_lending(function);
        if !function.unsafe_fn && body_has_asm(&function.body) {
            self.diagnostics.push(
                Diagnostic::new(
                    "unsafe_required",
                    &function.id,
                    "assembly blocks are only allowed inside unsafe functions",
                )
                .suggest("mark_function_unsafe"),
            );
        }
        let projection_locals = LocalTypeEnv::for_function(function);
        for param in &function.params {
            self.validate_fn_effect_type(&param.ty, &function.id);
            self.validate_associated_type_projections(&param.ty, &projection_locals, &function.id);
        }
        self.validate_fn_effect_type(&function.ret, &function.id);
        self.validate_associated_type_projections(&function.ret, &projection_locals, &function.id);
        if !function.unsafe_fn {
            for param in &function.params {
                if is_raw_pointer_type(&param.ty) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "raw_pointer_requires_unsafe",
                            &function.id,
                            format!(
                                "raw pointer parameter '{}' requires unsafe code",
                                param.name
                            ),
                        )
                        .with_types(&param.ty, &param.ty)
                        .suggest("mark_function_unsafe")
                        .suggest("replace_pointer_with_slice"),
                    );
                }
            }
        }

        let mut locals = LocalTypeEnv::for_function(function);
        for param in &function.params {
            let normalized = self.normalize_associated_type_projections(&param.ty, &locals);
            // Its type only: it stays lent, if it is.
            locals.bindings.insert(param.name.clone(), normalized);
        }
        let enclosing = self.return_type.replace(function.ret.clone());
        self.check_body(&function.body, &function.ret, &mut locals, function);
        self.return_type = enclosing;
    }

    fn validate_type_param_bounds(&mut self, function: &FunctionDecl) {
        let mut params = BTreeSet::new();
        for param in &function.type_params {
            if matches!(
                param.as_str(),
                "WakeToken" | "AsyncClock" | "IntervalTimer" | "ReadinessArm" | "Path"
            ) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "reserved_type_name",
                        &function.id,
                        format!(
                            "{param} is a built-in runtime type and cannot be a type parameter"
                        ),
                    )
                    .suggest("rename_type_parameter"),
                );
            }
            if !params.insert(param.clone()) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "duplicate_type_param",
                        &function.id,
                        format!("generic type parameter '{param}' is duplicated"),
                    )
                    .suggest("remove_duplicate_type_param"),
                );
            }
        }
        for bound in &function.type_bounds {
            if !params.contains(&bound.type_param) {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_bound_param",
                        &function.id,
                        format!(
                            "trait bound references unknown type parameter '{}'",
                            bound.type_param
                        ),
                    )
                    .suggest("replace_bound_type_param"),
                );
            }
            let mut traits = BTreeSet::new();
            for trait_name in &bound.traits {
                // A program's traits, `Eq`, and the closed bounds the
                // built-ins use: `Show`, `Ord`, and `Num`.
                if !is_known_trait(self.program, trait_name) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "unknown_trait",
                            &function.id,
                            format!("unknown trait '{trait_name}'"),
                        )
                        .suggest("replace_trait_bound"),
                    );
                } else if !traits.insert(trait_name) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "duplicate_trait_bound",
                            &function.id,
                            format!("trait bound '{trait_name}' is duplicated"),
                        )
                        .suggest("remove_duplicate_trait_bound"),
                    );
                }
            }
        }
    }

    fn check_body(
        &mut self,
        body: &[Stmt],
        ret: &Type,
        locals: &mut LocalTypeEnv,
        function: &FunctionDecl,
    ) {
        for stmt in body {
            self.check_stmt(stmt, ret, locals, function);
        }
    }

    fn check_stmt(
        &mut self,
        stmt: &Stmt,
        ret: &Type,
        locals: &mut LocalTypeEnv,
        function: &FunctionDecl,
    ) {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                let found = self.infer_expr(expr, locals, &function.id);
                let spoken = crate::ast::spell_binding(name);
                self.let_initializers
                    .insert(stmt as *const Stmt as usize, found.clone());
                if stmt.is_tuple_part() {
                    // Its type is the part's, which the tuple's gives.
                    locals.insert(name.clone(), found);
                } else if let Some(expected) = ty {
                    self.validate_fn_effect_type(expected, &function.id);
                    self.validate_associated_type_projections(expected, locals, &function.id);
                    self.check_expr_assignable(
                        expected,
                        expr,
                        &found,
                        &function.id,
                        TypeDiagnostic::new(
                            "type_mismatch",
                            format!("let binding '{spoken}' has incompatible type"),
                            &["insert_explicit_cast", "replace_local_type"],
                        ),
                    );
                    let normalized = self.normalize_associated_type_projections(expected, locals);
                    let bound = self.check_tuple_binding(name, &normalized, &function.id);
                    locals.insert(name.clone(), bound);
                } else {
                    // A concrete initializer type is one `@elide(let_types)`
                    // would put back, so the file that wants that can say so;
                    // a literal or an empty list says no type at all.
                    let message = if crate::elide::is_concrete(&found) {
                        format!(
                            "let binding '{spoken}' requires an explicit type, here {}; a file that declares `@elide(let_types)` may leave out one its initializer gives",
                            found.to_human()
                        )
                    } else {
                        format!(
                            "let binding '{spoken}' requires an explicit type: an untyped literal or an empty list does not say which"
                        )
                    };
                    self.diagnostics.push(
                        Diagnostic::new("local_type_required", &function.id, message)
                            .with_types(&Type::Unknown, &found)
                            .suggest("add_local_type_annotation"),
                    );
                    locals.insert(name.clone(), found);
                }
            }
            Stmt::Return(Some(expr)) => {
                let found = self.infer_expr(expr, locals, &function.id);
                self.check_expr_assignable(
                    ret,
                    expr,
                    &found,
                    &function.id,
                    TypeDiagnostic::new(
                        "return_type_mismatch",
                        "return expression does not match function return type",
                        &[
                            "change return type or insert cast",
                            "replace_return_type",
                            "insert_explicit_cast",
                        ],
                    ),
                );
            }
            Stmt::Return(None) => {
                if *ret != Type::Void {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "return_type_mismatch",
                            &function.id,
                            "bare return is only valid for void functions",
                        )
                        .with_types(ret, &Type::Void)
                        .suggest("replace_return_expression"),
                    );
                }
            }
            Stmt::Require(expr) => {
                let found = self.infer_expr(expr, locals, &function.id);
                if found != Type::Bool && found != Type::Unknown {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "require_not_bool",
                            &function.id,
                            "require condition must be bool",
                        )
                        .with_types(&Type::Bool, &found)
                        .suggest("replace_require_condition"),
                    );
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let found = self.infer_expr(cond, locals, &function.id);
                if found != Type::Bool && found != Type::Unknown {
                    self.diagnostics.push(
                        Diagnostic::new("if_not_bool", &function.id, "if condition must be bool")
                            .with_types(&Type::Bool, &found)
                            .suggest("replace_if_condition"),
                    );
                }
                let mut then_locals = locals.clone();
                self.check_body(then_body, ret, &mut then_locals, function);
                let mut else_locals = locals.clone();
                self.check_body(else_body, ret, &mut else_locals, function);
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let start_ty = self.infer_expr(start, locals, &function.id);
                let end_ty = self.infer_expr(end, locals, &function.id);
                let counter = Type::loop_counter(var_ty.as_ref());
                // A bound of another integer type names the counter type that
                // would fit it: `for i: i64 in 0 .. n:`.
                let header = format!(
                    "{} .. {}",
                    crate::format::format_expr(start),
                    crate::format::format_expr(end)
                );
                let bound_message = |which: &str, bound: &Expr, found: &Type| match (var_ty, found)
                {
                    (None, Type::Primitive(name)) if found.is_integer() && name != "usize" => {
                        format!(
                            "for {which} must be usize; count in {name} with `for {var}: {name} in {header}:`, or convert with `usize({})`",
                            crate::format::format_expr(bound)
                        )
                    }
                    _ => format!("for {which} must be {}", counter.to_human()),
                };
                self.check_expr_assignable(
                    &counter,
                    start,
                    &start_ty,
                    &function.id,
                    TypeDiagnostic::new(
                        "for_start_type",
                        bound_message("start", start, &start_ty),
                        &["insert_explicit_cast", "replace_for_start"],
                    ),
                );
                self.check_expr_assignable(
                    &counter,
                    end,
                    &end_ty,
                    &function.id,
                    TypeDiagnostic::new(
                        "for_end_type",
                        bound_message("end", end, &end_ty),
                        &["insert_explicit_cast", "replace_for_end"],
                    ),
                );
                let mut loop_locals = locals.clone();
                loop_locals.insert(var.clone(), counter);
                self.check_body(body, ret, &mut loop_locals, function);
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                let found = self.infer_expr(iterable, locals, &function.id);
                let found = self.normalize_associated_type_projections(&found, locals);
                let (key_ty, element) = match (
                    map_entry_types(&found),
                    found.iterable_element_type(),
                ) {
                    (Some((key_ty, value_ty)), _) => {
                        if key.is_none() {
                            let map = crate::format::format_expr(iterable);
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "for_each_map_one_name",
                                    &function.id,
                                    format!(
                                        "a map is walked as `for key, value in {map}:`, or its keys as `for key in {map}.keys():`"
                                    ),
                                )
                                .suggest("name_the_key_and_the_value"),
                            );
                        }
                        (key_ty, value_ty)
                    }
                    (None, Some(element)) => (Type::Primitive("usize".to_string()), element),
                    (None, None) => {
                        if found != Type::Unknown {
                            let found_text = describe_value_type(&found);
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "for_each_not_iterable",
                                    &function.id,
                                    format!(
                                        "for-each iterates a Vec[T], [T; N], &[T], or Map[K, V], not {found_text}"
                                    ),
                                )
                                .with_types(&Type::Unknown, &found)
                                .suggest("replace_for_each_iterable"),
                            );
                        }
                        (Type::Unknown, Type::Unknown)
                    }
                };
                let mut loop_locals = locals.clone();
                if let Some(key) = key {
                    loop_locals.insert(key.clone(), key_ty);
                }
                let element = self.check_tuple_binding(var, &element, &function.id);
                loop_locals.insert(var.clone(), element);
                self.check_body(body, ret, &mut loop_locals, function);
            }
            Stmt::While { cond, body } => {
                let found = self.infer_expr(cond, locals, &function.id);
                if found != Type::Bool && found != Type::Unknown {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "while_not_bool",
                            &function.id,
                            "while condition must be bool",
                        )
                        .with_types(&Type::Bool, &found)
                        .suggest("replace_while_condition"),
                    );
                }
                let mut loop_locals = locals.clone();
                self.check_body(body, ret, &mut loop_locals, function);
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let scrut_ty = self.infer_expr(scrutinee, locals, &function.id);
                let scrut_ty = self.normalize_associated_type_projections(&scrut_ty, locals);
                let shape = MatchShape::of(&scrut_ty, self.program);
                if matches!(shape, MatchShape::Unmatchable) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "match_not_enum",
                            &function.id,
                            format!(
                                "match takes an enum, an Option, a Result, an integer, a string, or a bool, not {}",
                                describe_value_type(&scrut_ty)
                            ),
                        )
                        .with_types(&Type::Named("enum".to_string()), &scrut_ty)
                        .suggest("match_on_an_enum_value"),
                    );
                }
                let mut covered: BTreeSet<String> = BTreeSet::new();
                let mut has_wildcard = false;
                for arm in arms {
                    let mut arm_locals = locals.clone();
                    match &arm.pattern {
                        Pattern::Wildcard => has_wildcard = true,
                        Pattern::Literal(literal) => match shape.literal_case(literal, &scrut_ty) {
                            Ok(Some(case)) => {
                                covered.insert(case);
                            }
                            Ok(None) => {}
                            Err(message) => self.diagnostics.push(
                                Diagnostic::new("pattern_type_mismatch", &function.id, message)
                                    .suggest("use_a_variant_of_the_scrutinee_enum"),
                            ),
                        },
                        Pattern::Variant { path, binding } => match shape.variant(path) {
                            Ok(None) => {}
                            Ok(Some((variant_name, payload))) => {
                                covered.insert(variant_name.clone());
                                // A binding introduces a local of the payload
                                // type into the arm body.
                                if let Some(bind_name) = binding {
                                    match payload {
                                        Some(ty) => {
                                            let ty = self.check_tuple_binding(
                                                bind_name,
                                                &ty,
                                                &function.id,
                                            );
                                            arm_locals.insert(bind_name.clone(), ty);
                                        }
                                        None => self.diagnostics.push(
                                            Diagnostic::new(
                                                "binding_on_data_less_variant",
                                                &function.id,
                                                format!(
                                                    "variant '{variant_name}' has no payload to bind"
                                                ),
                                            )
                                            .suggest("remove_the_binding"),
                                        ),
                                    }
                                }
                            }
                            Err((code, message)) => self.diagnostics.push(
                                Diagnostic::new(code, &function.id, message)
                                    .suggest("use_a_variant_of_the_scrutinee_enum"),
                            ),
                        },
                    }
                    self.check_body(&arm.body, ret, &mut arm_locals, function);
                }
                if !has_wildcard {
                    if let Some(message) = shape.uncovered(&covered, &scrut_ty) {
                        self.diagnostics.push(
                            Diagnostic::new("non_exhaustive_match", &function.id, message)
                                .suggest("add_missing_arms_or_a_wildcard"),
                        );
                    }
                }
            }
            Stmt::Assign { target, expr, .. } => {
                let expected = self.infer_lvalue(target, locals, &function.id);
                let found = self.infer_expr(expr, locals, &function.id);
                self.check_expr_assignable(
                    &expected,
                    expr,
                    &found,
                    &function.id,
                    TypeDiagnostic::new(
                        "assignment_type_mismatch",
                        "assignment value does not match target type",
                        &["insert_explicit_cast", "change_target_type"],
                    ),
                );
                self.check_place_writable(target, locals, &function.id);
            }
            Stmt::Break | Stmt::Continue => {}
            Stmt::Expr(expr) => {
                self.infer_expr(expr, locals, &function.id);
            }
            Stmt::Asm(asm) => {
                for output in &asm.outputs {
                    locals.insert(output.value.clone(), Type::Unknown);
                }
                if !function.unsafe_fn {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "unsafe_required",
                            &function.id,
                            "assembly block appears in a safe function",
                        )
                        .suggest("mark_function_unsafe"),
                    );
                }
            }
        }
    }

    fn validate_fn_effect_type(&mut self, ty: &Type, node: &str) {
        match ty {
            Type::Generic { name, args } if matches!(name.as_str(), "Fn" | "FnOnce") => {
                let marker_positions = args
                    .iter()
                    .enumerate()
                    .filter_map(|(index, arg)| {
                        matches!(arg, Type::Generic { name, .. } if name == "effects")
                            .then_some(index)
                    })
                    .collect::<Vec<_>>();
                if ty.function_parts().is_none() {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "invalid_fn_type",
                            node,
                            format!(
                                "{name} requires a return type before its optional effects marker"
                            ),
                        )
                        .suggest("add_fn_return_type"),
                    );
                    return;
                }
                if marker_positions
                    .iter()
                    .any(|position| *position + 1 != args.len())
                    || marker_positions.len() > 1
                {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "fn_effect_position",
                            node,
                            "effects[...] must be the single final argument of Fn[...]",
                        )
                        .suggest("move_fn_effects_to_final_position"),
                    );
                }
                let binder_positions = args
                    .iter()
                    .enumerate()
                    .filter_map(|(index, arg)| {
                        matches!(arg, Type::Generic { name, .. } if name == "forall")
                            .then_some(index)
                    })
                    .collect::<Vec<_>>();
                if binder_positions.iter().any(|position| *position != 0)
                    || binder_positions.len() > 1
                {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "fn_binder_position",
                            node,
                            "forall[...] must be the single first argument of Fn[...]",
                        )
                        .suggest("move_fn_binder_to_first_position"),
                    );
                }
                match ty.function_binders() {
                    None => self.diagnostics.push(
                        Diagnostic::new(
                            "invalid_fn_binder",
                            node,
                            "forall[...] entries must be named type parameters with optional bounds",
                        )
                        .suggest("replace_fn_binder"),
                    ),
                    Some(binders) => {
                        let mut seen_params = BTreeSet::new();
                        for (param, bounds) in &binders {
                            if !seen_params.insert(param.clone()) {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "duplicate_fn_binder",
                                        node,
                                        format!("function-value binder '{param}' is duplicated"),
                                    )
                                    .suggest("remove_duplicate_fn_binder"),
                                );
                            }
                            let mut seen_bounds = BTreeSet::new();
                            for bound in bounds {
                                if !is_known_trait(self.program, bound) {
                                    self.diagnostics.push(
                                        Diagnostic::new(
                                            "unknown_trait",
                                            node,
                                            format!("unknown trait '{bound}' in function-value binder"),
                                        )
                                        .suggest("replace_trait_bound"),
                                    );
                                } else if !seen_bounds.insert(bound.clone()) {
                                    self.diagnostics.push(
                                        Diagnostic::new(
                                            "duplicate_fn_binder_bound",
                                            node,
                                            format!(
                                                "function-value binder bound '{bound}' is duplicated"
                                            ),
                                        )
                                        .suggest("remove_duplicate_fn_binder_bound"),
                                    );
                                }
                            }
                        }
                        if let Some((params, ret, _)) = ty.function_parts() {
                            for (param, _) in binders {
                                if !params.iter().any(|ty| type_mentions_param(ty, &param))
                                    && !type_mentions_param(ret, &param)
                                {
                                    self.diagnostics.push(
                                        Diagnostic::new(
                                            "unused_fn_binder",
                                            node,
                                            format!(
                                                "function-value binder '{param}' cannot be inferred from its signature"
                                            ),
                                        )
                                        .suggest("remove_unused_fn_binder"),
                                    );
                                }
                            }
                        }
                    }
                }
                if let Some(Type::Generic {
                    name: marker,
                    args: effects,
                }) = args.last()
                {
                    if marker == "effects" {
                        let mut seen = BTreeSet::new();
                        for effect in effects {
                            let effect = effect.to_agent();
                            if !is_known_effect(&effect) {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "unknown_fn_effect",
                                        node,
                                        format!("unknown function-value effect '{effect}'"),
                                    )
                                    .suggest("replace_fn_effect"),
                                );
                            } else if !seen.insert(effect.clone()) {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "duplicate_fn_effect",
                                        node,
                                        format!("function-value effect '{effect}' is duplicated"),
                                    )
                                    .suggest("remove_duplicate_fn_effect"),
                                );
                            }
                        }
                    }
                }
                let signature_len = args.len().saturating_sub(usize::from(matches!(
                    args.last(),
                    Some(Type::Generic { name, .. }) if name == "effects"
                )));
                for arg in &args[..signature_len] {
                    self.validate_fn_effect_type(arg, node);
                }
            }
            Type::Generic { args, .. } => {
                for arg in args {
                    self.validate_fn_effect_type(arg, node);
                }
            }
            Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
                self.validate_fn_effect_type(elem, node)
            }
            Type::Bool | Type::Primitive(_) | Type::Named(_) | Type::Void | Type::Unknown => {}
        }
    }

    fn infer_lvalue(&mut self, expr: &Expr, locals: &LocalTypeEnv, node: &str) -> Type {
        match expr {
            Expr::Var(name) => locals.get(name).cloned().unwrap_or_else(|| {
                if self.program.find_const(name).is_some() {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "const_assigned",
                            node,
                            format!("'{name}' is a const, which keeps its value; a `let` makes a local that can change"),
                        )
                        .suggest("use_a_local"),
                    );
                    return Type::Unknown;
                }
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_symbol",
                        node,
                        format!("unknown assignment target '{name}'"),
                    )
                    .suggest("add_local_or_parameter"),
                );
                Type::Unknown
            }),
            Expr::Index { base, index } => {
                let index_ty = self.infer_expr(index, locals, node);
                let usize_ty = Type::Primitive("usize".to_string());
                self.check_expr_assignable(
                    &usize_ty,
                    index,
                    &index_ty,
                    node,
                    TypeDiagnostic::new(
                        "index_not_integer",
                        "slice index must be integer",
                        &["insert_explicit_cast", "replace_index_expression"],
                    ),
                );
                self.infer_expr(base, locals, node)
                    .element_type()
                    .unwrap_or(Type::Unknown)
            }
            Expr::Field { .. } => self.infer_expr(expr, locals, node),
            _ => {
                self.diagnostics.push(
                    Diagnostic::new("invalid_lvalue", node, "assignment target is not writable")
                        .suggest("replace_assignment_target"),
                );
                Type::Unknown
            }
        }
    }

    fn infer_expr(&mut self, expr: &Expr, locals: &LocalTypeEnv, node: &str) -> Type {
        match expr {
            Expr::Int(_) => Type::Primitive("$int".to_string()),
            Expr::Float(_) => Type::Primitive("$float".to_string()),
            Expr::Bool(_) => Type::Bool,
            Expr::String(_) => Type::Primitive("str".to_string()),
            Expr::TraitConst {
                trait_name,
                name,
                for_type,
            } => self.infer_trait_const(trait_name, name, for_type, node),
            Expr::Lambda { params, body } => {
                // A closure (lang.4) types as `Fn[P…, R]`: parameters are
                // declared explicitly, and the body is checked with them in
                // scope alongside the enclosing locals (which the closure
                // captures by value at runtime).
                let mut lambda_locals = locals.clone();
                for param in params.iter() {
                    lambda_locals.insert(param.name.clone(), param.ty.clone());
                }
                self.lambda_depth += 1;
                let body_ty = self.infer_expr(body, &lambda_locals, node);
                self.lambda_depth -= 1;
                let effects = infer_expression_effects(self.program, body, &lambda_locals.bindings);
                Type::function_type(
                    params.iter().map(|param| param.ty.clone()).collect(),
                    body_ty,
                    &effects,
                )
            }
            Expr::Var(name) if name.contains("::") => {
                // An enum variant value, e.g. `Color::Red`.
                let (enum_name, variant) = name.split_once("::").unwrap();
                match self.program.enums().find(|e| e.name == enum_name) {
                    Some(decl) if decl.variants.iter().any(|v| v.name == variant) => {
                        Type::Named(enum_name.to_string())
                    }
                    Some(_) => {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_enum_variant",
                                node,
                                format!("enum '{enum_name}' has no variant '{variant}'"),
                            )
                            .suggest("choose_a_declared_variant"),
                        );
                        Type::Unknown
                    }
                    None => {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_enum",
                                node,
                                format!("unknown enum '{enum_name}'"),
                            )
                            .suggest("declare_the_enum"),
                        );
                        Type::Unknown
                    }
                }
            }
            Expr::Var(name) => locals.get(name).cloned().unwrap_or_else(|| {
                // A const is read by name anywhere; no local takes its name.
                if let Some(decl) = self.program.find_const(name) {
                    return decl.ty.clone();
                }
                // A bare reference to a top-level function is a function value
                // (lang.4), typed `Fn[P…, R]`. Locals shadow (checked above).
                if let Some(function) = self.type_env.functions.get(name) {
                    if self.table_builtin(name).is_some_and(|builtin| builtin.mutates) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "builtin_not_a_value",
                                node,
                                format!(
                                    "'{name}' changes its first argument in place, so it cannot be used as a function value; call it in a closure"
                                ),
                            )
                            .suggest("wrap_in_closure"),
                        );
                        return Type::Unknown;
                    }
                    if let Some(param) = function.params.iter().find(|param| param.lent == Lent::Change) {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "lending_function_not_a_value",
                                node,
                                format!(
                                    "'{name}' changes '{}' in place, so it cannot be used as a function value; call it by name",
                                    param.name
                                ),
                            )
                            .suggest("wrap_in_closure"),
                        );
                        return Type::Unknown;
                    }
                    return fn_value_type(function);
                }
                self.diagnostics.push(
                    Diagnostic::new("unknown_symbol", node, format!("unknown symbol '{name}'"))
                        .suggest("add_local_or_parameter"),
                );
                Type::Unknown
            }),
            Expr::Unary { op, expr } => {
                let ty = self.infer_expr(expr, locals, node);
                if op == "!" {
                    if ty != Type::Bool && ty != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new("not_bool", node, "logical not requires bool")
                                .with_types(&Type::Bool, &ty)
                                .suggest("replace_unary_expression"),
                        );
                    }
                    Type::Bool
                } else if op == "-" {
                    if !ty.is_numeric() && ty != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "negation_type_mismatch",
                                node,
                                "negation requires numeric input",
                            )
                            .with_types(&Type::Named("numeric".to_string()), &ty)
                            .suggest("replace_unary_expression"),
                        );
                        Type::Unknown
                    } else {
                        ty
                    }
                } else {
                    ty
                }
            }
            Expr::Try(operand) => {
                let found = self.infer_expr(operand, locals, node);
                let found = self.normalize_associated_type_projections(&found, locals);
                self.infer_try(&found, node)
            }
            Expr::Binary { op, left, right } => {
                let left_ty = self.infer_expr(left, locals, node);
                let right_ty = self.infer_expr(right, locals, node);
                match op.as_str() {
                    "==" | "!=" => {
                        let generic_params = [&left_ty, &right_ty]
                            .into_iter()
                            .filter_map(|ty| match ty {
                                Type::Named(name) if locals.is_type_param(name) => {
                                    Some(name.clone())
                                }
                                _ => None,
                            })
                            .collect::<BTreeSet<_>>();
                        for type_param in generic_params {
                            if !locals.has_trait_bound(&type_param, "Eq") {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "missing_trait_bound",
                                        node,
                                        format!(
                                            "equality on generic type '{type_param}' requires an Eq bound"
                                        ),
                                    )
                                    .suggest("add_eq_trait_bound"),
                                );
                            }
                        }
                        if !are_comparable(&left_ty, &right_ty) {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "comparison_type_mismatch",
                                    node,
                                    "comparison operands are incompatible",
                                )
                                .with_types(&left_ty, &right_ty)
                                .suggest("insert_explicit_cast"),
                            );
                        }
                        Type::Bool
                    }
                    "<" | ">" | "<=" | ">=" => {
                        // Two strings order by code point; two numbers by value.
                        let text = is_text(&left_ty) && is_text(&right_ty);
                        // Two values of one `T: Ord` (or `Num`) order as their
                        // type does.
                        let ordered = left_ty == right_ty && locals.bound_by(&left_ty, "Ord");
                        if text {
                            self.text_operators.insert(function_prefix(node));
                        } else if !ordered
                            && left_ty != Type::Unknown
                            && right_ty != Type::Unknown
                            && (!left_ty.is_numeric()
                                || !right_ty.is_numeric()
                                || !numeric_operands_compatible(&left_ty, &right_ty))
                        {
                            let message = if locals.names_type_param(&left_ty) || locals.names_type_param(&right_ty) {
                                "an ordered comparison of a type parameter takes two values of it, bound by `Ord` or `Num`: `fn f[T: Ord](a: T, b: T)`"
                            } else {
                                "an ordered comparison takes two numbers of compatible types, or two strings"
                            };
                            self.diagnostics.push(
                                Diagnostic::new("comparison_type_mismatch", node, message)
                                    .with_types(&left_ty, &right_ty)
                                    .suggest("insert_explicit_cast"),
                            );
                        }
                        Type::Bool
                    }
                    "&&" | "||" => {
                        if left_ty != Type::Bool && left_ty != Type::Unknown {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "logical_type_mismatch",
                                    node,
                                    "logical operands must be bool",
                                )
                                .with_types(&Type::Bool, &left_ty)
                                .suggest("replace_logical_operand"),
                            );
                        }
                        if right_ty != Type::Bool && right_ty != Type::Unknown {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "logical_type_mismatch",
                                    node,
                                    "logical operands must be bool",
                                )
                                .with_types(&Type::Bool, &right_ty)
                                .suggest("replace_logical_operand"),
                            );
                        }
                        Type::Bool
                    }
                    // `+` joins two strings.
                    "+" if is_text(&left_ty) && is_text(&right_ty) => {
                        self.text_operators.insert(function_prefix(node));
                        Type::Primitive("str".to_string())
                    }
                    // Text and a number: the commonest slip from languages that
                    // convert for you. Say what to write instead.
                    "+" if (is_text(&left_ty) && right_ty.is_numeric())
                        || (left_ty.is_numeric() && is_text(&right_ty)) =>
                    {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "arithmetic_type_mismatch",
                                node,
                                "`+` joins two strings or adds two numbers, and does not convert; put a number in text with a format string, f\"{a}{b}\"",
                            )
                            .with_types(&left_ty, &right_ty)
                            .suggest("use_format_string"),
                        );
                        Type::Unknown
                    }
                    // Two values of one `T: Num` compute as their type does.
                    "+" | "-" | "*" | "/" | "%"
                        if left_ty == right_ty && locals.bound_by(&left_ty, "Num") =>
                    {
                        left_ty.clone()
                    }
                    "+" | "-" | "*" | "/" | "%" | "<<" | ">>" | "&" | "|" | "^"
                        if locals.names_type_param(&left_ty) || locals.names_type_param(&right_ty) =>
                    {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "arithmetic_type_mismatch",
                                node,
                                "arithmetic on a type parameter takes two values of it, bound by `Num`, and gives one: `fn f[T: Num](a: T, b: T) -> T`; a literal is not a `T`",
                            )
                            .with_types(&left_ty, &right_ty)
                            .suggest("replace_arithmetic_operand"),
                        );
                        Type::Unknown
                    }
                    "+" | "-" | "*" | "/" | "%" | "<<" | ">>" | "&" | "|" | "^" => {
                        if !left_ty.is_numeric() || !right_ty.is_numeric() {
                            if !left_ty.is_numeric() && left_ty != Type::Unknown {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "arithmetic_type_mismatch",
                                        node,
                                        "arithmetic operands must be numeric",
                                    )
                                    .with_types(&Type::Named("numeric".to_string()), &left_ty)
                                    .suggest("replace_arithmetic_operand"),
                                );
                            }
                            if !right_ty.is_numeric() && right_ty != Type::Unknown {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "arithmetic_type_mismatch",
                                        node,
                                        "arithmetic operands must be numeric",
                                    )
                                    .with_types(&Type::Named("numeric".to_string()), &right_ty)
                                    .suggest("replace_arithmetic_operand"),
                                );
                            }
                            Type::Unknown
                        } else if !numeric_operands_compatible(&left_ty, &right_ty) {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "arithmetic_type_mismatch",
                                    node,
                                    "arithmetic operands must have compatible numeric types",
                                )
                                .with_types(&left_ty, &right_ty)
                                .suggest("insert_explicit_cast"),
                            );
                            Type::Unknown
                        } else {
                            arithmetic_result(&left_ty, &right_ty)
                        }
                    }
                    _ => Type::Unknown,
                }
            }
            Expr::Conditional {
                cond,
                then_value,
                else_value,
            } => self.infer_conditional(cond, then_value, else_value, locals, node),
            Expr::Array(items) => self.infer_array_literal(items, locals, node),
            Expr::FormatString { values, specs, .. } => {
                for (index, value) in values.iter().enumerate() {
                    let found = self.infer_expr(value, locals, node);
                    let found = self.normalize_associated_type_projections(&found, locals);
                    // A spec asks for a kind of value: `x` an integer, a
                    // precision a float, `0` a number.
                    let spec = specs
                        .get(index)
                        .filter(|spec| !spec.is_empty())
                        .and_then(|spec| crate::format_spec::FormatSpec::parse(spec).ok());
                    if let Some(wanted) = spec.as_ref().and_then(|spec| spec.requires()) {
                        let fits = match wanted {
                            "an integer" => found.is_integer(),
                            "a float" => found.is_float() || found.is_literal(),
                            "a number" => found.is_numeric(),
                            _ => is_text(&found),
                        };
                        if !fits && found != Type::Unknown && is_displayable(&found) {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "format_spec_type",
                                    node,
                                    format!(
                                        "the layout `{}` is for {wanted}, and `{}` is {}",
                                        specs[index],
                                        crate::format::format_expr(value),
                                        describe_value_type(&found)
                                    ),
                                )
                                .suggest("change_format_spec"),
                            );
                        }
                    }
                    if !is_displayable(&found) && !locals.bound_by(&found, "Show") {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "format_value_not_displayable",
                                node,
                                format!(
                                    "a format string shows integers, floats, bools, and strings, not {}",
                                    found.to_human()
                                ),
                            )
                            .with_types(&Type::Primitive("str".to_string()), &found)
                            .suggest("replace_format_value"),
                        );
                    }
                }
                Type::Primitive("str".to_string())
            }
            // A map literal, `{k: v, ...}`, is `map_of([keys], [values])`:
            // its keys agree on one type and its values on another, said in
            // those words.
            Expr::Call {
                name,
                args,
                method: false,
                labels,
            } if name == "map_of"
                && labels.is_empty()
                && self.table_builtin(name).is_some()
                && matches!(args.as_slice(), [Expr::Array(keys), Expr::Array(values)] if keys.len() == values.len()) =>
            {
                let [Expr::Array(keys), Expr::Array(values)] = args.as_slice() else {
                    unreachable!("matched above")
                };
                let key = self.infer_literal_items(keys, locals, node, ("key", "keys"));
                let value = self.infer_literal_items(values, locals, node, ("value", "values"));
                Type::Generic {
                    name: "Map".to_string(),
                    args: vec![key, value],
                }
            }
            Expr::Call {
                name,
                args,
                method,
                labels,
            } => {
                self.check_argument_labels(name, *method, labels, locals, node);
                if let Some(ty) = self.infer_option_result_constructor(name, args, locals, node) {
                    return ty;
                }
                // The built-ins typed by hand that change their first argument.
                if matches!(name.as_str(), "push" | "pop" | "map_set") {
                    if let Some(first) = args.first() {
                        self.check_changed_argument(name, first, locals, node);
                    }
                }
                if name == "pop" {
                    if args.len() != 1 {
                        self.diagnostics.push(
                            Diagnostic::new("call_arity", node, "builtin 'pop' expects 1 argument")
                                .suggest("fix_call_arguments"),
                        );
                    }
                    let found = args.first().map(|arg| self.infer_expr(arg, locals, node));
                    for arg in args.iter().skip(1) {
                        self.infer_expr(arg, locals, node);
                    }
                    return Type::Generic {
                        name: "Option".to_string(),
                        args: vec![generic_element_type(
                            found.as_ref(),
                            "Vec",
                            "pop",
                            node,
                            &mut self.diagnostics,
                        )],
                    };
                }
                if matches!(name.as_str(), "is_some" | "is_none") {
                    if args.len() != 1 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                format!("builtin '{name}' expects 1 argument"),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    if let Some(arg) = args.first() {
                        let found = self.infer_expr(arg, locals, node);
                        if found != Type::Unknown {
                            expect_generic_value(
                                Some(&found),
                                "Option",
                                name,
                                node,
                                &mut self.diagnostics,
                            );
                        }
                    }
                    for arg in args.iter().skip(1) {
                        self.infer_expr(arg, locals, node);
                    }
                    return Type::Bool;
                }
                if name == "unwrap_or" {
                    if args.len() != 2 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                "builtin 'unwrap_or' expects 2 arguments",
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    let option = args.first().map(|arg| self.infer_expr(arg, locals, node));
                    let fallback = args
                        .get(1)
                        .map(|expr| (expr, self.infer_expr(expr, locals, node)));
                    let element = match option.as_ref() {
                        Some(Type::Generic { name, args })
                            if matches!(name.as_str(), "Option" | "Result") =>
                        {
                            args.first().cloned().unwrap_or(Type::Unknown)
                        }
                        Some(Type::Unknown) | None => fallback
                            .as_ref()
                            .map(|(_, ty)| ty.clone())
                            .unwrap_or(Type::Unknown),
                        _ => generic_element_type(
                            option.as_ref(),
                            "Option",
                            "unwrap_or",
                            node,
                            &mut self.diagnostics,
                        ),
                    };
                    // A payload that is an untyped literal, or unknown, takes
                    // the fallback's type, as two list elements agree on one:
                    // `unwrap_or(Some(7), fallback)` is whatever `fallback` is.
                    let element = match &fallback {
                        Some((_, found)) => unify_list_element(&element, found).unwrap_or(element),
                        None => element,
                    };
                    if let Some((fallback, found)) = fallback {
                        self.check_expr_assignable(
                            &element,
                            fallback,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "argument_type_mismatch",
                                "unwrap_or fallback must match the successful value type",
                                &["replace_call_argument", "insert_explicit_cast"],
                            ),
                        );
                    }
                    for arg in args.iter().skip(2) {
                        self.infer_expr(arg, locals, node);
                    }
                    return element;
                }
                if let Some(ty) = self.infer_chart(name, args, locals, node) {
                    return ty;
                }
                if let Some(ty) = self.infer_typed_call(name, args, locals, node) {
                    return ty;
                }
                self.check_written_layout(name, args, node);
                if name == "show" {
                    if args.len() != 1 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                "builtin 'show' expects 1 argument",
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    for arg in args {
                        self.infer_expr(arg, locals, node);
                    }
                    return Type::Void;
                }
                // `value.clone()`: a copy of an owned value, of the same type. The
                // original is only read, so it stays usable.
                if name == "clone" {
                    if args.len() != 1 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                "builtin 'clone' expects 1 argument",
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    let mut types = args.iter().map(|arg| self.infer_expr(arg, locals, node));
                    let cloned = types.next().unwrap_or(Type::Unknown);
                    types.for_each(drop);
                    return cloned;
                }
                // `option.ok_or(error)`: a `Some`'s payload as `Ok`, or the error
                // as `Err` — how a missing value becomes a reason `?` returns.
                if name == "ok_or" {
                    if args.len() != 2 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                "builtin 'ok_or' expects 2 arguments",
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    let option = args.first().map(|arg| self.infer_expr(arg, locals, node));
                    let error = args
                        .get(1)
                        .map(|arg| self.infer_expr(arg, locals, node))
                        .unwrap_or(Type::Unknown);
                    let payload = match option {
                        Some(Type::Generic { name, args })
                            if name == "Option" && args.len() == 1 =>
                        {
                            args[0].clone()
                        }
                        Some(Type::Unknown) | None => Type::Unknown,
                        Some(other) => {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "argument_type_mismatch",
                                    node,
                                    format!("ok_or needs an Option, not {}", other.to_human()),
                                )
                                .suggest("replace_call_argument"),
                            );
                            Type::Unknown
                        }
                    };
                    for arg in args.iter().skip(2) {
                        self.infer_expr(arg, locals, node);
                    }
                    return Type::Generic {
                        name: "Result".to_string(),
                        args: vec![payload, error],
                    };
                }
                if let Some(ty) = self.infer_concurrency_call(name, args, locals, node) {
                    return ty;
                }
                if let Some(ty) = self.infer_trait_method_call(name, args, locals, node) {
                    return ty;
                }
                if is_simd_intrinsic(name) {
                    let arg_types = args
                        .iter()
                        .map(|arg| self.infer_expr(arg, locals, node))
                        .collect::<Vec<_>>();
                    let (ty, diagnostics) = check_intrinsic_call(name, &arg_types, node);
                    self.diagnostics.extend(diagnostics);
                    return ty;
                }
                // Reading a payload the file itself carries. The argument is a
                // node id, and it must be a literal: an id computed at runtime
                // could name a section that is not there, which is a failure
                // the checker can prevent entirely.
                if matches!(name.as_str(), "section_text" | "section_bytes") {
                    if args.len() != 1 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                format!("builtin '{name}' expects 1 argument"),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    if let Some(Expr::String(id)) = args.first() {
                        let known = self
                            .program
                            .items
                            .iter()
                            .any(|item| crate::ast::item_node_id(item) == id.as_str());
                        if !known {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "section_ref_unknown",
                                    node,
                                    format!("'{id}' is not a section carried in this file"),
                                )
                                .suggest("point it at a data or blob section that exists"),
                            );
                        } else if !self.program.items.iter().any(|item| {
                            crate::ast::item_node_id(item) == id.as_str()
                                && matches!(
                                    item,
                                    crate::ast::Item::Data(_) | crate::ast::Item::Blob(_)
                                )
                        }) {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "section_ref_not_a_payload",
                                    node,
                                    format!("'{id}' has no payload to read"),
                                )
                                .suggest("read a data or blob section; a note has no payload"),
                            );
                        }
                    } else if args.len() == 1 {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "section_ref_not_literal",
                                node,
                                format!(
                                    "builtin '{name}' needs a literal node id, for example \"@data.sales\""
                                ),
                            )
                            .suggest("write the id as a string literal"),
                        );
                    }
                    return if name == "section_text" {
                        Type::Primitive("str".to_string())
                    } else {
                        Type::Generic {
                            name: "Vec".to_string(),
                            args: vec![Type::Primitive("u8".to_string())],
                        }
                    };
                }
                if matches!(name.as_str(), "str_len" | "str_contains") {
                    let expected = if name == "str_len" { 1 } else { 2 };
                    if args.len() != expected {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                format!("builtin '{name}' expects {expected} argument(s)"),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    let str_type = Type::Primitive("str".to_string());
                    for arg in args {
                        let found = self.infer_expr(arg, locals, node);
                        self.check_expr_assignable(
                            &str_type,
                            arg,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "argument_type_mismatch",
                                format!("argument to builtin '{name}' must be str"),
                                &["replace_call_argument"],
                            ),
                        );
                    }
                    return if name == "str_len" {
                        Type::Primitive("usize".to_string())
                    } else {
                        Type::Bool
                    };
                }
                if let Some(expected_types) = standard_builtin_arg_types(name) {
                    if expected_types.len() != args.len() {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                format!(
                                    "builtin '{name}' expects {} argument(s)",
                                    expected_types.len()
                                ),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    for (expected, arg) in expected_types.iter().zip(args.iter()) {
                        let found = self.infer_expr(arg, locals, node);
                        self.check_expr_assignable(
                            expected,
                            arg,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "argument_type_mismatch",
                                format!("argument to builtin '{name}' has wrong type"),
                                &["replace_call_argument"],
                            ),
                        );
                    }
                    for arg in args.iter().skip(expected_types.len()) {
                        self.infer_expr(arg, locals, node);
                    }
                    return builtin_call_type(name).unwrap_or(Type::Unknown);
                }
                if let Some(ty) = self.infer_list_function(name, args, locals, node) {
                    return ty;
                }
                if let Some((params, ret)) = string_builtin_signature(name) {
                    if params.len() != args.len() {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "call_arity",
                                node,
                                format!("built-in '{name}' expects {} argument(s)", params.len()),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    for (param, arg) in params.iter().zip(args) {
                        let found = self.infer_expr(arg, locals, node);
                        self.check_expr_assignable(
                            param,
                            arg,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "argument_type_mismatch",
                                format!("built-in '{name}' argument has wrong type"),
                                &["insert_explicit_cast", "replace_call_argument"],
                            ),
                        );
                    }
                    for arg in args.iter().skip(params.len()) {
                        self.infer_expr(arg, locals, node);
                    }
                    return ret;
                }
                if let Some(ty) = builtin_call_type(name) {
                    for arg in args {
                        self.infer_expr(arg, locals, node);
                    }
                    return ty;
                }
                // An indirect call through a local (lang.4): `f(x)` where `f`
                // is a function value. Locals shadow constructors/capsules/
                // functions, matching the interpreter's dispatch order. In
                // method form only a local that holds a function takes the call:
                // after `let first: Option[i64] = xs.first()`, `ys.first()` is
                // still the method.
                let local = locals
                    .get(name)
                    .filter(|ty| !*method || ty.function_parts().is_some())
                    .cloned();
                if let Some(local_ty) = local {
                    let Some((params, ret, _effects)) = local_ty.function_parts() else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "not_callable",
                                node,
                                format!("'{name}' is not a function value"),
                            )
                            .with_types(&Type::Named("Fn".to_string()), &local_ty)
                            .suggest("bind_a_function_value"),
                        );
                        for arg in args {
                            self.infer_expr(arg, locals, node);
                        }
                        return Type::Unknown;
                    };
                    if args.len() != params.len() {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "fn_value_arity",
                                node,
                                format!("'{name}' expects {} argument(s)", params.len()),
                            )
                            .suggest("fix_call_arguments"),
                        );
                    }
                    let binders = local_ty.function_binders().unwrap_or_default();
                    let type_params = binders
                        .iter()
                        .map(|(param, _)| param.clone())
                        .collect::<Vec<_>>();
                    let found_types = args
                        .iter()
                        .map(|arg| self.infer_expr(arg, locals, node))
                        .collect::<Vec<_>>();
                    let mut bindings = HashMap::new();
                    for (param_ty, found) in params.iter().zip(&found_types) {
                        unify_type_params(param_ty, found, &type_params, &mut bindings);
                    }
                    for (param, bounds) in &binders {
                        let Some(found) = bindings.get(param) else {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "unresolved_fn_binder",
                                    node,
                                    format!(
                                        "cannot infer function-value binder '{param}' for call to '{name}'"
                                    ),
                                )
                                .suggest("pass_typed_function_argument"),
                            );
                            continue;
                        };
                        for bound in bounds {
                            if is_known_trait(self.program, bound)
                                && !type_satisfies_trait(
                                    found,
                                    bound,
                                    locals,
                                    self.program,
                                    &mut BTreeSet::new(),
                                )
                            {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "trait_bound_not_satisfied",
                                        node,
                                        format!(
                                            "type '{}' does not satisfy {bound} required by function value '{name}'",
                                            found.to_human()
                                        ),
                                    )
                                    .with_types(&Type::Named(bound.clone()), found)
                                    .suggest("pass_value_satisfying_bound"),
                                );
                            }
                        }
                    }
                    for ((param_ty, arg), found) in params.iter().zip(args.iter()).zip(&found_types)
                    {
                        let expected = substitute_type_params(param_ty, &type_params, &bindings);
                        self.check_expr_assignable(
                            &expected,
                            arg,
                            found,
                            node,
                            TypeDiagnostic::new(
                                "fn_value_arg_type",
                                format!("argument to function value '{name}' has wrong type"),
                                &["insert_explicit_cast", "replace_call_argument"],
                            ),
                        );
                    }
                    return substitute_type_params(ret, &type_params, &bindings);
                }
                // A payload-carrying enum variant constructor, `Shape::Circle(r)`.
                if let Some((enum_name, variant_name)) = name.split_once("::") {
                    let Some(decl) = self.program.enums().find(|e| e.name == enum_name) else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_enum",
                                node,
                                format!("unknown enum '{enum_name}'"),
                            )
                            .suggest("declare_the_enum"),
                        );
                        for arg in args {
                            self.infer_expr(arg, locals, node);
                        }
                        return Type::Unknown;
                    };
                    let Some(variant) = decl.variants.iter().find(|v| v.name == variant_name)
                    else {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_enum_variant",
                                node,
                                format!("enum '{enum_name}' has no variant '{variant_name}'"),
                            )
                            .suggest("choose_a_declared_variant"),
                        );
                        for arg in args {
                            self.infer_expr(arg, locals, node);
                        }
                        return Type::Unknown;
                    };
                    match &variant.payload {
                        // `Shape::Rect(w, h)`: one value for each part held.
                        Some(payload_ty)
                            if args.len() != 1 && payload_ty.tuple_parts().is_some() =>
                        {
                            let parts = payload_ty.tuple_parts().unwrap_or_default();
                            if args.len() != parts.len() {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "variant_arity",
                                        node,
                                        format!(
                                            "variant '{variant_name}' holds {} values, {}, not {}",
                                            parts.len(),
                                            payload_ty.to_human(),
                                            args.len()
                                        ),
                                    )
                                    .suggest("fix_variant_arguments"),
                                );
                            }
                            for (index, arg) in args.iter().enumerate() {
                                let found = self.infer_expr(arg, locals, node);
                                let Some(part) = parts.get(index) else {
                                    continue;
                                };
                                self.check_expr_assignable(
                                    part,
                                    arg,
                                    &found,
                                    node,
                                    TypeDiagnostic::new(
                                        "variant_payload_type",
                                        format!(
                                            "variant '{variant_name}' value {} has wrong type",
                                            index + 1
                                        ),
                                        &["insert_explicit_cast", "replace_variant_argument"],
                                    ),
                                );
                            }
                        }
                        Some(payload_ty) => {
                            if args.len() != 1 {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "variant_arity",
                                        node,
                                        format!(
                                            "variant '{variant_name}' takes one payload argument"
                                        ),
                                    )
                                    .suggest("fix_variant_arguments"),
                                );
                            }
                            if let Some(arg) = args.first() {
                                let found = self.infer_expr(arg, locals, node);
                                self.check_expr_assignable(
                                    payload_ty,
                                    arg,
                                    &found,
                                    node,
                                    TypeDiagnostic::new(
                                        "variant_payload_type",
                                        format!("variant '{variant_name}' payload has wrong type"),
                                        &["insert_explicit_cast", "replace_variant_argument"],
                                    ),
                                );
                            }
                        }
                        None => {
                            if !args.is_empty() {
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "variant_arity",
                                        node,
                                        format!("variant '{variant_name}' takes no payload"),
                                    )
                                    .suggest("remove_variant_arguments"),
                                );
                                for arg in args {
                                    self.infer_expr(arg, locals, node);
                                }
                            }
                        }
                    }
                    return Type::Named(enum_name.to_string());
                }
                if name == crate::ast::TUPLE {
                    let found = args
                        .iter()
                        .map(|arg| self.infer_expr(arg, locals, node))
                        .collect::<Vec<_>>();
                    self.refuse_borrowed_parts("this tuple", &found, node);
                    return Type::tuple(found);
                }
                if let Some(struct_decl) = self.type_env.structs.get(name).copied() {
                    let generic = !struct_decl.type_params.is_empty();
                    let mut inferred = Vec::new();
                    let fields = if generic {
                        inferred = args
                            .iter()
                            .map(|arg| self.infer_expr(arg, locals, node))
                            .collect();
                        self.refuse_borrowed_parts(&format!("this '{name}'"), &inferred, node);
                        self.constructed_type(name, &inferred)
                            .and_then(|ty| self.struct_of(&ty))
                            .map(|decl| decl.fields.clone())
                            .unwrap_or_default()
                    } else {
                        struct_decl.fields.clone()
                    };
                    if fields.len() != args.len() {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "constructor_arity",
                                node,
                                format!("constructor '{name}' expects {} arguments", fields.len()),
                            )
                            .suggest("fix_constructor_arguments"),
                        );
                    }
                    for (index, (field, arg)) in fields.iter().zip(args.iter()).enumerate() {
                        let found = match inferred.get(index) {
                            Some(found) => found.clone(),
                            None => self.infer_expr(arg, locals, node),
                        };
                        self.check_expr_assignable(
                            &field.ty,
                            arg,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "constructor_type_mismatch",
                                format!("constructor field '{}' has wrong type", field.name),
                                &["insert_explicit_cast", "replace_constructor_argument"],
                            ),
                        );
                    }
                    if generic {
                        return self
                            .constructed_type(name, &inferred)
                            .unwrap_or(Type::Unknown);
                    }
                    return Type::Named(name.clone());
                }
                // A capsule invocation, `to_fahrenheit(c)`: check the arguments
                // against the capsule's typed inputs and yield its output type.
                if let Some(capsule) = self.program.capsules().find(|c| c.name == *name) {
                    if args.len() != capsule.inputs.len() {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "capsule_call_arity",
                                node,
                                format!(
                                    "capsule '{name}' expects {} argument(s)",
                                    capsule.inputs.len()
                                ),
                            )
                            .suggest("fix_capsule_arguments"),
                        );
                    }
                    for (input, arg) in capsule.inputs.iter().zip(args.iter()) {
                        let found = self.infer_expr(arg, locals, node);
                        self.check_expr_assignable(
                            &input.ty,
                            arg,
                            &found,
                            node,
                            TypeDiagnostic::new(
                                "capsule_arg_type",
                                format!("capsule '{name}' input '{}' has wrong type", input.name),
                                &["insert_explicit_cast", "replace_capsule_argument"],
                            ),
                        );
                    }
                    // A single typed output is the call's type; otherwise it is
                    // opaque at the boundary for now.
                    return match capsule.outputs.as_slice() {
                        [single] => single.ty.clone(),
                        _ => Type::Unknown,
                    };
                }
                if *method && !self.declares_function(name) {
                    if let Some(ty) = self.infer_builtin_method(name, args, labels, locals, node) {
                        return ty;
                    }
                    if let Some(ty) = self.infer_trait_method_form(name, args, locals, node) {
                        return ty;
                    }
                }
                // A method call whose name is both a function and a trait's
                // method would mean one thing for one receiver and another for
                // the next; the call says which instead.
                if *method && self.declares_function(name) {
                    let traits = self.program.traits_requiring(name);
                    if !traits.is_empty() {
                        let qualified = traits
                            .iter()
                            .map(|trait_name| format!("{trait_name}::{name}(...)"))
                            .collect::<Vec<_>>()
                            .join(" or ");
                        self.diagnostics.push(
                            Diagnostic::new(
                                "ambiguous_method",
                                node,
                                format!(
                                    "'{name}' is both a function and a method of {}; call {name}(...) or {qualified} to choose",
                                    traits.join(" and ")
                                ),
                            )
                            .suggest("qualify_trait_method"),
                        );
                        // Checking it as either call would report the other's
                        // mismatches as if they were the mistake.
                        for arg in args {
                            self.infer_expr(arg, locals, node);
                        }
                        return Type::Unknown;
                    }
                }
                let Some(function) = self.type_env.functions.get(name) else {
                    // In method form the receiver's type is known first, so a
                    // `.len()` meant as `.len` can be named for what it is.
                    let (message, rest) = match args.split_first() {
                        Some((receiver, rest)) if *method => {
                            let receiver_ty = self.infer_expr(receiver, locals, node);
                            let receiver_ty =
                                self.normalize_associated_type_projections(&receiver_ty, locals);
                            let message = if self.has_property(&receiver_ty, name) {
                                format!(
                                    "unknown function '{name}': `.{name}` is a property of {}, read without parentheses",
                                    receiver_ty.to_human()
                                )
                            } else {
                                format!(
                                    "unknown function '{name}', called as a method{}",
                                    self.did_you_mean(name, Some(&receiver_ty))
                                )
                            };
                            (message, rest)
                        }
                        _ => (
                            format!("unknown function '{name}'{}", self.did_you_mean(name, None)),
                            args.as_slice(),
                        ),
                    };
                    self.diagnostics.push(
                        Diagnostic::new("unknown_function", node, message)
                            .suggest("add_function_declaration"),
                    );
                    for arg in rest {
                        self.infer_expr(arg, locals, node);
                    }
                    return Type::Unknown;
                };
                let params = function.params.clone();
                let ret = function.ret.clone();
                let type_params = function.type_params.clone();
                let type_bounds = function.type_bounds.clone();
                // A built-in is named as its caller wrote it: `sort`, not
                // `vec_sort`, for `xs.sort()`.
                let builtin = self.table_builtin(name);
                let spoken = if *method { method_spelling(name) } else { name.as_str() };
                if params.len() != args.len() {
                    let message = match builtin {
                        Some(_) if *method => format!(
                            "'{spoken}' takes {} argument(s) after its receiver, not {}",
                            params.len().saturating_sub(1),
                            args.len().saturating_sub(1)
                        ),
                        Some(_) => format!(
                            "'{spoken}' takes {} argument(s), not {}",
                            params.len(),
                            args.len()
                        ),
                        None => format!("function '{name}' expects {} arguments", params.len()),
                    };
                    self.diagnostics.push(
                        Diagnostic::new("call_arity", node, message).suggest("fix_call_arguments"),
                    );
                }
                // Infer all argument types once, then — for a generic callee
                // (lang.4) — bind its type parameters by structural unification
                // and check against the substituted signature. For monomorphic
                // callees the substitution is the identity.
                let found_types: Vec<Type> = args
                    .iter()
                    .map(|arg| self.infer_expr(arg, locals, node))
                    .collect();
                let mut bindings: HashMap<String, Type> = HashMap::new();
                if !type_params.is_empty() {
                    for (param, found) in params.iter().zip(found_types.iter()) {
                        unify_type_params(&param.ty, found, &type_params, &mut bindings);
                    }
                }
                // An argument of unknown type has been reported already, or
                // cannot be judged; either way it is not a second mistake.
                let argument_unknown = found_types.contains(&Type::Unknown);
                for bound in &type_bounds {
                    let Some(found) = bindings.get(&bound.type_param) else {
                        if !argument_unknown {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "unresolved_trait_bound",
                                    node,
                                    format!(
                                        "cannot infer bounded type parameter '{}' for function '{spoken}'",
                                        bound.type_param
                                    ),
                                )
                                .suggest("add_typed_argument"),
                            );
                        }
                        continue;
                    };
                    for trait_name in &bound.traits {
                        if is_known_trait(self.program, trait_name)
                            && !type_satisfies_trait(
                                found,
                                trait_name,
                                locals,
                                self.program,
                                &mut BTreeSet::new(),
                            )
                        {
                            let message = match crate::builtins::bound_admits(trait_name) {
                                Some(admits) => format!(
                                    "'{spoken}' takes {admits}, not {}",
                                    describe_value_type(found)
                                ),
                                None => format!(
                                    "type '{}' does not satisfy {} required by function '{name}'",
                                    found.to_human(),
                                    trait_name
                                ),
                            };
                            self.diagnostics.push(
                                Diagnostic::new("trait_bound_not_satisfied", node, message)
                                    .with_types(&Type::Named(trait_name.clone()), found)
                                    .suggest("pass_eq_value"),
                            );
                        }
                    }
                }
                let mut first_reported = false;
                if let (Some(builtin), Some(first)) = (builtin, args.first()) {
                    if builtin.mutates {
                        first_reported = self.check_changed_argument(spoken, first, locals, node);
                    }
                }
                for (index, ((param, arg), found)) in params
                    .iter()
                    .zip(args.iter())
                    .zip(found_types.iter())
                    .enumerate()
                {
                    if first_reported && index == 0 {
                        continue;
                    }
                    if param.lent == Lent::Change
                        && self.check_changed_argument(spoken, arg, locals, node)
                    {
                        continue;
                    }
                    let expected = substitute_type_params(&param.ty, &type_params, &bindings);
                    // A built-in is lent a list in whatever form the caller
                    // holds it: a fixed array where it reads a slice, and an
                    // owned list or array where it changes one in place.
                    let expected = match builtin {
                        Some(builtin) => lent_form(expected, found, builtin.mutates && index == 0),
                        None => expected,
                    };
                    self.check_expr_assignable(
                        &expected,
                        arg,
                        found,
                        node,
                        TypeDiagnostic::new(
                            "argument_type_mismatch",
                            match builtin {
                                Some(_) => format!("'{spoken}' argument '{}' has wrong type", param.name),
                                None => format!("argument '{}' has wrong type", param.name),
                            },
                            &["insert_explicit_cast", "replace_call_argument"],
                        ),
                    );
                }
                let substituted = substitute_type_params(&ret, &type_params, &bindings);
                self.normalize_associated_type_projections(&substituted, locals)
            }
            Expr::Cast { ty, expr } => {
                self.validate_associated_type_projections(ty, locals, node);
                let found = self.infer_expr(expr, locals, node);
                if !is_castable(&found, ty) {
                    let message = if is_text(ty) && is_displayable(&found) {
                        "a cast does not make text; write the value's `.to_str()` or a format string, f\"{value}\""
                    } else {
                        "cast source and destination are incompatible"
                    };
                    self.diagnostics.push(
                        Diagnostic::new("invalid_cast", node, message)
                            .with_types(ty, &found)
                            .suggest("replace_cast_target"),
                    );
                }
                self.check_integer_literal_range(ty, expr, &found, node);
                ty.clone()
            }
            Expr::Field { base, field } => {
                let base_ty = self.infer_expr(base, locals, node);
                let base_ty = self.normalize_associated_type_projections(&base_ty, locals);
                let is_len_container = matches!(base_ty, Type::Slice { .. } | Type::Array { .. })
                    || matches!(&base_ty, Type::Generic { name, .. } if name == "Vec" || name == "Map")
                    || matches!(&base_ty, Type::Primitive(name) if name == "str");
                if field == "len" && is_len_container {
                    return Type::Primitive("usize".to_string());
                }
                if let Some(parts) = base_ty.tuple_parts() {
                    let part = field.parse::<usize>().ok().and_then(|at| parts.get(at));
                    return part.cloned().unwrap_or_else(|| {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "unknown_field",
                                node,
                                format!(
                                    "{} has the parts `.0` to `.{}`, not `.{field}`",
                                    base_ty.to_human(),
                                    parts.len() - 1
                                ),
                            )
                            .suggest("replace_tuple_part"),
                        );
                        Type::Unknown
                    });
                }
                let names_struct = matches!(&base_ty, Type::Named(_))
                    || matches!(&base_ty, Type::Generic { name, .. } if self.type_env.structs.contains_key(name));
                match base_ty.clone() {
                    Type::Named(name) | Type::Generic { name, .. } if names_struct => {
                        let Some(struct_decl) = self.struct_of(&base_ty) else {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "unknown_struct",
                                    node,
                                    format!("unknown struct '{name}'"),
                                )
                                .suggest("add_struct_declaration"),
                            );
                            return Type::Unknown;
                        };
                        struct_decl
                            .fields
                            .iter()
                            .find(|candidate| candidate.name == *field)
                            .map(|candidate| candidate.ty.clone())
                            .unwrap_or_else(|| {
                                let near = crate::suggest::nearest(
                                    field,
                                    struct_decl.fields.iter().map(|field| field.name.as_str()),
                                )
                                .map(|near| format!("; did you mean `{near}`?"))
                                .unwrap_or_default();
                                self.diagnostics.push(
                                    Diagnostic::new(
                                        "unknown_field",
                                        node,
                                        format!("struct '{name}' has no field '{field}'{near}"),
                                    )
                                    .suggest("add_struct_field"),
                                );
                                Type::Unknown
                            })
                    }
                    Type::Unknown => Type::Unknown,
                    _ => {
                        // `.size` and `.length` are `.len` here; any other name
                        // may be a method written without its parentheses.
                        let hint = match crate::suggest::foreign_name(field, receiver_kind(&base_ty)) {
                            Some(here) if here.contains(".len") => {
                                format!("; did you mean {here}?")
                            }
                            _ if builtin_method_name(&base_ty, field).is_some() => {
                                format!("; `{field}` is a method, called as `.{field}(...)`")
                            }
                            _ => String::new(),
                        };
                        self.diagnostics.push(
                            Diagnostic::new(
                                "field_access_type",
                                node,
                                format!(
                                    "type '{}' has no field '{field}'{hint}",
                                    base_ty.to_agent()
                                ),
                            )
                            .suggest("replace_field_access"),
                        );
                        Type::Unknown
                    }
                }
            }
            Expr::Index { base, index } => {
                let index_ty = self.infer_expr(index, locals, node);
                let usize_ty = Type::Primitive("usize".to_string());
                self.check_expr_assignable(
                    &usize_ty,
                    index,
                    &index_ty,
                    node,
                    TypeDiagnostic::new(
                        "index_not_integer",
                        "slice index must be integer",
                        &["insert_explicit_cast", "replace_index_expression"],
                    ),
                );
                let base_ty = self.infer_expr(base, locals, node);
                self.normalize_associated_type_projections(&base_ty, locals)
                    .element_type()
                    .unwrap_or_else(|| {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "index_type",
                                node,
                                "indexed expression must be array, slice, or pointer",
                            )
                            .suggest("replace_index_base"),
                        );
                        Type::Unknown
                    })
            }
            Expr::SliceRange { base, start, end } => {
                let usize_ty = Type::Primitive("usize".to_string());
                for bound in [start.as_ref(), end.as_ref()] {
                    let bound_ty = self.infer_expr(bound, locals, node);
                    self.check_expr_assignable(
                        &usize_ty,
                        bound,
                        &bound_ty,
                        node,
                        TypeDiagnostic::new(
                            "slice_range_bound_not_integer",
                            "slice range bounds must be integers",
                            &["insert_explicit_cast", "replace_range_bound"],
                        ),
                    );
                }
                let base_ty = self.infer_expr(base, locals, node);
                match self.normalize_associated_type_projections(&base_ty, locals) {
                    Type::Slice { mutable, elem } => Type::Slice { mutable, elem },
                    Type::Array { elem, .. } => Type::Slice {
                        mutable: false,
                        elem,
                    },
                    // Projecting an owned `Vec[T]` yields the same immutable
                    // view an owned buffer lends elsewhere, so a bounded window
                    // of a buffer can be taken without copying or moving it.
                    Type::Generic { ref name, ref args } if name == "Vec" && args.len() == 1 => {
                        Type::Slice {
                            mutable: false,
                            elem: Box::new(args[0].clone()),
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    ref text if is_text(text) => {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "slice_range_type",
                                node,
                                "a range takes a slice of a list; a string's is `text.slice(start, end)`, by byte offsets",
                            )
                            .suggest("replace_slice_range_base"),
                        );
                        Type::Unknown
                    }
                    _ => {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "slice_range_type",
                                node,
                                "slice range base must be an array or slice",
                            )
                            .suggest("replace_slice_range_base"),
                        );
                        Type::Unknown
                    }
                }
            }
        }
    }

    fn infer_trait_const(
        &mut self,
        trait_name: &str,
        name: &str,
        for_type: &Type,
        node: &str,
    ) -> Type {
        let Some(trait_decl) = self.program.traits().find(|item| item.name == trait_name) else {
            self.diagnostics.push(
                Diagnostic::new(
                    "unknown_trait",
                    node,
                    format!("unknown trait '{trait_name}'"),
                )
                .suggest("declare_trait"),
            );
            return Type::Unknown;
        };
        let Some(contract) = trait_decl.constants.iter().find(|item| item.name == name) else {
            self.diagnostics.push(
                Diagnostic::new(
                    "unknown_trait_const_access",
                    node,
                    format!("trait '{trait_name}' has no constant '{name}'"),
                )
                .suggest("choose_a_required_trait_constant"),
            );
            return Type::Unknown;
        };
        let contract_ty = contract.ty.clone();
        let declared_types = trait_decl
            .associated_types
            .iter()
            .map(|item| item.name.clone())
            .collect::<BTreeSet<_>>();
        let empty_locals = LocalTypeEnv::default();
        let implementation = self.program.trait_impls().find_map(|implementation| {
            (implementation.trait_name == trait_name
                && implementation
                    .constants
                    .iter()
                    .any(|item| item.name == name))
            .then(|| {
                trait_impl_bindings(
                    implementation,
                    for_type,
                    &empty_locals,
                    self.program,
                    &mut BTreeSet::new(),
                )
                .map(|bindings| (implementation, bindings))
            })
            .flatten()
        });
        if implementation.is_none() {
            self.diagnostics.push(
                Diagnostic::new(
                    "trait_const_impl_missing",
                    node,
                    format!(
                        "trait constant '{trait_name}::{name}' is not implemented for '{}'",
                        for_type.to_human()
                    ),
                )
                .suggest("add_trait_impl"),
            );
        }
        let self_param = "Self".to_string();
        let mut type_params = vec![self_param.clone()];
        let mut bindings = HashMap::from([(self_param.clone(), for_type.clone())]);
        if let Some((implementation, impl_bindings)) = implementation {
            for type_param in &implementation.type_params {
                type_params.push(type_param.clone());
                if let Some(binding) = impl_bindings.get(type_param) {
                    bindings.insert(type_param.clone(), binding.clone());
                }
            }
            for binding in &implementation.associated_types {
                if !declared_types.contains(&binding.name) {
                    continue;
                }
                let projection = format!("Self::{}", binding.name);
                let resolved = substitute_type_params(&binding.ty, &type_params, &bindings);
                type_params.push(projection.clone());
                bindings.insert(projection, resolved);
            }
        }
        substitute_type_params(&contract_ty, &type_params, &bindings)
    }

    fn infer_concurrency_call(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let expected_arity = match name {
            "wake_token_new" | "clock_new" => 0,
            "task_spawn" | "task_spawn_parked" | "channel_send" | "timer_after" | "task_then"
            | "task_wait_on" | "task_wait" | "timer_interval" | "clock_advance"
            | "readiness_wait" | "task_race" => 2,
            "task_spawn_on"
            | "task_group_spawn"
            | "task_group_spawn_wait"
            | "timer_reschedule"
            | "task_timeout"
            | "readiness_wait_timeout" => 3,
            "wake_token_wait" => 2,
            "task_await"
            | "task_poll"
            | "task_cancel"
            | "task_wake"
            | "wake_token_signal"
            | "wake_token_select"
            | "readiness_arm_token"
            | "readiness_arm_task"
            | "readiness_arm_channel"
            | "readiness_arm_channel_send"
            | "readiness_arm_file_read"
            | "readiness_arm_file_create"
            | "timer_cancel"
            | "timer_interval_next"
            | "timer_interval_cancel"
            | "clock_now"
            | "task_group_new"
            | "task_group_await_next"
            | "task_group_await_all"
            | "task_group_cancel"
            | "channel_new"
            | "channel_recv"
            | "channel_close" => 1,
            _ => return None,
        };
        if args.len() != expected_arity {
            self.diagnostics.push(
                Diagnostic::new(
                    "call_arity",
                    node,
                    format!("{name} expects {expected_arity} argument(s)"),
                )
                .suggest("fix_call_arguments"),
            );
        }
        let found = args
            .iter()
            .map(|arg| self.infer_expr(arg, locals, node))
            .collect::<Vec<_>>();
        match name {
            "clock_new" => Some(Type::Named("AsyncClock".to_string())),
            "clock_now" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "clock_now",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Primitive("usize".to_string()))
            }
            "timer_after" | "clock_advance" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    name,
                    node,
                    &mut self.diagnostics,
                );
                if let Some(ticks) = found.get(1) {
                    if !ticks.is_integer() && *ticks != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "clock_tick_type",
                                node,
                                format!("{name} requires an integer tick count"),
                            )
                            .suggest("replace_tick_count"),
                        );
                    }
                }
                if name == "timer_after" {
                    Some(Type::Named("WakeToken".to_string()))
                } else {
                    Some(Type::Primitive("usize".to_string()))
                }
            }
            "timer_cancel" => {
                expect_named_value(
                    found.first(),
                    "WakeToken",
                    "timer_cancel",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Bool)
            }
            "timer_interval" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "timer_interval",
                    node,
                    &mut self.diagnostics,
                );
                if let Some(period) = found.get(1) {
                    if !period.is_integer() && *period != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "timer_interval_period_type",
                                node,
                                "timer interval period must be an integer",
                            )
                            .suggest("replace_timer_interval_period"),
                        );
                    }
                }
                Some(Type::Named("IntervalTimer".to_string()))
            }
            "timer_interval_next" => {
                expect_named_value(
                    found.first(),
                    "IntervalTimer",
                    "timer_interval_next",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Named("WakeToken".to_string()))
            }
            "timer_interval_cancel" => {
                expect_named_value(
                    found.first(),
                    "IntervalTimer",
                    "timer_interval_cancel",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Bool)
            }
            "timer_reschedule" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "timer_reschedule",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    found.get(1),
                    "WakeToken",
                    "timer_reschedule",
                    node,
                    &mut self.diagnostics,
                );
                if let Some(delay) = found.get(2) {
                    if !delay.is_integer() && *delay != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "timer_delay_type",
                                node,
                                "timer reschedule delay must be an integer",
                            )
                            .suggest("replace_timer_delay"),
                        );
                    }
                }
                Some(Type::Bool)
            }
            "wake_token_new" => Some(Type::Named("WakeToken".to_string())),
            "wake_token_signal" => {
                expect_named_value(
                    found.first(),
                    "WakeToken",
                    "wake_token_signal",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Primitive("usize".to_string()))
            }
            "wake_token_select" => {
                let element = generic_element_type(
                    found.first(),
                    "Vec",
                    "wake_token_select",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    Some(&element),
                    "WakeToken",
                    "wake_token_select",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Generic {
                    name: "Option".to_string(),
                    args: vec![Type::Primitive("usize".to_string())],
                })
            }
            "wake_token_wait" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "wake_token_wait",
                    node,
                    &mut self.diagnostics,
                );
                let element = generic_element_type(
                    found.get(1),
                    "Vec",
                    "wake_token_wait",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    Some(&element),
                    "WakeToken",
                    "wake_token_wait",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Primitive("usize".to_string()))
            }
            "readiness_arm_token" => {
                expect_named_value(
                    found.first(),
                    "WakeToken",
                    "readiness_arm_token",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Named("ReadinessArm".to_string()))
            }
            "readiness_arm_task" => {
                expect_generic_value(
                    found.first(),
                    "Task",
                    "readiness_arm_task",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Named("ReadinessArm".to_string()))
            }
            "readiness_arm_channel" | "readiness_arm_channel_send" => {
                expect_generic_value(found.first(), "Channel", name, node, &mut self.diagnostics);
                Some(Type::Named("ReadinessArm".to_string()))
            }
            "readiness_arm_file_read" | "readiness_arm_file_create" => {
                expect_named_value(found.first(), "Path", name, node, &mut self.diagnostics);
                Some(Type::Named("ReadinessArm".to_string()))
            }
            "readiness_wait" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "readiness_wait",
                    node,
                    &mut self.diagnostics,
                );
                let element = generic_element_type(
                    found.get(1),
                    "Vec",
                    "readiness_wait",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    Some(&element),
                    "ReadinessArm",
                    "readiness_wait",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Primitive("usize".to_string()))
            }
            "readiness_wait_timeout" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "readiness_wait_timeout",
                    node,
                    &mut self.diagnostics,
                );
                let element = generic_element_type(
                    found.get(1),
                    "Vec",
                    "readiness_wait_timeout",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    Some(&element),
                    "ReadinessArm",
                    "readiness_wait_timeout",
                    node,
                    &mut self.diagnostics,
                );
                if let Some(delay) = found.get(2) {
                    if !delay.is_integer() && *delay != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "clock_tick_type",
                                node,
                                "readiness_wait_timeout requires an integer tick count",
                            )
                            .suggest("replace_tick_count"),
                        );
                    }
                }
                Some(Type::Generic {
                    name: "Option".to_string(),
                    args: vec![Type::Primitive("usize".to_string())],
                })
            }
            "task_spawn" | "task_spawn_parked" => {
                let Some((params, ret, _callable_effects)) =
                    found.first().and_then(Type::function_parts)
                else {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_not_callable",
                            node,
                            format!("{name} requires a typed one-argument function value"),
                        )
                        .suggest("pass_function_or_closure"),
                    );
                    return Some(Type::Generic {
                        name: "Task".to_string(),
                        args: vec![Type::Unknown],
                    });
                };
                if params.len() != 1 {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_arity",
                            node,
                            format!("{name} callable must take exactly one argument"),
                        )
                        .suggest("wrap_callable_in_one_argument_closure"),
                    );
                    return Some(Type::Generic {
                        name: "Task".to_string(),
                        args: vec![Type::Unknown],
                    });
                }
                if let Some(input_ty) = found.get(1) {
                    self.check_expr_assignable(
                        &params[0],
                        &args[1],
                        input_ty,
                        node,
                        TypeDiagnostic::new(
                            "task_input_type",
                            "task input does not match the callable parameter",
                            &["replace_task_input", "insert_explicit_cast"],
                        ),
                    );
                }
                Some(Type::Generic {
                    name: "Task".to_string(),
                    args: vec![ret.clone()],
                })
            }
            "task_spawn_on" => {
                expect_named_value(
                    found.first(),
                    "WakeToken",
                    "task_spawn_on",
                    node,
                    &mut self.diagnostics,
                );
                let Some((params, ret, _callable_effects)) =
                    found.get(1).and_then(Type::function_parts)
                else {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_not_callable",
                            node,
                            "task_spawn_on requires a typed one-argument function value",
                        )
                        .suggest("pass_function_or_closure"),
                    );
                    return Some(Type::Generic {
                        name: "Task".to_string(),
                        args: vec![Type::Unknown],
                    });
                };
                if params.len() != 1 {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_arity",
                            node,
                            "task_spawn_on callable must take exactly one argument",
                        )
                        .suggest("wrap_callable_in_one_argument_closure"),
                    );
                    return Some(Type::Generic {
                        name: "Task".to_string(),
                        args: vec![Type::Unknown],
                    });
                }
                if let Some(input_ty) = found.get(2) {
                    self.check_expr_assignable(
                        &params[0],
                        &args[2],
                        input_ty,
                        node,
                        TypeDiagnostic::new(
                            "task_input_type",
                            "task input does not match the callable parameter",
                            &["replace_task_input", "insert_explicit_cast"],
                        ),
                    );
                }
                Some(Type::Generic {
                    name: "Task".to_string(),
                    args: vec![ret.clone()],
                })
            }
            "task_await" => Some(generic_element_type(
                found.first(),
                "Task",
                "task_await",
                node,
                &mut self.diagnostics,
            )),
            "task_poll" => Some(Type::Generic {
                name: "Option".to_string(),
                args: vec![generic_element_type(
                    found.first(),
                    "Task",
                    "task_poll",
                    node,
                    &mut self.diagnostics,
                )],
            }),
            "task_then" => {
                let input = generic_element_type(
                    found.first(),
                    "Task",
                    "task_then",
                    node,
                    &mut self.diagnostics,
                );
                let Some((params, ret, _callable_effects)) =
                    found.get(1).and_then(Type::function_parts)
                else {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_not_callable",
                            node,
                            "task_then requires a typed one-argument continuation",
                        )
                        .suggest("pass_function_or_closure"),
                    );
                    return Some(Type::Generic {
                        name: "Task".to_string(),
                        args: vec![Type::Unknown],
                    });
                };
                if params.len() != 1 {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_arity",
                            node,
                            "task_then continuation must take exactly one argument",
                        )
                        .suggest("wrap_callable_in_one_argument_closure"),
                    );
                } else if input != Type::Unknown && params[0] != Type::Unknown {
                    self.check_expr_assignable(
                        &params[0],
                        &args[0],
                        &input,
                        node,
                        TypeDiagnostic::new(
                            "task_continuation_input_type",
                            "task result does not match the continuation parameter",
                            &["replace_task_continuation", "insert_explicit_cast"],
                        ),
                    );
                }
                Some(Type::Generic {
                    name: "Task".to_string(),
                    args: vec![ret.clone()],
                })
            }
            "task_wait_on" => {
                let result = generic_element_type(
                    found.first(),
                    "Task",
                    "task_wait_on",
                    node,
                    &mut self.diagnostics,
                );
                expect_named_value(
                    found.get(1),
                    "WakeToken",
                    "task_wait_on",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Generic {
                    name: "Task".to_string(),
                    args: vec![result],
                })
            }
            "task_wait" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "task_wait",
                    node,
                    &mut self.diagnostics,
                );
                Some(generic_element_type(
                    found.get(1),
                    "Task",
                    "task_wait",
                    node,
                    &mut self.diagnostics,
                ))
            }
            "task_race" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "task_race",
                    node,
                    &mut self.diagnostics,
                );
                let task = generic_element_type(
                    found.get(1),
                    "Vec",
                    "task_race",
                    node,
                    &mut self.diagnostics,
                );
                Some(generic_element_type(
                    Some(&task),
                    "Task",
                    "task_race",
                    node,
                    &mut self.diagnostics,
                ))
            }
            "task_timeout" => {
                expect_named_value(
                    found.first(),
                    "AsyncClock",
                    "task_timeout",
                    node,
                    &mut self.diagnostics,
                );
                let result = generic_element_type(
                    found.get(1),
                    "Task",
                    "task_timeout",
                    node,
                    &mut self.diagnostics,
                );
                if let Some(delay) = found.get(2) {
                    if !delay.is_integer() && *delay != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "clock_tick_type",
                                node,
                                "task_timeout requires an integer tick count",
                            )
                            .suggest("replace_tick_count"),
                        );
                    }
                }
                Some(Type::Generic {
                    name: "Option".to_string(),
                    args: vec![result],
                })
            }
            "task_cancel" => {
                expect_generic_value(
                    found.first(),
                    "Task",
                    "task_cancel",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Bool)
            }
            "task_wake" => {
                expect_generic_value(
                    found.first(),
                    "Task",
                    "task_wake",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Bool)
            }
            "task_group_new" => {
                if let Some(capacity) = found.first() {
                    if !capacity.is_integer() && *capacity != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "task_group_capacity_type",
                                node,
                                "task group capacity must be an integer",
                            )
                            .suggest("replace_task_group_capacity"),
                        );
                    }
                }
                Some(Type::Generic {
                    name: "TaskGroup".to_string(),
                    args: vec![Type::Unknown],
                })
            }
            "task_group_spawn" | "task_group_spawn_wait" => {
                let group_elem = generic_element_type(
                    found.first(),
                    "TaskGroup",
                    "task_group_spawn",
                    node,
                    &mut self.diagnostics,
                );
                let Some((params, ret, _callable_effects)) =
                    found.get(1).and_then(Type::function_parts)
                else {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_not_callable",
                            node,
                            format!("{name} requires a typed one-argument function value"),
                        )
                        .suggest("pass_function_or_closure"),
                    );
                    return Some(Type::Bool);
                };
                if params.len() != 1 {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "task_arity",
                            node,
                            "task_group_spawn callable must take exactly one argument",
                        )
                        .suggest("wrap_callable_in_one_argument_closure"),
                    );
                    return Some(Type::Bool);
                }
                if !is_assignable(&group_elem, ret) {
                    self.push_type_diagnostic(
                        "task_group_output_type",
                        node,
                        "task result does not match the task group element type",
                        &group_elem,
                        ret,
                        &["replace_task_group_callable"],
                    );
                }
                if let Some(input_ty) = found.get(2) {
                    self.check_expr_assignable(
                        &params[0],
                        &args[2],
                        input_ty,
                        node,
                        TypeDiagnostic::new(
                            "task_input_type",
                            "task input does not match the callable parameter",
                            &["replace_task_input", "insert_explicit_cast"],
                        ),
                    );
                }
                if name == "task_group_spawn" {
                    Some(Type::Bool)
                } else {
                    Some(Type::Generic {
                        name: "Option".to_string(),
                        args: vec![group_elem],
                    })
                }
            }
            "task_group_await_all" => Some(Type::Generic {
                name: "Vec".to_string(),
                args: vec![generic_element_type(
                    found.first(),
                    "TaskGroup",
                    "task_group_await_all",
                    node,
                    &mut self.diagnostics,
                )],
            }),
            "task_group_await_next" => Some(Type::Generic {
                name: "Option".to_string(),
                args: vec![generic_element_type(
                    found.first(),
                    "TaskGroup",
                    "task_group_await_next",
                    node,
                    &mut self.diagnostics,
                )],
            }),
            "task_group_cancel" => {
                expect_generic_value(
                    found.first(),
                    "TaskGroup",
                    "task_group_cancel",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Primitive("usize".to_string()))
            }
            "channel_new" => {
                if let Some(capacity) = found.first() {
                    if !capacity.is_integer() && *capacity != Type::Unknown {
                        self.diagnostics.push(
                            Diagnostic::new(
                                "channel_capacity_type",
                                node,
                                "channel capacity must be an integer",
                            )
                            .suggest("replace_channel_capacity"),
                        );
                    }
                }
                Some(Type::Generic {
                    name: "Channel".to_string(),
                    args: vec![Type::Unknown],
                })
            }
            "channel_send" => {
                let elem = generic_element_type(
                    found.first(),
                    "Channel",
                    "channel_send",
                    node,
                    &mut self.diagnostics,
                );
                if let Some(value_ty) = found.get(1) {
                    self.check_expr_assignable(
                        &elem,
                        &args[1],
                        value_ty,
                        node,
                        TypeDiagnostic::new(
                            "channel_value_type",
                            "channel_send value does not match the channel element type",
                            &["replace_channel_value"],
                        ),
                    );
                }
                Some(Type::Bool)
            }
            "channel_recv" => Some(Type::Generic {
                name: "Option".to_string(),
                args: vec![generic_element_type(
                    found.first(),
                    "Channel",
                    "channel_recv",
                    node,
                    &mut self.diagnostics,
                )],
            }),
            "channel_close" => {
                expect_generic_value(
                    found.first(),
                    "Channel",
                    "channel_close",
                    node,
                    &mut self.diagnostics,
                );
                Some(Type::Void)
            }
            _ => None,
        }
    }

    /// `from_json[User](text)`: a built-in told which type to make. `None` for
    /// any other name.
    fn infer_typed_call(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        if crate::builtins::TYPED_CALLS.contains(&name) && self.table_builtin(name).is_some() {
            self.diagnostics.push(
                Diagnostic::new(
                    "type_argument_needed",
                    node,
                    format!("'{name}' is told the type to make, as in `{name}[User](...)`"),
                )
                .suggest("add_type_argument"),
            );
            return Some(Type::Unknown);
        }
        let (base, ty) = crate::builtins::typed_call(name)?;
        let found = args
            .iter()
            .map(|arg| self.infer_expr(arg, locals, node))
            .collect::<Vec<_>>();
        let (takes, gives) = crate::builtins::typed_call_shape(base, ty.clone());
        if found.len() != 1 {
            self.diagnostics.push(
                Diagnostic::new(
                    "call_arity",
                    node,
                    format!("builtin '{base}' expects 1 argument, {}", takes.to_human()),
                )
                .suggest("fix_call_arguments"),
            );
        } else if !is_assignable(&takes, &found[0]) && !lists_text(&takes, &found[0]) {
            let wanted = match base {
                "ask_all" => "takes a list of prompts",
                "ask" => "takes a prompt",
                _ => "reads text",
            };
            self.diagnostics.push(
                Diagnostic::new(
                    "argument_type_mismatch",
                    node,
                    format!("'{base}' {wanted}, not {}", describe_found(&found[0])),
                )
                .with_types(&takes, &found[0])
                .suggest("replace_call_argument"),
            );
        }
        if let Some(why) = self.not_from_json(&ty, &mut BTreeSet::new()) {
            self.diagnostics.push(
                Diagnostic::new(
                    "type_not_readable",
                    node,
                    format!("'{base}' cannot make a {}: {why}", ty.to_human()),
                )
                .suggest("replace_type_argument"),
            );
        }
        Some(gives)
    }

    /// Why a type has no JSON form, if it has none.
    fn not_from_json(&self, ty: &Type, seen: &mut BTreeSet<String>) -> Option<String> {
        match ty {
            Type::Bool | Type::Void => None,
            Type::Primitive(name) if name == "str" || crate::ast::is_numeric_name(name) => None,
            Type::Array { elem, .. } => self.not_from_json(elem, seen),
            Type::Generic { name, args }
                if matches!(
                    name.as_str(),
                    "Vec" | "Option" | "Result" | crate::ast::TUPLE
                ) =>
            {
                args.iter().find_map(|arg| self.not_from_json(arg, seen))
            }
            Type::Generic { name, .. } if self.type_env.structs.contains_key(name) => {
                if !seen.insert(ty.to_agent()) {
                    return None;
                }
                let decl = self.struct_of(ty)?;
                decl.fields.iter().find_map(|field| {
                    self.not_from_json(&field.ty, seen)
                        .map(|why| format!("in {name}.{}, {why}", field.name))
                })
            }
            Type::Generic { name, args } if name == "Map" && args.len() == 2 => {
                if args[0] != Type::Primitive("str".to_string()) {
                    return Some("an object's keys are text, so a Map's must be str".to_string());
                }
                self.not_from_json(&args[1], seen)
            }
            Type::Named(name) if !seen.insert(name.clone()) => None,
            Type::Named(name) => {
                if let Some(decl) = self.type_env.structs.get(name).copied() {
                    return decl.fields.iter().find_map(|field| {
                        self.not_from_json(&field.ty, seen)
                            .map(|why| format!("in {name}.{}, {why}", field.name))
                    });
                }
                match self.program.enums().find(|decl| decl.name == *name) {
                    Some(decl) => decl
                        .variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .find_map(|payload| self.not_from_json(payload, seen)),
                    None => Some(format!("there is no struct or enum '{name}'")),
                }
            }
            other => Some(format!("JSON has nothing for {}", other.to_human())),
        }
    }

    /// A pattern or a date layout written out in the call is read here, so a
    /// mistake in one is found before the program runs.
    fn check_written_layout(&mut self, name: &str, args: &[Expr], node: &str) {
        let Some(Expr::String(written)) = args.get(1) else {
            return;
        };
        let problem = match name {
            "str_matches" | "str_match_first" | "str_match_all" | "str_match_groups"
            | "str_match_replace" => crate::regex::Regex::new(written).err().map(|why| {
                (
                    "invalid_pattern",
                    format!("the pattern \"{written}\" is wrong: {why}"),
                )
            }),
            "time_format" => crate::datetime::format(0, written)
                .err()
                .map(|why| ("invalid_layout", why)),
            "time_parse" => crate::datetime::check_reading(written)
                .err()
                .map(|why| ("invalid_layout", why)),
            _ => None,
        };
        if let (Some((code, message)), Some(_)) = (problem, self.table_builtin(name)) {
            self.diagnostics
                .push(Diagnostic::new(code, node, message).suggest("fix_literal"));
        }
    }

    /// `bar_chart(title, labels, values)` and `line_chart(title, labels,
    /// series)`: a title, a list of labels, and a list of numbers per label —
    /// or, for a line chart, a map from each series' name to its list. `None`
    /// for any other name.
    fn infer_chart(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        if !matches!(name, "bar_chart" | "line_chart") {
            return None;
        }
        let found = args
            .iter()
            .map(|arg| {
                let ty = self.infer_expr(arg, locals, node);
                self.normalize_associated_type_projections(&ty, locals)
            })
            .collect::<Vec<_>>();
        let mut problem = |message: String| {
            self.diagnostics.push(
                Diagnostic::new("argument_type_mismatch", node, message)
                    .suggest("replace_call_argument"),
            );
        };
        if args.len() != 3 {
            problem(format!("{name} expects a title, labels, and values"));
            return Some(Type::Void);
        }
        let numeric = |ty: &Type| match ty {
            Type::Primitive(type_name) => crate::ast::is_numeric_name(type_name),
            Type::Unknown => true,
            _ => false,
        };
        let numbers = |ty: &Type| {
            ty == &Type::Unknown
                || ty
                    .iterable_element_type()
                    .is_some_and(|elem| numeric(&elem))
        };
        if !matches!(&found[0], Type::Primitive(text) if text == "str") && found[0] != Type::Unknown
        {
            problem(format!(
                "{name}'s title must be a str, not {}",
                describe_found(&found[0])
            ));
        }
        let labels_ok = found[1] == Type::Unknown
            || found[1]
                .iterable_element_type()
                .is_some_and(|elem| matches!(elem, Type::Primitive(text) if text == "str"));
        if !labels_ok {
            problem(format!(
                "{name}'s labels must be a list of str, not {}",
                describe_found(&found[1])
            ));
        }
        let series_ok = numbers(&found[2])
            || (name == "line_chart"
                && matches!(&found[2], Type::Generic { name: map, args }
                    if map == "Map"
                        && args.len() == 2
                        && matches!(&args[0], Type::Primitive(text) if text == "str")
                        && numbers(&args[1])));
        if !series_ok {
            let wanted = if name == "line_chart" {
                "a list of numbers, or a Map[str, ...] of them"
            } else {
                "a list of numbers"
            };
            problem(format!(
                "{name}'s values must be {wanted}, not {}",
                describe_found(&found[2])
            ));
        }
        Some(Type::Void)
    }

    /// The list functions, typed by the list and the function they are given:
    /// `vec_map` over a `Vec[T]` with an `Fn[T, U]` is a `Vec[U]`, and
    /// `vec_fold`'s function takes the accumulator and an element and returns
    /// the accumulator. `None` for any other name.
    fn infer_list_function(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let arity = match name {
            "vec_map" | "vec_filter" | "vec_any" | "vec_all" | "vec_find" | "vec_contains" => 2,
            "vec_fold" => 3,
            _ => return None,
        };
        let mismatch = |message: String| {
            Diagnostic::new("argument_type_mismatch", node, message)
                .suggest("replace_call_argument")
        };
        if args.len() != arity {
            self.diagnostics.push(
                Diagnostic::new(
                    "call_arity",
                    node,
                    format!("built-in '{name}' expects {arity} argument(s)"),
                )
                .suggest("fix_call_arguments"),
            );
            for arg in args {
                self.infer_expr(arg, locals, node);
            }
            return Some(Type::Unknown);
        }
        let list_ty = self.infer_expr(&args[0], locals, node);
        let list_ty = self.normalize_associated_type_projections(&list_ty, locals);
        let element = list_ty.iterable_element_type().unwrap_or_else(|| {
            if list_ty != Type::Unknown {
                self.diagnostics.push(mismatch(format!(
                    "{name} needs a list, not {}",
                    list_ty.to_human()
                )));
            }
            Type::Unknown
        });
        if name == "vec_contains" {
            let found = self.infer_expr(&args[1], locals, node);
            self.check_expr_assignable(
                &element,
                &args[1],
                &found,
                node,
                TypeDiagnostic::new(
                    "argument_type_mismatch",
                    format!("vec_contains looks for a {}", element.to_human()),
                    &["replace_call_argument"],
                ),
            );
            return Some(Type::Bool);
        }
        let initial = (name == "vec_fold").then(|| self.infer_expr(&args[1], locals, node));
        let function_ty = self.infer_expr(&args[arity - 1], locals, node);
        let vec_of = |elem: Type| Type::Generic {
            name: "Vec".to_string(),
            args: vec![elem],
        };
        let Some((params, ret, _)) = function_ty.function_parts() else {
            if function_ty != Type::Unknown {
                self.diagnostics.push(mismatch(format!(
                    "{name} needs a function, not {}",
                    function_ty.to_human()
                )));
            }
            return Some(Type::Unknown);
        };
        let (params, ret) = (params.to_vec(), ret.clone());
        let expected = match &initial {
            Some(accumulator) => vec![accumulator.clone(), element.clone()],
            None => vec![element.clone()],
        };
        if params.len() != expected.len() {
            self.diagnostics.push(mismatch(format!(
                "{name}'s function takes {} argument(s), not {}",
                expected.len(),
                params.len()
            )));
        } else {
            for (param, wanted) in params.iter().zip(&expected) {
                if *wanted != Type::Unknown && !is_assignable(param, wanted) {
                    self.diagnostics.push(mismatch(format!(
                        "{name}'s function must take {}, not {}",
                        describe_value_type(wanted),
                        param.to_human()
                    )));
                }
            }
        }
        Some(match name {
            "vec_map" => vec_of(ret),
            "vec_fold" => {
                // The accumulator's type is the initial value's, which the
                // function must hand back; an untyped literal takes the
                // function's.
                let accumulator = initial.unwrap_or(Type::Unknown);
                if ret != Type::Unknown
                    && accumulator != Type::Unknown
                    && !is_assignable(&ret, &accumulator)
                {
                    let wanted = match &accumulator {
                        Type::Primitive(name) if name == "$int" => "an integer".to_string(),
                        Type::Primitive(name) if name == "$float" => "a float".to_string(),
                        other => other.to_human(),
                    };
                    self.diagnostics.push(mismatch(format!(
                        "vec_fold's function must return the accumulator, {wanted}, not {}",
                        ret.to_human()
                    )));
                    // The fold's type is unknown, not the wrong return type, so
                    // its use is not reported as a second mistake.
                    return Some(Type::Unknown);
                }
                if accumulator.is_literal() || accumulator == Type::Unknown {
                    ret
                } else {
                    accumulator
                }
            }
            _ => {
                if ret != Type::Bool && ret != Type::Unknown {
                    self.diagnostics.push(mismatch(format!(
                        "{name}'s function must return bool, not {}",
                        ret.to_human()
                    )));
                }
                match name {
                    "vec_filter" => vec_of(element),
                    "vec_find" => Type::Generic {
                        name: "Option".to_string(),
                        args: vec![element],
                    },
                    _ => Type::Bool,
                }
            }
        })
    }

    /// A method call whose name reaches nothing else, read as the built-in
    /// for its receiver's type: `line.split(",")` is `str_split(line, ",")`.
    /// `None` when the receiver's type has no such built-in.
    fn infer_builtin_method(
        &mut self,
        name: &str,
        args: &[Expr],
        labels: &[Option<String>],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let receiver = args.first()?;
        // The receiver is typed once here to choose the built-in and again as
        // that built-in's argument; only the second reports anything.
        let reported = self.diagnostics.len();
        let receiver_ty = self.infer_expr(receiver, locals, node);
        self.diagnostics.truncate(reported);
        let receiver_ty = self.normalize_associated_type_projections(&receiver_ty, locals);
        let builtin = builtin_method_name(&receiver_ty, name)?;
        let call = Expr::Call {
            name: builtin,
            args: args.to_vec(),
            method: true,
            labels: labels.to_vec(),
        };
        Some(self.infer_expr(&call, locals, node))
    }

    /// A method call whose name reaches nothing else, read as the trait
    /// method it names: `shape.area()` is `Shape::area(shape)`. `None` when no
    /// trait requires such a method, so the caller reports an unknown function.
    fn infer_trait_method_form(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let traits = self
            .program
            .traits_requiring(name)
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        match traits.as_slice() {
            [] => None,
            [trait_name] => {
                self.infer_trait_method_call(&format!("{trait_name}::{name}"), args, locals, node)
            }
            several => {
                let choices = several
                    .iter()
                    .map(|trait_name| format!("{trait_name}::{name}(...)"))
                    .collect::<Vec<_>>()
                    .join(" or ");
                self.diagnostics.push(
                    Diagnostic::new(
                        "ambiguous_method",
                        node,
                        format!(
                            "'{name}' is required by traits {}; call {choices} to choose",
                            several.join(" and ")
                        ),
                    )
                    .suggest("qualify_trait_method"),
                );
                for arg in args {
                    self.infer_expr(arg, locals, node);
                }
                Some(Type::Unknown)
            }
        }
    }

    /// The type of `then_value if cond else else_value`: the branches' common
    /// type, unified as a list's elements are, so an untyped literal in one
    /// branch takes the other's type.
    fn infer_conditional(
        &mut self,
        cond: &Expr,
        then_value: &Expr,
        else_value: &Expr,
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Type {
        let cond_ty = self.infer_expr(cond, locals, node);
        if cond_ty != Type::Bool && cond_ty != Type::Unknown {
            self.diagnostics.push(
                Diagnostic::new(
                    "if_not_bool",
                    node,
                    "the condition of an `if` expression must be bool",
                )
                .with_types(&Type::Bool, &cond_ty)
                .suggest("replace_if_condition"),
            );
        }
        let then_ty = self.infer_expr(then_value, locals, node);
        let else_ty = self.infer_expr(else_value, locals, node);
        let Some(unified) = unify_list_element(&then_ty, &else_ty) else {
            self.diagnostics.push(
                Diagnostic::new(
                    "conditional_branch_mismatch",
                    node,
                    format!(
                        "the branches of an `if` expression disagree: {} and {}",
                        describe_value_type(&then_ty),
                        describe_value_type(&else_ty)
                    ),
                )
                .with_types(&then_ty, &else_ty)
                .suggest("insert_explicit_cast"),
            );
            return Type::Unknown;
        };
        // Which branch a borrow comes from is a runtime choice, and a borrow is
        // tracked by the one place it was taken from.
        if type_contains_borrow(&unified) {
            self.diagnostics.push(
                Diagnostic::new(
                    "conditional_borrow",
                    node,
                    format!(
                        "an `if` expression cannot choose between borrows ({}) yet; bind the borrow in each branch of an `if` statement",
                        unified.to_human()
                    ),
                )
                .suggest("use_if_statement"),
            );
        }
        unified
    }

    /// Range-check the untyped integer literals an expression may produce
    /// against the type its context gives it: the expression itself, or each
    /// branch of a conditional.
    fn check_literal_ranges(
        &mut self,
        expected: &Type,
        expr: &Expr,
        found: &Type,
        node: &str,
    ) -> bool {
        match expr {
            Expr::Conditional {
                then_value,
                else_value,
                ..
            } => {
                let then_ok = self.check_literal_ranges(expected, then_value, found, node);
                let else_ok = self.check_literal_ranges(expected, else_value, found, node);
                then_ok && else_ok
            }
            // A literal in what is made here has the type its place has:
            // `Pair(300, x)` does not fit a `Pair[i8, str]`.
            Expr::Call { name, args, .. } if self.held_types(name, expected).is_some() => {
                let held = self.held_types(name, expected).unwrap_or_default();
                let literal = |arg: &Expr| {
                    integer_literal_value(arg).is_some() || matches!(arg, Expr::Call { .. })
                };
                let mut fits = true;
                for (ty, arg) in held.iter().zip(args) {
                    if literal(arg) {
                        fits &= self.check_literal_ranges(ty, arg, &Type::Unknown, node);
                    }
                }
                fits
            }
            _ if integer_literal_value(expr).is_some() => self.check_integer_literal_range(
                expected,
                expr,
                &Type::Primitive("$int".to_string()),
                node,
            ),
            _ => self.check_integer_literal_range(expected, expr, found, node),
        }
    }

    /// The types a constructor's arguments have in a value of type `ty`, when
    /// they depend on it: a generic struct's, a tuple's, or those of `Some`,
    /// `Ok`, and `Err`.
    fn held_types(&self, constructor: &str, ty: &Type) -> Option<Vec<Type>> {
        let Type::Generic { name, args } = ty else {
            return None;
        };
        match (constructor, name.as_str()) {
            ("Some", "Option") | ("Ok", "Result") => Some(vec![args.first()?.clone()]),
            ("Err", "Result") => Some(vec![args.get(1)?.clone()]),
            _ if constructor == name => {
                let decl = self.struct_of(ty)?;
                Some(decl.fields.iter().map(|field| field.ty.clone()).collect())
            }
            _ => None,
        }
    }

    /// What a tuple binding's variable holds: its value's type, or unknown
    /// when that has another number of parts, so each part is not reported.
    fn check_tuple_binding(&mut self, binding: &str, ty: &Type, node: &str) -> Type {
        let Some(names) = crate::ast::tuple_names(binding) else {
            return ty.clone();
        };
        let parts = ty.tuple_parts().map_or(1, <[Type]>::len);
        if *ty == Type::Unknown || parts == names.len() {
            return ty.clone();
        }
        self.diagnostics.push(
            Diagnostic::new(
                "tuple_binding_arity",
                node,
                format!(
                    "`{}` binds {} parts, and {} has {}",
                    crate::ast::spell_binding(binding),
                    names.len(),
                    ty.to_human(),
                    if parts == 1 {
                        "one value".to_string()
                    } else {
                        parts.to_string()
                    }
                ),
            )
            .suggest("fix_tuple_binding"),
        );
        Type::Unknown
    }

    /// What is made here holds values: a slice in it could outlive what it
    /// borrows from.
    fn refuse_borrowed_parts(&mut self, made: &str, parts: &[Type], node: &str) {
        for (index, part) in parts.iter().enumerate() {
            if borrow_held_in(part).is_none() {
                continue;
            }
            self.diagnostics.push(
                Diagnostic::new(
                    "reference_not_a_parameter",
                    node,
                    format!(
                        "part {} of {made} is {}, which is borrowed; it holds values, so give it a copy, as `.to_vec()` makes",
                        index + 1,
                        part.to_human()
                    ),
                )
                .suggest("use_owned_type"),
            );
        }
    }

    /// The type of `operand?` from the operand's: the payload of an `Option`
    /// or a `Result`. The `None` or `Err` is returned as it is, so the
    /// enclosing function must return the same kind — and a `Result` the same
    /// error type.
    fn infer_try(&mut self, found: &Type, node: &str) -> Type {
        if *found == Type::Unknown {
            return Type::Unknown;
        }
        let Some(payload) = found.try_payload_type() else {
            self.diagnostics.push(
                Diagnostic::new(
                    "try_operand_type",
                    node,
                    format!("`?` needs an Option or a Result, not {}", found.to_human()),
                )
                .with_types(&Type::Unknown, found)
                .suggest("replace_try_operand"),
            );
            return Type::Unknown;
        };
        if self.lambda_depth > 0 {
            self.diagnostics.push(
                Diagnostic::new(
                    "try_in_closure",
                    node,
                    "`?` returns from the enclosing function, so it cannot appear in a closure",
                )
                .suggest("match_inside_closure"),
            );
            return payload;
        }
        let ret = self.return_type.clone().unwrap_or(Type::Unknown);
        let message = match (found, &ret) {
            (_, Type::Unknown) => None,
            (Type::Generic { name, .. }, Type::Generic { name: ret_name, .. })
                if name == "Option" && ret_name == "Option" =>
            {
                None
            }
            (Type::Generic { name, args }, Type::Generic { name: ret_name, args: ret_args })
                if name == "Result" && ret_name == "Result" =>
            {
                let assignable = match (args.get(1), ret_args.get(1)) {
                    (Some(found), Some(expected)) => is_assignable(expected, found),
                    _ => false,
                };
                (!assignable).then(|| {
                    format!(
                        "`?` returns the Err as it is, so the function's error type must be {}, not {}",
                        args[1].to_human(),
                        ret_args.get(1).map(Type::to_human).unwrap_or_default()
                    )
                })
            }
            (Type::Generic { name, .. }, _) if name == "Option" => Some(format!(
                "`?` on an Option returns None early, so the function must return an Option, not {}",
                ret.to_human()
            )),
            (Type::Generic { args, .. }, _) => Some(format!(
                "`?` on a Result returns its Err early, so the function must return a Result with error type {}, not {}",
                args[1].to_human(),
                ret.to_human()
            )),
            _ => None,
        };
        if let Some(message) = message {
            self.diagnostics.push(
                Diagnostic::new("try_return_mismatch", node, message)
                    .with_types(&ret, found)
                    .suggest("change_return_type"),
            );
        }
        payload
    }

    /// Check each argument label against the name of the parameter (or
    /// field, or capsule input) at its position. A callee whose parameters
    /// have no names — a built-in, a function value, an enum variant — takes
    /// no labels at all.
    fn check_argument_labels(
        &mut self,
        name: &str,
        method: bool,
        labels: &[Option<String>],
        locals: &LocalTypeEnv,
        node: &str,
    ) {
        if labels.iter().all(Option::is_none) {
            return;
        }
        match self.callee_param_names(name, method, locals) {
            CalleeParams::Unresolved => {}
            CalleeParams::Unnamed(what) => self.diagnostics.push(
                Diagnostic::new(
                    "argument_label_unsupported",
                    node,
                    format!("{what} takes no argument labels"),
                )
                .suggest("remove_argument_label"),
            ),
            CalleeParams::Named(names) => {
                for (idx, label) in labels.iter().enumerate() {
                    let (Some(label), Some(expected)) = (label, names.get(idx)) else {
                        // An extra argument is the arity check's to report.
                        continue;
                    };
                    if label == expected {
                        continue;
                    }
                    let mut message = format!(
                        "argument {} of '{name}' is labelled '{label}', but that parameter is '{expected}'",
                        idx + 1
                    );
                    if let Some(other) = names.iter().position(|candidate| candidate == label) {
                        message.push_str(&format!(
                            "; '{label}' is argument {}, and labels do not reorder arguments",
                            other + 1
                        ));
                    }
                    self.diagnostics.push(
                        Diagnostic::new("argument_label_mismatch", node, message)
                            .suggest("fix_argument_label"),
                    );
                }
            }
        }
    }

    /// The names of a callee's parameters in order, resolved in the same
    /// order the call itself is: built-ins, trait methods, function values,
    /// enum variants, struct constructors, capsules, then functions.
    fn callee_param_names(&self, name: &str, method: bool, locals: &LocalTypeEnv) -> CalleeParams {
        if let Some((trait_name, method_name)) = name.split_once("::") {
            if let Some(method) = self
                .program
                .traits()
                .find(|decl| decl.name == trait_name)
                .and_then(|decl| {
                    decl.methods
                        .iter()
                        .find(|method| method.name == method_name)
                })
            {
                return CalleeParams::Named(
                    method
                        .params
                        .iter()
                        .map(|param| param.name.clone())
                        .collect(),
                );
            }
        }
        if is_builtin_call(name) {
            return CalleeParams::Unnamed(format!("the built-in '{name}'"));
        }
        if locals.get(name).is_some() {
            return CalleeParams::Unnamed(format!("the function value '{name}'"));
        }
        if name.contains("::") {
            return CalleeParams::Unnamed(format!("the variant '{name}'"));
        }
        if let Some(decl) = self.type_env.structs.get(name) {
            return CalleeParams::Named(
                decl.fields.iter().map(|field| field.name.clone()).collect(),
            );
        }
        if let Some(capsule) = self.program.capsules().find(|capsule| capsule.name == name) {
            return CalleeParams::Named(
                capsule
                    .inputs
                    .iter()
                    .map(|input| input.name.clone())
                    .collect(),
            );
        }
        if let Some(function) = self.type_env.functions.get(name) {
            return CalleeParams::Named(
                function
                    .params
                    .iter()
                    .map(|param| param.name.clone())
                    .collect(),
            );
        }
        // A method call that reaches nothing else may name a trait's method.
        if method {
            if let [trait_name] = self.program.traits_requiring(name).as_slice() {
                return self.callee_param_names(&format!("{trait_name}::{name}"), false, locals);
            }
        }
        CalleeParams::Unresolved
    }

    /// Whether `.name`, without parentheses, reads something on a value of
    /// this type: the `len` of a list, string, or map, or a struct's field.
    fn has_property(&self, ty: &Type, name: &str) -> bool {
        let len_container = matches!(ty, Type::Slice { .. } | Type::Array { .. })
            || matches!(ty, Type::Generic { name, .. } if name == "Vec" || name == "Map")
            || matches!(ty, Type::Primitive(name) if name == "str");
        (name == "len" && len_container) || self.field_type(ty, name).is_some()
    }

    fn infer_trait_method_call(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let (trait_name, method_name) = name.split_once("::")?;
        let decl = self.program.traits().find(|decl| decl.name == trait_name)?;
        let Some(method) = decl
            .methods
            .iter()
            .find(|method| method.name == method_name)
            .cloned()
        else {
            self.diagnostics.push(
                Diagnostic::new(
                    "unknown_trait_method_call",
                    node,
                    format!("trait '{trait_name}' has no required method '{method_name}'"),
                )
                .suggest("choose_a_required_trait_method"),
            );
            for arg in args {
                self.infer_expr(arg, locals, node);
            }
            return Some(Type::Unknown);
        };

        let found_types = args
            .iter()
            .map(|arg| self.infer_expr(arg, locals, node))
            .collect::<Vec<_>>();
        if args.len() != method.params.len() {
            self.diagnostics.push(
                Diagnostic::new(
                    "trait_method_arity",
                    node,
                    format!(
                        "trait method '{name}' expects {} argument(s)",
                        method.params.len()
                    ),
                )
                .suggest("fix_call_arguments"),
            );
        }

        let self_param = "Self".to_string();
        let mut type_params = vec![self_param.clone()];
        let mut bindings = HashMap::new();
        for (param, found) in method.params.iter().zip(&found_types) {
            unify_type_params(&param.ty, found, &type_params, &mut bindings);
        }
        let Some(self_ty) = bindings.get(&self_param).cloned() else {
            self.diagnostics.push(
                Diagnostic::new(
                    "unresolved_trait_self",
                    node,
                    format!("trait method call '{name}' cannot infer Self from its arguments"),
                )
                .suggest("pass_a_self_typed_argument"),
            );
            return Some(Type::Unknown);
        };

        if let Some((implementation, impl_bindings)) =
            self.program.trait_impls().find_map(|implementation| {
                (implementation.trait_name == trait_name)
                    .then(|| {
                        trait_impl_bindings(
                            implementation,
                            &self_ty,
                            locals,
                            self.program,
                            &mut BTreeSet::new(),
                        )
                        .map(|bindings| (implementation, bindings))
                    })
                    .flatten()
            })
        {
            for type_param in &implementation.type_params {
                type_params.push(type_param.clone());
                if let Some(binding) = impl_bindings.get(type_param) {
                    bindings.insert(type_param.clone(), binding.clone());
                }
            }
            for binding in &implementation.associated_types {
                if !decl
                    .associated_types
                    .iter()
                    .any(|item| item.name == binding.name)
                {
                    continue;
                }
                let projection = format!("Self::{}", binding.name);
                let resolved = substitute_type_params(&binding.ty, &type_params, &bindings);
                type_params.push(projection.clone());
                bindings.insert(projection, resolved);
            }
        }

        if !type_satisfies_trait(
            &self_ty,
            trait_name,
            locals,
            self.program,
            &mut BTreeSet::new(),
        ) {
            self.diagnostics.push(
                Diagnostic::new(
                    "trait_method_bound_not_satisfied",
                    node,
                    format!(
                        "type '{}' does not implement trait '{trait_name}' required by '{name}'",
                        self_ty.to_human()
                    ),
                )
                .with_types(&Type::Named(trait_name.to_string()), &self_ty)
                .suggest("add_trait_bound_or_impl"),
            );
        }

        for ((param, arg), found) in method.params.iter().zip(args).zip(&found_types) {
            let expected = substitute_type_params(&param.ty, &type_params, &bindings);
            let expected = expose_trait_associated_projections(&expected, trait_name, &self_ty);
            let expected = self.normalize_associated_type_projections(&expected, locals);
            self.check_expr_assignable(
                &expected,
                arg,
                found,
                node,
                TypeDiagnostic::new(
                    "trait_method_arg_type",
                    format!(
                        "argument '{}' to trait method '{name}' has wrong type",
                        param.name
                    ),
                    &["insert_explicit_cast", "replace_call_argument"],
                ),
            );
        }
        let resolved = substitute_type_params(&method.ret, &type_params, &bindings);
        let resolved = expose_trait_associated_projections(&resolved, trait_name, &self_ty);
        Some(self.normalize_associated_type_projections(&resolved, locals))
    }

    fn validate_associated_type_projections(
        &mut self,
        ty: &Type,
        locals: &LocalTypeEnv,
        node: &str,
    ) {
        if let Some((trait_name, item_name, subject)) = ty.associated_projection_parts() {
            self.validate_associated_type_projections(subject, locals, node);
            let Some(trait_decl) = self.program.traits().find(|decl| decl.name == trait_name)
            else {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_projection_trait",
                        node,
                        format!(
                            "associated-type projection references unknown trait '{trait_name}'"
                        ),
                    )
                    .suggest("replace_projection_trait"),
                );
                return;
            };
            if !trait_decl
                .associated_types
                .iter()
                .any(|item| item.name == item_name)
            {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_associated_type_projection",
                        node,
                        format!("trait '{trait_name}' has no associated type '{item_name}'"),
                    )
                    .suggest("replace_associated_type_name"),
                );
                return;
            }
            if matches!(subject, Type::Named(name) if locals.is_type_param(name) && locals.has_trait_bound(name, trait_name))
                || self
                    .resolve_associated_type_projection(trait_name, item_name, subject, locals)
                    .is_some()
            {
                return;
            }
            self.diagnostics.push(
                Diagnostic::new(
                    "associated_type_impl_missing",
                    node,
                    format!(
                        "associated type '{trait_name}::{item_name}' has no applicable implementation for '{}'",
                        subject.to_human()
                    ),
                )
                .with_types(ty, subject)
                .suggest("add_trait_bound_or_impl"),
            );
            return;
        }
        match ty {
            Type::Generic { args, .. } => {
                for arg in args {
                    self.validate_associated_type_projections(arg, locals, node);
                }
            }
            Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
                self.validate_associated_type_projections(elem, locals, node)
            }
            Type::Bool | Type::Primitive(_) | Type::Named(_) | Type::Void | Type::Unknown => {}
        }
    }

    fn normalize_associated_type_projections(&self, ty: &Type, locals: &LocalTypeEnv) -> Type {
        self.normalize_associated_type_projections_inner(ty, locals, &mut BTreeSet::new())
    }

    fn normalize_associated_type_projections_inner(
        &self,
        ty: &Type,
        locals: &LocalTypeEnv,
        visiting: &mut BTreeSet<String>,
    ) -> Type {
        if let Some((trait_name, item_name, subject)) = ty.associated_projection_parts() {
            let subject =
                self.normalize_associated_type_projections_inner(subject, locals, visiting);
            if matches!(&subject, Type::Named(name) if locals.is_type_param(name) && locals.has_trait_bound(name, trait_name))
            {
                return Type::Generic {
                    name: format!("{trait_name}::{item_name}"),
                    args: vec![subject],
                };
            }
            let key = format!("{trait_name}::{item_name}[{}]", subject.to_agent());
            if !visiting.insert(key.clone()) {
                return Type::Generic {
                    name: format!("{trait_name}::{item_name}"),
                    args: vec![subject],
                };
            }
            if let Some(resolved) =
                self.resolve_associated_type_projection(trait_name, item_name, &subject, locals)
            {
                let normalized =
                    self.normalize_associated_type_projections_inner(&resolved, locals, visiting);
                visiting.remove(&key);
                return normalized;
            }
            visiting.remove(&key);
            return Type::Generic {
                name: format!("{trait_name}::{item_name}"),
                args: vec![subject],
            };
        }
        match ty {
            Type::Generic { name, args } => Type::Generic {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|arg| {
                        self.normalize_associated_type_projections_inner(arg, locals, visiting)
                    })
                    .collect(),
            },
            Type::Array { elem, len } => Type::Array {
                elem: Box::new(
                    self.normalize_associated_type_projections_inner(elem, locals, visiting),
                ),
                len: *len,
            },
            Type::Slice { mutable, elem } => Type::Slice {
                mutable: *mutable,
                elem: Box::new(
                    self.normalize_associated_type_projections_inner(elem, locals, visiting),
                ),
            },
            Type::Pointer { mutable, elem } => Type::Pointer {
                mutable: *mutable,
                elem: Box::new(
                    self.normalize_associated_type_projections_inner(elem, locals, visiting),
                ),
            },
            other => other.clone(),
        }
    }

    fn resolve_associated_type_projection(
        &self,
        trait_name: &str,
        item_name: &str,
        subject: &Type,
        locals: &LocalTypeEnv,
    ) -> Option<Type> {
        let (implementation, impl_bindings) =
            self.program.trait_impls().find_map(|implementation| {
                (implementation.trait_name == trait_name)
                    .then(|| {
                        trait_impl_bindings(
                            implementation,
                            subject,
                            locals,
                            self.program,
                            &mut BTreeSet::new(),
                        )
                        .map(|bindings| (implementation, bindings))
                    })
                    .flatten()
            })?;
        let binding = implementation
            .associated_types
            .iter()
            .find(|binding| binding.name == item_name)?;
        let mut type_params = implementation.type_params.clone();
        let mut bindings = impl_bindings;
        type_params.push("Self".to_string());
        bindings.insert("Self".to_string(), subject.clone());
        Some(substitute_type_params(&binding.ty, &type_params, &bindings))
    }

    fn check_expr_assignable(
        &mut self,
        expected: &Type,
        expr: &Expr,
        found: &Type,
        node: &str,
        diagnostic: TypeDiagnostic<'_>,
    ) -> bool {
        if let Expr::Array(items) = expr {
            if let Some(verdict) = self.check_array_literal_against(expected, items, found, node) {
                return verdict;
            }
        }
        let empty_locals = LocalTypeEnv::default();
        let normalized_expected =
            self.normalize_associated_type_projections(expected, &empty_locals);
        let normalized_found = self.normalize_associated_type_projections(found, &empty_locals);
        if !is_assignable(&normalized_expected, &normalized_found) {
            // Integers of two widths are never mixed silently; the fix is a
            // checked conversion, so the message writes it.
            let message = match (&normalized_expected, &normalized_found) {
                (Type::Primitive(want), Type::Primitive(have))
                    if crate::ast::is_integer_name(want)
                        && crate::ast::is_integer_name(have)
                        && !want.starts_with('$')
                        && !have.starts_with('$')
                        && !diagnostic.message.contains("convert") =>
                {
                    format!(
                        "{}; convert with `{want}({})`",
                        diagnostic.message,
                        crate::format::format_expr(expr)
                    )
                }
                _ => diagnostic.message,
            };
            self.push_type_diagnostic(
                diagnostic.code,
                node,
                message,
                &normalized_expected,
                &normalized_found,
                diagnostic.suggestions,
            );
            return false;
        }
        self.check_literal_ranges(expected, expr, found, node)
    }

    /// The type of a list literal from its elements alone: `Vec[T]`, where
    /// every element agrees on `T`.
    ///
    /// An untyped number (`$int`, `$float`) takes the type of the first element
    /// that fixes one, so `[1, x]` with `x: i64` is a `Vec[i64]`. Elements that
    /// genuinely disagree are reported here, once, and the element type becomes
    /// `Unknown` so the context check does not report the same thing again. An
    /// empty literal is `Vec[Unknown]`: its context decides what it holds.
    fn infer_array_literal(&mut self, items: &[Expr], locals: &LocalTypeEnv, node: &str) -> Type {
        let element = self.infer_literal_items(items, locals, node, ("list element", "elements"));
        Type::Generic {
            name: "Vec".to_string(),
            args: vec![element],
        }
    }

    /// The one type a literal's items agree on, a list's elements or a map
    /// literal's keys or values; `words` names one item and all of them in
    /// the message for a disagreement. `Unknown` when they disagree or there
    /// are none.
    fn infer_literal_items(
        &mut self,
        items: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
        words: (&str, &str),
    ) -> Type {
        let mut element: Option<Type> = None;
        let mut disagreed = false;
        for (index, item) in items.iter().enumerate() {
            let found = self.infer_expr(item, locals, node);
            element = match element {
                None => Some(found),
                Some(current) => match unify_list_element(&current, &found) {
                    Some(unified) => Some(unified),
                    None => {
                        if !disagreed {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    "array_element_type_mismatch",
                                    node,
                                    format!(
                                        "{} {index} has type {}, but the {} before it are {}",
                                        words.0,
                                        describe_list_element(&found),
                                        words.1,
                                        describe_list_element(&current)
                                    ),
                                )
                                .with_types(&current, &found)
                                .suggest("insert_explicit_cast"),
                            );
                        }
                        disagreed = true;
                        Some(current)
                    }
                },
            };
        }
        if disagreed {
            Type::Unknown
        } else {
            element.unwrap_or(Type::Unknown)
        }
    }

    /// Check a list literal against the type its context expects.
    ///
    /// Answers `None` when the context is not a list type, so the general rule
    /// applies. Otherwise the literal *is* the expected type if its element
    /// type fits: a `Vec[T]`, a fixed `[T; N]` whose length must match, or a
    /// shared `&[T]` lent for the expression. Integer elements are still range
    /// checked one by one, so `300` in a `Vec[u8]` is caught where it is.
    fn check_array_literal_against(
        &mut self,
        expected: &Type,
        items: &[Expr],
        found: &Type,
        node: &str,
    ) -> Option<bool> {
        let (element, length) = match expected {
            Type::Generic { name, args } if name == "Vec" && args.len() == 1 => (&args[0], None),
            Type::Array { elem, len } => (elem.as_ref(), Some(*len)),
            Type::Slice {
                mutable: false,
                elem,
            } => (elem.as_ref(), None),
            _ => return None,
        };
        let mut ok = true;
        if let Some(len) = length {
            if items.len() != len {
                self.diagnostics.push(
                    Diagnostic::new(
                        "array_literal_length_mismatch",
                        node,
                        format!(
                            "a [{}; {len}] needs {len} elements, and this list has {}",
                            element.to_human(),
                            items.len()
                        ),
                    )
                    .with_types(expected, found)
                    .suggest("fix_list_length"),
                );
                ok = false;
            }
        }
        let found_element = match found {
            Type::Generic { name, args } if name == "Vec" && args.len() == 1 => &args[0],
            _ => &Type::Unknown,
        };
        if !is_assignable(element, found_element) {
            self.push_type_diagnostic(
                "type_mismatch",
                node,
                format!(
                    "a list of {} cannot be a {}",
                    describe_list_element(found_element),
                    expected.to_human()
                ),
                expected,
                found,
                &["insert_explicit_cast", "replace_local_type"],
            );
            return Some(false);
        }
        for item in items {
            let item_found = if integer_literal_value(item).is_some() {
                Type::Primitive("$int".to_string())
            } else {
                found_element.clone()
            };
            ok &= self.check_integer_literal_range(element, item, &item_found, node);
        }
        Some(ok)
    }

    fn check_integer_literal_range(
        &mut self,
        expected: &Type,
        expr: &Expr,
        found: &Type,
        node: &str,
    ) -> bool {
        let Some(value) = integer_literal_value(expr) else {
            return true;
        };
        let Some((min, max)) = integer_bounds(expected) else {
            return true;
        };
        if value < min || value > max {
            self.diagnostics.push(
                Diagnostic::new(
                    "integer_literal_out_of_range",
                    node,
                    format!(
                        "integer literal {value} is outside the range {min}..{max} for {}",
                        expected.to_agent()
                    ),
                )
                .with_types(expected, found)
                .suggest("replace_literal")
                .suggest("change_destination_type"),
            );
            false
        } else {
            true
        }
    }

    fn push_type_diagnostic(
        &mut self,
        code: &str,
        node: &str,
        message: impl Into<String>,
        expected: &Type,
        found: &Type,
        suggestions: &[&str],
    ) {
        let mut diagnostic = Diagnostic::new(code, node, message).with_types(expected, found);
        for suggestion in suggestions {
            diagnostic = diagnostic.suggest(suggestion);
        }
        self.diagnostics.push(diagnostic);
    }

    fn check_safety_function(&mut self, function: &FunctionDecl) {
        let mut env = OwnershipEnv::for_function(function);
        let projection_locals = LocalTypeEnv::for_function(function);
        for binding in env.bindings.values_mut() {
            binding.ty =
                self.normalize_associated_type_projections(&binding.ty, &projection_locals);
        }
        let ret = self.normalize_associated_type_projections(&function.ret, &projection_locals);
        self.check_safety_body(&function.body, &ret, &mut env, function, &BTreeSet::new());
    }

    /// References held where they could outlive the call they were lent for,
    /// and trait methods that would change what they are lent.
    fn check_declared_lending(&mut self) {
        for decl in self.program.structs() {
            for field in &decl.fields {
                let place = format!("'{}.{}'", decl.name, field.name);
                self.refuse_stored_reference(&field.ty, &place, &decl.id);
                self.refuse_held_slice(&field.ty, &place, &decl.id);
            }
        }
        for decl in self.program.enums() {
            for variant in &decl.variants {
                if let Some(payload) = &variant.payload {
                    let place = format!("'{}::{}'", decl.name, variant.name);
                    self.refuse_stored_reference(payload, &place, &decl.id);
                    self.refuse_held_slice(payload, &place, &decl.id);
                }
            }
        }
        for decl in self.program.traits() {
            for method in &decl.methods {
                if method.params.iter().any(|param| param.lent == Lent::Change) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "trait_method_lends_to_change",
                            &decl.id,
                            format!(
                                "'{}::{}' takes `&mut`, which a trait's method cannot yet; take `&` or the value, and return what changed",
                                decl.name, method.name
                            ),
                        )
                        .suggest("return_changed_value"),
                    );
                }
            }
        }
    }

    fn check_effects(&mut self) {
        for report in analyze_effects(self.program) {
            for effect in &report.invalid {
                self.diagnostics.push(
                    Diagnostic::new(
                        "unknown_effect",
                        &report.id,
                        format!("effect '{effect}' is not part of the v1 effect vocabulary"),
                    )
                    .with_types(
                        &Type::Named("known_effect".to_string()),
                        &Type::Named(effect.clone()),
                    )
                    .suggest("replace_effect_name"),
                );
            }
            for effect in &report.missing {
                // What is missing is a declaration, not a value of some type,
                // so only the expected effect is named.
                let mut diagnostic = Diagnostic::new(
                    "undeclared_effect",
                    &report.id,
                    format!("effect '{effect}' is inferred but not declared"),
                )
                .suggest("add_effect_declaration");
                diagnostic.expected = Some(effect.clone());
                self.diagnostics.push(diagnostic);
            }
            for effect in report.declared.iter().chain(report.inferred.iter()) {
                if !report.unsafe_fn && effect_requires_unsafe(effect) {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "unsafe_effect_requires_unsafe",
                            &report.id,
                            format!("effect '{effect}' requires unsafe function boundary"),
                        )
                        .with_types(
                            &Type::Named("unsafe_fn".to_string()),
                            &Type::Named("safe_fn".to_string()),
                        )
                        .suggest("mark_function_unsafe")
                        .suggest("replace_raw_memory_effect"),
                    );
                }
            }
        }
    }

    fn check_safety_body(
        &mut self,
        body: &[Stmt],
        ret: &Type,
        env: &mut OwnershipEnv,
        function: &FunctionDecl,
        outer_future_uses: &BTreeSet<String>,
    ) {
        for (idx, stmt) in body.iter().enumerate() {
            let mut future_uses = collect_stmt_var_reads(&body[idx + 1..]);
            future_uses.extend(outer_future_uses.iter().cloned());
            self.check_safety_stmt(stmt, ret, env, function, &future_uses);
        }
    }

    fn check_safety_stmt(
        &mut self,
        stmt: &Stmt,
        ret: &Type,
        env: &mut OwnershipEnv,
        function: &FunctionDecl,
        future_uses: &BTreeSet<String>,
    ) {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                let expr_ty = self.safety_expr_type(expr, env);
                let binding_ty = ty
                    .as_ref()
                    .map(|ty| self.normalize_safety_type(ty))
                    .unwrap_or(expr_ty);
                let value_use = if self.moves_into_type(&binding_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(expr, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(expr, env, function, &function.id, value_use, liveness);
                let carries_borrow = type_contains_borrow(&binding_ty);
                let origin = if carries_borrow {
                    self.reference_origin(expr, env)
                } else {
                    ReferenceOrigin::Local
                };
                let borrow_root = if carries_borrow {
                    self.borrow_root(expr, env)
                } else {
                    None
                };
                let borrow_place = if carries_borrow {
                    self.borrow_place(expr, env)
                } else {
                    None
                };
                let borrow_parent = if is_borrow_type(&binding_ty) {
                    self.borrow_parent(expr, env)
                } else {
                    None
                };
                env.insert(
                    name.clone(),
                    binding_ty,
                    origin,
                    borrow_root,
                    borrow_place,
                    borrow_parent,
                );
            }
            Stmt::Return(Some(expr)) => {
                self.check_return_reference_safety(ret, expr, env, function);
                let value_use = if self.moves_into_type(ret) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(expr, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(expr, env, function, &function.id, value_use, liveness);
            }
            Stmt::Return(None) | Stmt::Break | Stmt::Continue => {}
            Stmt::Require(expr) => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(expr, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    expr,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(cond, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    cond,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                // Both branches are checked; their moves and borrows are merged
                // conservatively into the parent so a value moved in either
                // branch is treated as possibly-moved afterward (sound join).
                let mut then_env = env.clone();
                self.check_safety_body(then_body, ret, &mut then_env, function, future_uses);
                let mut else_env = env.clone();
                self.check_safety_body(else_body, ret, &mut else_env, function, future_uses);
                env.merge_moved_from(&then_env);
                env.merge_branch_borrows_from(&then_env);
                env.merge_moved_from(&else_env);
                env.merge_branch_borrows_from(&else_env);
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(start, &mut current_uses);
                collect_expr_var_reads(end, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    start,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                self.check_expr_ownership(
                    end,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                let mut loop_env = env.clone();
                loop_env.insert(
                    var.clone(),
                    Type::loop_counter(var_ty.as_ref()),
                    ReferenceOrigin::Local,
                    None,
                    None,
                    None,
                );
                let outer_bindings = env.bindings.keys().cloned().collect::<BTreeSet<_>>();
                let mut loop_future_uses = future_uses.clone();
                let mut loop_carried_uses = collect_stmt_var_reads(body);
                loop_carried_uses.retain(|name| outer_bindings.contains(name));
                loop_future_uses.extend(loop_carried_uses);
                self.check_safety_body(body, ret, &mut loop_env, function, &loop_future_uses);
                env.merge_moved_from(&loop_env);
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(iterable, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    iterable,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                // Each element is bound the way `iterable[i]` would bind it, so a
                // borrowed element keeps the collection's origin and borrow root.
                // A map's key and value are bound the same way from the map; a
                // list's position is a fresh `usize`.
                let element = Expr::Index {
                    base: Box::new(iterable.clone()),
                    index: Box::new(Expr::Var(var.clone())),
                };
                let mut loop_env = env.clone();
                let bindings = match map_entry_types(&self.safety_expr_type(iterable, env)) {
                    Some((key_ty, value_ty)) => key
                        .iter()
                        .map(|key| (key, key_ty.clone()))
                        .chain([(var, value_ty)])
                        .collect::<Vec<_>>(),
                    None => {
                        if let Some(key) = key {
                            loop_env.insert(
                                key.clone(),
                                Type::Primitive("usize".to_string()),
                                ReferenceOrigin::Local,
                                None,
                                None,
                                None,
                            );
                        }
                        vec![(var, self.safety_expr_type(&element, env))]
                    }
                };
                for (name, ty) in bindings {
                    let carries_borrow = type_contains_borrow(&ty);
                    let origin = if carries_borrow {
                        self.reference_origin(iterable, env)
                    } else {
                        ReferenceOrigin::Local
                    };
                    let borrow_root = if carries_borrow {
                        self.borrow_root(&element, env)
                    } else {
                        None
                    };
                    let borrow_place = if carries_borrow {
                        self.borrow_place(&element, env)
                    } else {
                        None
                    };
                    let borrow_parent = if is_borrow_type(&ty) {
                        self.borrow_parent(&element, env)
                    } else {
                        None
                    };
                    loop_env.insert(
                        name.clone(),
                        ty,
                        origin,
                        borrow_root,
                        borrow_place,
                        borrow_parent,
                    );
                }
                let outer_bindings = env.bindings.keys().cloned().collect::<BTreeSet<_>>();
                let mut loop_future_uses = future_uses.clone();
                let mut loop_carried_uses = collect_stmt_var_reads(body);
                loop_carried_uses.retain(|name| outer_bindings.contains(name));
                loop_future_uses.extend(loop_carried_uses);
                self.check_safety_body(body, ret, &mut loop_env, function, &loop_future_uses);
                env.merge_moved_from(&loop_env);
            }
            Stmt::While { cond, body } => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(cond, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    cond,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                let mut loop_env = env.clone();
                let outer_bindings = env.bindings.keys().cloned().collect::<BTreeSet<_>>();
                let mut loop_future_uses = future_uses.clone();
                // Both the body's reads and the re-evaluated condition's reads
                // are loop-carried, so a move of a value needed next iteration
                // is caught.
                let mut loop_carried_uses = collect_stmt_var_reads(body);
                collect_expr_var_reads(cond, &mut loop_carried_uses);
                loop_carried_uses.retain(|name| outer_bindings.contains(name));
                loop_future_uses.extend(loop_carried_uses);
                self.check_safety_body(body, ret, &mut loop_env, function, &loop_future_uses);
                env.merge_moved_from(&loop_env);
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(scrutinee, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    scrutinee,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
                // Each arm is checked from a pristine snapshot; the moves and
                // borrows of every arm merge conservatively into the parent
                // (sound N-way join, generalizing the two-branch `if`).
                let scrut_ty = self.safety_expr_type(scrutinee, env);
                let enum_decl = match &scrut_ty {
                    Type::Named(name) => self.program.enums().find(|e| &e.name == name),
                    _ => None,
                };
                let base_env = env.clone();
                for arm in arms {
                    let mut arm_env = base_env.clone();
                    // A payload binding is a fresh owned local in the arm, so
                    // ownership tracking catches misuse of a moved payload.
                    if let Pattern::Variant {
                        path,
                        binding: Some(name),
                    } = &arm.pattern
                    {
                        let variant_name = path.rsplit("::").next().unwrap_or("");
                        let builtin_payload =
                            builtin_variants(&scrut_ty).and_then(|(_, variants)| {
                                variants
                                    .into_iter()
                                    .find(|(name, _)| *name == path.as_str())
                                    .and_then(|(_, payload)| payload)
                            });
                        if let Some(payload) = enum_decl
                            .and_then(|decl| {
                                decl.variants
                                    .iter()
                                    .find(|v| v.name == variant_name)
                                    .and_then(|v| v.payload.clone())
                            })
                            .or(builtin_payload)
                        {
                            arm_env.insert(
                                name.clone(),
                                payload,
                                ReferenceOrigin::Local,
                                None,
                                None,
                                None,
                            );
                        }
                    }
                    self.check_safety_body(&arm.body, ret, &mut arm_env, function, future_uses);
                    env.merge_moved_from(&arm_env);
                    env.merge_branch_borrows_from(&arm_env);
                }
            }
            Stmt::Assign { target, expr, .. } => {
                let expected = self.safety_expr_type(target, env);
                let value_use = if self.moves_into_type(&expected) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(expr, &mut current_uses);
                collect_assignment_target_reads(target, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(expr, env, function, &function.id, value_use, liveness);
                self.check_lvalue_safety(target, env, function, &function.id, liveness);
                if let Expr::Var(name) = target {
                    let carries_borrow = type_contains_borrow(&expected);
                    let origin = if carries_borrow {
                        self.reference_origin(expr, env)
                    } else {
                        ReferenceOrigin::Local
                    };
                    let borrow_root = if carries_borrow {
                        self.borrow_root(expr, env)
                    } else {
                        None
                    };
                    let borrow_place = if carries_borrow {
                        self.borrow_place(expr, env)
                    } else {
                        None
                    };
                    let borrow_parent = if is_borrow_type(&expected) {
                        self.borrow_parent(expr, env)
                    } else {
                        None
                    };
                    env.mark_initialized(name, origin, borrow_root, borrow_place, borrow_parent);
                } else if let Some((root, path)) = move_path(target) {
                    env.mark_path_initialized(&root, &path);
                }
            }
            Stmt::Expr(expr) => {
                let mut current_uses = BTreeSet::new();
                collect_expr_var_reads(expr, &mut current_uses);
                let liveness = BorrowLiveness {
                    current: &current_uses,
                    future: future_uses,
                };
                self.check_expr_ownership(
                    expr,
                    env,
                    function,
                    &function.id,
                    ValueUse::Read,
                    liveness,
                );
            }
            Stmt::Asm(asm) => {
                for output in &asm.outputs {
                    env.insert(
                        output.value.clone(),
                        Type::Unknown,
                        ReferenceOrigin::Unknown,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
    }

    fn check_expr_ownership(
        &mut self,
        expr: &Expr,
        env: &mut OwnershipEnv,
        function: &FunctionDecl,
        node: &str,
        value_use: ValueUse,
        liveness: BorrowLiveness<'_>,
    ) {
        match expr {
            Expr::Lambda { body, .. } => {
                // Captured free variables are read (copied) at creation.
                self.check_expr_ownership(body, env, function, node, ValueUse::Read, liveness);
            }
            Expr::Int(_)
            | Expr::Float(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::TraitConst { .. } => {}
            Expr::Var(name) => {
                self.check_move_path_available(name, &[], env, node);
                if value_use == ValueUse::Move {
                    if let Some(binding) = env.get(name) {
                        if self.moves_into_type(&binding.ty)
                            && !self.gives_away_what_is_lent(name, &[], env, node)
                        {
                            env.mark_moved(name);
                        }
                    }
                }
            }
            Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => {
                self.check_expr_ownership(expr, env, function, node, ValueUse::Read, liveness);
            }
            // `x?` hands on the payload of `x` itself, so it is used the way the `?`
            // expression is: moving the payload moves the operand.
            Expr::Try(expr) => {
                self.check_expr_ownership(expr, env, function, node, value_use, liveness);
            }
            Expr::Binary { left, right, .. } => {
                self.check_expr_ownership(left, env, function, node, ValueUse::Read, liveness);
                self.check_expr_ownership(right, env, function, node, ValueUse::Read, liveness);
            }
            // Only one branch runs: each is checked from the same state, and a value
            // moved in either counts as moved afterwards, as after an `if` statement.
            Expr::Conditional {
                cond,
                then_value,
                else_value,
            } => {
                self.check_expr_ownership(cond, env, function, node, ValueUse::Read, liveness);
                let mut then_env = env.clone();
                self.check_expr_ownership(
                    then_value,
                    &mut then_env,
                    function,
                    node,
                    value_use,
                    liveness,
                );
                let mut else_env = env.clone();
                self.check_expr_ownership(
                    else_value,
                    &mut else_env,
                    function,
                    node,
                    value_use,
                    liveness,
                );
                env.merge_moved_from(&then_env);
                env.merge_branch_borrows_from(&then_env);
                env.merge_moved_from(&else_env);
                env.merge_branch_borrows_from(&else_env);
            }
            // Each element is moved into the list, as a call argument is moved into
            // its callee: a non-copy value cannot be used again once listed.
            Expr::Array(items) => {
                for item in items {
                    let item_ty = self.safety_expr_type(item, env);
                    let item_use = if self.moves_into_type(&item_ty) {
                        ValueUse::Move
                    } else {
                        ValueUse::Read
                    };
                    self.check_expr_ownership(item, env, function, node, item_use, liveness);
                }
            }
            // Each value is read to render it; none is moved into the text.
            Expr::FormatString { values, .. } => {
                for value in values {
                    self.check_expr_ownership(value, env, function, node, ValueUse::Read, liveness);
                }
            }
            Expr::Call { name, args, .. } => {
                self.check_call_ownership(name, args, env, function, node, liveness);
            }
            Expr::Field { base, .. } => {
                if let Some((root, path)) = move_path(expr) {
                    self.check_move_path_available(&root, &path, env, node);
                    if value_use == ValueUse::Move {
                        let field_ty = self.safety_expr_type(expr, env);
                        if self.moves_into_type(&field_ty)
                            && !self.gives_away_what_is_lent(&root, &path, env, node)
                        {
                            env.mark_path_moved(&root, &path);
                        }
                    }
                } else {
                    self.check_expr_ownership(base, env, function, node, ValueUse::Read, liveness);
                }
            }
            Expr::Index { base, index } => {
                self.check_raw_pointer_index(base, env, function, node);
                self.check_expr_ownership(base, env, function, node, ValueUse::Read, liveness);
                self.check_expr_ownership(index, env, function, node, ValueUse::Read, liveness);
            }
            Expr::SliceRange { base, start, end } => {
                self.check_expr_ownership(base, env, function, node, ValueUse::Read, liveness);
                self.check_expr_ownership(start, env, function, node, ValueUse::Read, liveness);
                self.check_expr_ownership(end, env, function, node, ValueUse::Read, liveness);
            }
        }
    }

    fn check_call_ownership(
        &mut self,
        name: &str,
        args: &[Expr],
        env: &mut OwnershipEnv,
        function: &FunctionDecl,
        node: &str,
        liveness: BorrowLiveness<'_>,
    ) {
        if env
            .get(name)
            .map(|binding| is_affine_function_type(&binding.ty))
            .unwrap_or(false)
        {
            self.check_move_path_available(name, &[], env, node);
            env.mark_moved(name);
        }
        let arg_types = args
            .iter()
            .map(|arg| self.safety_expr_type(arg, env))
            .collect::<Vec<_>>();
        let callee_effects = self
            .type_env
            .functions
            .get(name)
            .map(|callee| callee.effects.clone())
            .unwrap_or_default();
        if let Some(reason) =
            secret_call_violation(name, &arg_types, &callee_effects, function.unsafe_fn)
        {
            self.diagnostics.push(
                Diagnostic::new(
                    "secret_leak",
                    node,
                    format!("secret value passed to '{name}' would {reason}"),
                )
                .with_types(
                    &Type::Named("secret-safe API".to_string()),
                    &Type::Named("secret sink".to_string()),
                )
                .suggest("use_approved_crypto_api")
                .suggest("mark_function_unsafe_for_secret_export"),
            );
        }

        if is_cpu_feature_probe(name) || name == "aligned" {
            for arg in args {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if matches!(name, "task_spawn" | "task_spawn_parked") {
            if let Some(callable) = args.first() {
                let callable_ty = self.safety_expr_type(callable, env);
                let value_use = if is_affine_function_type(&callable_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(callable, env, function, node, value_use, liveness);
            }
            if let Some(input) = args.get(1) {
                let input_ty = self.safety_expr_type(input, env);
                let value_use = if self.moves_into_type(&input_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(input, env, function, node, value_use, liveness);
            }
            return;
        }

        if name == "task_then" {
            if let Some(task) = args.first() {
                self.check_expr_ownership(task, env, function, node, ValueUse::Move, liveness);
            }
            if let Some(callable) = args.get(1) {
                let callable_ty = self.safety_expr_type(callable, env);
                let value_use = if is_affine_function_type(&callable_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(callable, env, function, node, value_use, liveness);
            }
            return;
        }

        if name == "task_wait_on" {
            if let Some(task) = args.first() {
                self.check_expr_ownership(task, env, function, node, ValueUse::Move, liveness);
            }
            if let Some(token) = args.get(1) {
                self.check_expr_ownership(token, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if name == "task_wait" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(task) = args.get(1) {
                self.check_expr_ownership(task, env, function, node, ValueUse::Move, liveness);
            }
            return;
        }

        if name == "task_race" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(tasks) = args.get(1) {
                self.check_expr_ownership(tasks, env, function, node, ValueUse::Move, liveness);
            }
            return;
        }

        if name == "task_timeout" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(task) = args.get(1) {
                self.check_expr_ownership(task, env, function, node, ValueUse::Move, liveness);
            }
            if let Some(delay) = args.get(2) {
                self.check_expr_ownership(delay, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if name == "task_spawn_on" {
            if let Some(token) = args.first() {
                self.check_expr_ownership(token, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(callable) = args.get(1) {
                let callable_ty = self.safety_expr_type(callable, env);
                let value_use = if is_affine_function_type(&callable_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(callable, env, function, node, value_use, liveness);
            }
            if let Some(input) = args.get(2) {
                let input_ty = self.safety_expr_type(input, env);
                let value_use = if self.moves_into_type(&input_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(input, env, function, node, value_use, liveness);
            }
            return;
        }

        if matches!(name, "task_group_spawn" | "task_group_spawn_wait") {
            if let Some(group) = args.first() {
                self.check_expr_ownership(group, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(callable) = args.get(1) {
                let callable_ty = self.safety_expr_type(callable, env);
                let value_use = if is_affine_function_type(&callable_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(callable, env, function, node, value_use, liveness);
            }
            if let Some(input) = args.get(2) {
                let input_ty = self.safety_expr_type(input, env);
                let value_use = if self.moves_into_type(&input_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(input, env, function, node, value_use, liveness);
            }
            return;
        }

        if matches!(
            name,
            "task_await"
                | "task_cancel"
                | "task_group_await_all"
                | "task_group_cancel"
                | "wake_token_select"
        ) {
            for arg in args {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Move, liveness);
            }
            return;
        }

        if name == "wake_token_wait" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(arms) = args.get(1) {
                self.check_expr_ownership(arms, env, function, node, ValueUse::Move, liveness);
            }
            return;
        }

        if matches!(
            name,
            "readiness_arm_token"
                | "readiness_arm_task"
                | "readiness_arm_channel"
                | "readiness_arm_channel_send"
                | "readiness_arm_file_read"
                | "readiness_arm_file_create"
        ) {
            for arg in args {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if name == "readiness_wait" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(arms) = args.get(1) {
                self.check_expr_ownership(arms, env, function, node, ValueUse::Move, liveness);
            }
            return;
        }

        if name == "readiness_wait_timeout" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(arms) = args.get(1) {
                self.check_expr_ownership(arms, env, function, node, ValueUse::Move, liveness);
            }
            if let Some(delay) = args.get(2) {
                self.check_expr_ownership(delay, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if matches!(
            name,
            "task_group_await_next"
                | "task_poll"
                | "task_wake"
                | "wake_token_signal"
                | "clock_now"
                | "timer_after"
                | "timer_cancel"
                | "timer_interval"
                | "timer_interval_next"
                | "timer_interval_cancel"
                | "clock_advance"
        ) {
            for arg in args {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if name == "timer_reschedule" {
            if let Some(clock) = args.first() {
                self.check_expr_ownership(clock, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(token) = args.get(1) {
                self.check_expr_ownership(token, env, function, node, ValueUse::Read, liveness);
            }
            if let Some(delay) = args.get(2) {
                self.check_expr_ownership(delay, env, function, node, ValueUse::Read, liveness);
            }
            return;
        }

        if let Some(constructed) = self
            .constructed_type(name, &arg_types)
            .and_then(|ty| self.struct_of(&ty))
        {
            for (field, arg) in constructed.fields.iter().zip(args.iter()) {
                let field_ty = self.normalize_safety_type(&field.ty);
                let value_use = if self.moves_into_type(&field_ty) {
                    ValueUse::Move
                } else {
                    ValueUse::Read
                };
                self.check_expr_ownership(arg, env, function, node, value_use, liveness);
            }
            return;
        }

        let Some(callee) = self.type_env.functions.get(name) else {
            for arg in args {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Read, liveness);
            }
            return;
        };
        let mut generic_bindings = HashMap::new();
        if !callee.type_params.is_empty() {
            for (param, found) in callee.params.iter().zip(arg_types.iter()) {
                unify_type_params(&param.ty, found, &callee.type_params, &mut generic_bindings);
            }
        }
        let params = callee
            .params
            .iter()
            .map(|param| crate::ast::Param {
                name: param.name.clone(),
                lent: param.lent,
                ty: self.normalize_safety_type(&substitute_type_params(
                    &param.ty,
                    &callee.type_params,
                    &generic_bindings,
                )),
            })
            .collect::<Vec<_>>();
        self.check_call_borrow_aliases(name, &params, args, env, node);
        self.check_call_borrow_activations(name, &params, args, env, node, liveness);
        // A built-in reads what it is given, as the built-ins typed by hand do:
        // `m.keys()` leaves `m` usable, and a value inserted into a list is
        // copied in.
        let reads_all = self.table_builtin(name).is_some();
        for (param, arg) in params.iter().zip(args.iter()) {
            if reads_all {
                self.check_expr_ownership(arg, env, function, node, ValueUse::Read, liveness);
                continue;
            }
            if is_raw_pointer_type(&param.ty) && !function.unsafe_fn {
                self.diagnostics.push(
                    Diagnostic::new(
                        "raw_pointer_requires_unsafe",
                        node,
                        format!("raw pointer argument '{}' requires unsafe code", param.name),
                    )
                    .with_types(&param.ty, &param.ty)
                    .suggest("mark_function_unsafe")
                    .suggest("replace_pointer_with_slice"),
                );
            }
            let value_use = if param.lent == Lent::No && self.moves_into_type(&param.ty) {
                ValueUse::Move
            } else {
                ValueUse::Read
            };
            self.check_expr_ownership(arg, env, function, node, value_use, liveness);
            if param.lent == Lent::Change {
                self.check_live_borrow_alias_write(arg, env, node, liveness);
            }
        }
        self.check_lent_twice(name, &params, args, node);
    }

    /// Whether giving away `name`, or a field of it, would give away what is
    /// only lent to this function; if so, it is reported.
    fn gives_away_what_is_lent(
        &mut self,
        name: &str,
        path: &[String],
        env: &OwnershipEnv,
        node: &str,
    ) -> bool {
        let Some(binding) = env.get(name).filter(|binding| binding.lent != Lent::No) else {
            return false;
        };
        let label = move_path_label(name, path);
        let written = crate::ast::Param {
            name: name.to_string(),
            ty: binding.ty.clone(),
            lent: binding.lent,
        };
        self.diagnostics.push(
            Diagnostic::new(
                "lent_value_given_away",
                node,
                format!(
                    "'{label}' is lent, as `{name}: {}`, so it cannot be returned, stored, or passed on by value; pass `{label}.clone()`, or lend it on",
                    written.human_type()
                ),
            )
            .suggest("clone_value"),
        );
        true
    }

    /// Something lent to be changed is lent to one parameter alone: another
    /// holding it, or part of it, would not see the change, or would see it
    /// half made.
    fn check_lent_twice(
        &mut self,
        name: &str,
        params: &[crate::ast::Param],
        args: &[Expr],
        node: &str,
    ) {
        for (index, (param, arg)) in params.iter().zip(args).enumerate() {
            if param.lent != Lent::Change {
                continue;
            }
            for (other, (other_param, other_arg)) in params.iter().zip(args).enumerate() {
                let holds = other_param.lent != Lent::No
                    || is_borrow_type(&other_param.ty)
                    || self.moves_into_type(&other_param.ty);
                // Two that are both lent to be changed are reported once.
                if other == index || !holds || (other_param.lent == Lent::Change && other < index) {
                    continue;
                }
                let (Some(root), Some(other_root)) = (root_var(arg), root_var(other_arg)) else {
                    continue;
                };
                let apart = match (move_path(arg), move_path(other_arg)) {
                    (Some((_, path)), Some((_, other_path))) => {
                        !path_is_prefix(&path, &other_path) && !path_is_prefix(&other_path, &path)
                    }
                    _ => false,
                };
                if root != other_root || apart {
                    continue;
                }
                self.diagnostics.push(
                    Diagnostic::new(
                        "mutable_borrow_alias",
                        node,
                        format!(
                            "'{name}' is lent `{}` to change as '{}', and `{}` as '{}' at the same time",
                            crate::format::format_expr(arg),
                            param.name,
                            crate::format::format_expr(other_arg),
                            other_param.name
                        ),
                    )
                    .suggest("avoid_aliasing_mutable_argument"),
                );
            }
        }
    }

    fn check_call_borrow_aliases(
        &mut self,
        name: &str,
        params: &[crate::ast::Param],
        args: &[Expr],
        env: &OwnershipEnv,
        node: &str,
    ) {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum BorrowKind {
            Shared,
            Mutable,
        }

        let mut active: Vec<(Vec<BorrowPlace>, BorrowKind)> = Vec::new();
        for (param, arg) in params.iter().zip(args.iter()) {
            if !is_borrow_type(&param.ty) {
                continue;
            }
            let places = self.borrow_places(arg, env);
            if places.is_empty() {
                continue;
            };
            let requested = if is_mutable_borrow_type(&param.ty) {
                BorrowKind::Mutable
            } else {
                BorrowKind::Shared
            };
            let conflict = active.iter().any(|(active_places, active_kind)| {
                place_sets_overlap(active_places, &places)
                    && matches!(
                        (*active_kind, requested),
                        (BorrowKind::Mutable, _) | (BorrowKind::Shared, BorrowKind::Mutable)
                    )
            });
            if conflict {
                let place_label = place_set_label(&places);
                self.diagnostics.push(
                    Diagnostic::new(
                        "mutable_borrow_alias",
                        node,
                        format!("call to '{name}' aliases mutable borrow of '{place_label}'"),
                    )
                    .with_types(
                        &Type::Named("unique_mutable_borrow".to_string()),
                        &Type::Named("aliased_borrow".to_string()),
                    )
                    .suggest("split_slice_or_copy_input")
                    .suggest("avoid_aliasing_mutable_argument"),
                );
            }
            active.push((places, requested));
        }
    }

    fn check_call_borrow_activations(
        &mut self,
        name: &str,
        params: &[crate::ast::Param],
        args: &[Expr],
        env: &OwnershipEnv,
        node: &str,
        liveness: BorrowLiveness<'_>,
    ) {
        let Some(mutated_params) = self.mutated_borrow_param_indices_by_name(name) else {
            return;
        };
        for (idx, (param, arg)) in params.iter().zip(args.iter()).enumerate() {
            if !is_mutable_borrow_type(&param.ty) {
                continue;
            }
            if !mutated_params.contains(&idx) {
                continue;
            }
            self.check_live_borrow_alias_activation(
                arg,
                env,
                node,
                liveness,
                &format!("mutable call argument for '{name}'"),
            );
        }
    }

    fn check_lvalue_safety(
        &mut self,
        target: &Expr,
        env: &mut OwnershipEnv,
        function: &FunctionDecl,
        node: &str,
        liveness: BorrowLiveness<'_>,
    ) {
        match target {
            Expr::Var(_) => {}
            Expr::Field { base, .. } => {
                if let Some((root, path)) = move_path(target) {
                    self.check_move_path_assignable(&root, &path, env, node);
                    self.check_live_borrow_alias_write(target, env, node, liveness);
                } else {
                    self.check_expr_ownership(base, env, function, node, ValueUse::Read, liveness);
                }
            }
            Expr::Index { base, index } => {
                self.check_raw_pointer_index(base, env, function, node);
                self.check_live_borrow_alias_write(target, env, node, liveness);
                self.check_expr_ownership(base, env, function, node, ValueUse::Read, liveness);
                self.check_expr_ownership(index, env, function, node, ValueUse::Read, liveness);
            }
            _ => {
                self.check_expr_ownership(target, env, function, node, ValueUse::Read, liveness);
            }
        }
    }

    fn check_return_reference_safety(
        &mut self,
        ret: &Type,
        expr: &Expr,
        env: &OwnershipEnv,
        function: &FunctionDecl,
    ) {
        if is_borrow_type(ret) {
            let origin = self.reference_origin(expr, env);
            if origin != ReferenceOrigin::Parameter {
                let found = self.safety_expr_type(expr, env);
                self.diagnostics.push(
                    Diagnostic::new(
                        "escaping_reference",
                        &function.id,
                        "returned reference is not proven to outlive the function",
                    )
                    .with_types(ret, &found)
                    .suggest("return_owned_value")
                    .suggest("add_lifetime_parameter_later"),
                );
            }
        }
        if is_raw_pointer_type(ret) && !function.unsafe_fn {
            self.diagnostics.push(
                Diagnostic::new(
                    "raw_pointer_requires_unsafe",
                    &function.id,
                    "returning a raw pointer requires unsafe code",
                )
                .with_types(ret, ret)
                .suggest("mark_function_unsafe")
                .suggest("replace_pointer_with_slice"),
            );
        }
    }

    fn check_raw_pointer_index(
        &mut self,
        base: &Expr,
        env: &OwnershipEnv,
        function: &FunctionDecl,
        node: &str,
    ) {
        let base_ty = self.safety_expr_type(base, env);
        if is_raw_pointer_type(&base_ty) && !function.unsafe_fn {
            self.diagnostics.push(
                Diagnostic::new(
                    "raw_pointer_dereference_requires_unsafe",
                    node,
                    "raw pointer indexing is a dereference and requires unsafe code",
                )
                .with_types(&Type::Named("safe_reference".to_string()), &base_ty)
                .suggest("mark_function_unsafe")
                .suggest("replace_pointer_with_slice"),
            );
        }
    }

    fn check_live_borrow_alias_write(
        &mut self,
        base: &Expr,
        env: &OwnershipEnv,
        node: &str,
        liveness: BorrowLiveness<'_>,
    ) {
        self.check_live_borrow_alias_activation(base, env, node, liveness, "write through");
    }

    fn check_live_borrow_alias_activation(
        &mut self,
        base: &Expr,
        env: &OwnershipEnv,
        node: &str,
        liveness: BorrowLiveness<'_>,
        action: &str,
    ) {
        let activation_places = self.activation_places(base, env);
        if activation_places.is_empty() {
            return;
        };
        let root = activation_places
            .first()
            .map(|place| place.root.clone())
            .unwrap_or_default();
        let writer = root_var(base);
        for (name, binding) in &env.bindings {
            if Some(name.as_str()) == writer {
                continue;
            }
            if !self.borrow_alias_is_active_for_writer(writer, name, env, liveness) {
                continue;
            }
            let alias_places = binding_borrow_places(name, binding);
            if is_borrow_type(&binding.ty) && place_sets_overlap(&activation_places, &alias_places)
            {
                let alias_label = place_set_label(&alias_places);
                let writer_label = writer.unwrap_or(root.as_str());
                let message = if action == "write through" {
                    format!(
                        "write through '{writer_label}' conflicts with live borrow alias '{name}' of '{alias_label}'"
                    )
                } else {
                    format!(
                        "{action} '{writer_label}' conflicts with live borrow alias '{name}' of '{alias_label}'"
                    )
                };
                self.diagnostics.push(
                    Diagnostic::new("mutable_borrow_alias", node, message)
                        .with_types(
                            &Type::Named("unique_mutable_borrow".to_string()),
                            &Type::Named("live_borrow_alias".to_string()),
                        )
                        .suggest("avoid_aliasing_mutable_argument")
                        .suggest("reassign_borrow_alias_before_write"),
                );
            }
        }
    }

    fn borrow_alias_is_active_for_writer(
        &self,
        writer: Option<&str>,
        alias: &str,
        env: &OwnershipEnv,
        liveness: BorrowLiveness<'_>,
    ) -> bool {
        let current = liveness.current.contains(alias);
        let future = liveness.future.contains(alias);
        if !current && !future {
            return false;
        }
        let Some(writer) = writer else {
            return current || future;
        };
        if alias == writer {
            return false;
        }
        if is_reborrow_descendant(writer, alias, env) {
            return current;
        }
        if env
            .get(writer)
            .filter(|binding| is_borrow_type(&binding.ty))
            .map(|binding| {
                binding_borrow_places(writer, binding)
                    .iter()
                    .any(|place| place.root == alias)
            })
            .unwrap_or(false)
        {
            return current;
        }
        current || future
    }

    fn check_move_path_available(
        &mut self,
        name: &str,
        path: &[String],
        env: &OwnershipEnv,
        node: &str,
    ) {
        if let Some(binding) = env.get(name) {
            if binding.moved {
                self.push_use_after_move(
                    node,
                    move_path_label(name, path),
                    binding.ty.clone(),
                    "moved_value",
                );
                return;
            }
            if let Some(moved_path) = move_path_conflict(path, &binding.moved_paths) {
                let moved_segments = split_move_path(moved_path);
                let expected_path = if path_is_prefix(&moved_segments, path) {
                    moved_segments
                } else {
                    path.to_vec()
                };
                let label = move_path_label(name, path);
                let message_label = if path.is_empty() {
                    format!("value '{name}' is used after field '{moved_path}' was moved")
                } else {
                    format!("value '{label}' is used after it was moved")
                };
                self.push_use_after_move_with_message(
                    node,
                    message_label,
                    self.move_path_type(&binding.ty, &expected_path),
                    if path.is_empty() {
                        "partially_moved_value"
                    } else {
                        "moved_value"
                    },
                );
            }
        }
    }

    fn check_move_path_assignable(
        &mut self,
        name: &str,
        path: &[String],
        env: &OwnershipEnv,
        node: &str,
    ) {
        if let Some(binding) = env.get(name) {
            if binding.moved {
                self.push_use_after_move(
                    node,
                    move_path_label(name, path),
                    binding.ty.clone(),
                    "moved_value",
                );
                return;
            }
            if let Some(moved_path) = move_path_assignment_conflict(path, &binding.moved_paths) {
                self.push_use_after_move_with_message(
                    node,
                    format!(
                        "field '{}' cannot be assigned because parent field '{moved_path}' was moved",
                        move_path_label(name, path)
                    ),
                    self.move_path_type(&binding.ty, path),
                    "moved_value",
                );
            }
        }
    }

    fn push_use_after_move(&mut self, node: &str, label: String, expected: Type, found: &str) {
        // What moved it took it by value; say how it could have been lent.
        let lend = match &expected {
            Type::Generic { name, args } if name == "Vec" && args.len() == 1 => format!(
                "; to keep it, lend it to a `&[{}]` parameter, or pass a `.clone()`",
                args[0].to_human()
            ),
            Type::Named(_) | Type::Generic { .. } => format!(
                "; to keep it, lend it to a `&{}` parameter, or pass a `.clone()`",
                expected.to_human()
            ),
            _ => "; to keep it, pass a `.clone()`".to_string(),
        };
        self.push_use_after_move_with_message(
            node,
            format!("value '{label}' is used after it was moved{lend}"),
            expected,
            found,
        );
    }

    fn push_use_after_move_with_message(
        &mut self,
        node: &str,
        message: String,
        expected: Type,
        found: &str,
    ) {
        self.diagnostics.push(
            Diagnostic::new("use_after_move", node, message)
                .with_types(&expected, &Type::Named(found.to_string()))
                .suggest("reorder_use_before_move")
                .suggest("pass_by_reference")
                .suggest("reinitialize_moved_field"),
        );
    }

    fn move_path_type(&self, root_ty: &Type, path: &[String]) -> Type {
        let mut ty = root_ty.clone();
        for field in path {
            if field == "len" && matches!(ty, Type::Slice { .. } | Type::Array { .. }) {
                ty = Type::Primitive("usize".to_string());
                continue;
            }
            ty = self.field_type(&ty, field).unwrap_or(Type::Unknown);
        }
        ty
    }

    fn reference_origin(&self, expr: &Expr, env: &OwnershipEnv) -> ReferenceOrigin {
        match expr {
            Expr::Var(name) => env
                .get(name)
                .map(|binding| binding.origin.clone())
                .unwrap_or(ReferenceOrigin::Unknown),
            Expr::Call { name, args, .. } => self
                .returned_borrow_param_indices_by_name(name)
                .and_then(|indices| {
                    if indices.iter().all(|idx| {
                        args.get(*idx)
                            .map(|arg| {
                                self.reference_origin(arg, env) == ReferenceOrigin::Parameter
                            })
                            .unwrap_or(false)
                    }) {
                        Some(ReferenceOrigin::Parameter)
                    } else {
                        None
                    }
                })
                .unwrap_or(ReferenceOrigin::Unknown),
            Expr::Cast { expr, .. } | Expr::Unary { expr, .. } => self.reference_origin(expr, env),
            Expr::SliceRange { base, .. } => self.reference_origin(base, env),
            Expr::Index { base, .. } if type_contains_borrow(&self.safety_expr_type(expr, env)) => {
                self.reference_origin(base, env)
            }
            Expr::Field { .. } | Expr::Index { .. } => ReferenceOrigin::Unknown,
            _ => ReferenceOrigin::Local,
        }
    }

    fn borrow_root(&self, expr: &Expr, env: &OwnershipEnv) -> Option<String> {
        self.borrow_place(expr, env).map(|place| place.root)
    }

    fn borrow_place(&self, expr: &Expr, env: &OwnershipEnv) -> Option<BorrowPlace> {
        self.borrow_places(expr, env).into_iter().next()
    }

    fn borrow_places(&self, expr: &Expr, env: &OwnershipEnv) -> Vec<BorrowPlace> {
        match expr {
            Expr::Lambda { .. } => Vec::new(),
            Expr::Var(name) => env
                .get(name)
                .and_then(|binding| {
                    let places = binding_borrow_places(name, binding);
                    if places.is_empty() {
                        None
                    } else {
                        Some(places)
                    }
                })
                .unwrap_or_default(),
            Expr::Field { .. } | Expr::Index { .. } | Expr::SliceRange { .. } => {
                self.places_for_expr(expr, env)
            }
            Expr::Array(_) | Expr::FormatString { .. } => Vec::new(),
            Expr::Call { name, args, .. } => self
                .returned_borrow_param_indices_by_name(name)
                .and_then(|indices| single_borrow_param_index(&indices))
                .and_then(|idx| args.get(idx))
                .map(|arg| self.borrow_places(arg, env))
                .unwrap_or_default(),
            Expr::Cast { expr, .. } | Expr::Unary { expr, .. } | Expr::Try(expr) => {
                self.borrow_places(expr, env)
            }
            Expr::Int(_)
            | Expr::Float(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::TraitConst { .. } => Vec::new(),
            Expr::Binary { .. } => Vec::new(),
            Expr::Conditional {
                then_value,
                else_value,
                ..
            } => {
                let mut places = self.borrow_places(then_value, env);
                places.extend(self.borrow_places(else_value, env));
                places
            }
        }
    }

    fn activation_places(&self, expr: &Expr, env: &OwnershipEnv) -> Vec<BorrowPlace> {
        let places = self.places_for_expr(expr, env);
        if places.is_empty() {
            self.borrow_places(expr, env)
        } else {
            places
        }
    }

    fn places_for_expr(&self, expr: &Expr, env: &OwnershipEnv) -> Vec<BorrowPlace> {
        match expr {
            Expr::Lambda { .. } => Vec::new(),
            Expr::Var(name) => env
                .get(name)
                .map(|binding| {
                    let places = binding_borrow_places(name, binding);
                    if places.is_empty() {
                        vec![BorrowPlace::root(name.clone())]
                    } else {
                        places
                    }
                })
                .unwrap_or_default(),
            Expr::Field { base, field } => self
                .places_for_expr(base, env)
                .into_iter()
                .map(|place| place.with_projection(PlaceProjection::Field(field.clone())))
                .collect(),
            Expr::Index { base, index } => self
                .places_for_expr(base, env)
                .into_iter()
                .map(|place| {
                    let projection = integer_literal_value(index)
                        .map(PlaceProjection::IndexConst)
                        .unwrap_or(PlaceProjection::IndexUnknown);
                    place.with_projection(projection)
                })
                .collect(),
            Expr::SliceRange { base, start, end } => self
                .places_for_expr(base, env)
                .into_iter()
                .map(|place| {
                    let projection =
                        match (integer_literal_value(start), integer_literal_value(end)) {
                            (Some(start), Some(end)) => PlaceProjection::RangeConst(start, end),
                            _ => PlaceProjection::RangeUnknown,
                        };
                    place.with_projection(projection)
                })
                .collect(),
            Expr::Cast { expr, .. } | Expr::Unary { expr, .. } | Expr::Try(expr) => {
                self.places_for_expr(expr, env)
            }
            Expr::Call { .. }
            | Expr::Array(_)
            | Expr::FormatString { .. }
            | Expr::TraitConst { .. }
            | Expr::Binary { .. }
            | Expr::Int(_)
            | Expr::Float(_)
            | Expr::Bool(_)
            | Expr::String(_) => Vec::new(),
            Expr::Conditional {
                then_value,
                else_value,
                ..
            } => {
                let mut places = self.places_for_expr(then_value, env);
                places.extend(self.places_for_expr(else_value, env));
                places
            }
        }
    }

    fn borrow_parent(&self, expr: &Expr, env: &OwnershipEnv) -> Option<String> {
        match expr {
            Expr::Lambda { .. } => None,
            Expr::Var(name) => env
                .get(name)
                .filter(|binding| is_borrow_type(&binding.ty))
                .map(|_| name.clone()),
            Expr::Field { base, .. } | Expr::Index { base, .. } | Expr::SliceRange { base, .. } => {
                root_var(base).and_then(|name| {
                    env.get(name)
                        .filter(|binding| is_borrow_type(&binding.ty))
                        .map(|_| name.to_string())
                })
            }
            Expr::Array(_) | Expr::FormatString { .. } => None,
            Expr::Call { name, args, .. } => self
                .returned_borrow_param_indices_by_name(name)
                .and_then(|indices| single_borrow_param_index(&indices))
                .and_then(|idx| args.get(idx))
                .and_then(|arg| {
                    self.borrow_parent(arg, env)
                        .or_else(|| root_var(arg).map(str::to_string))
                }),
            Expr::Cast { expr, .. } | Expr::Unary { expr, .. } | Expr::Try(expr) => {
                self.borrow_parent(expr, env)
            }
            Expr::Int(_)
            | Expr::Float(_)
            | Expr::Bool(_)
            | Expr::String(_)
            | Expr::TraitConst { .. } => None,
            Expr::Binary { .. } | Expr::Conditional { .. } => None,
        }
    }

    fn returned_borrow_param_indices_by_name(&self, name: &str) -> Option<BTreeSet<usize>> {
        let function = self.type_env.functions.get(name)?;
        lifetimes::returned_borrow_param_indices(function, &self.type_env.functions)
    }

    /// `Some(x)`, `None`, `Ok(x)`, `Ok()`, and `Err(e)`, typed by what they
    /// hold: `Some(1)` is an `Option` of an integer and `Err("no")` a `Result`
    /// whose error is a string. The side a constructor says nothing about is
    /// unknown and takes its type from the context, so the usual rules check
    /// a payload against a declared return type, binding, or parameter.
    fn infer_option_result_constructor(
        &mut self,
        name: &str,
        args: &[Expr],
        locals: &LocalTypeEnv,
        node: &str,
    ) -> Option<Type> {
        let arity: &[usize] = match name {
            "Some" | "Err" => &[1],
            "None" => &[0],
            // `Ok()` is the success of a `Result[void, E]`.
            "Ok" => &[0, 1],
            _ => return None,
        };
        let found = args
            .iter()
            .map(|arg| self.infer_expr(arg, locals, node))
            .collect::<Vec<_>>();
        if !arity.contains(&args.len()) {
            let expected = match name {
                "None" => "no arguments",
                "Ok" => "one argument, or none for a void result",
                _ => "1 argument",
            };
            self.diagnostics.push(
                Diagnostic::new("call_arity", node, format!("'{name}' takes {expected}"))
                    .suggest("fix_call_arguments"),
            );
        }
        let payload = found.into_iter().next();
        let generic = |name: &str, args: Vec<Type>| Type::Generic {
            name: name.to_string(),
            args,
        };
        Some(match name {
            "Some" => generic("Option", vec![payload.unwrap_or(Type::Unknown)]),
            "None" => generic("Option", vec![Type::Unknown]),
            "Ok" => generic("Result", vec![payload.unwrap_or(Type::Void), Type::Unknown]),
            _ => generic(
                "Result",
                vec![Type::Unknown, payload.unwrap_or(Type::Unknown)],
            ),
        })
    }

    /// A built-in that changes its first argument changes it where it is, so
    /// that argument is a place — a variable, a field, or an element — and one
    /// this code may change, all the way down. Returns whether it reported
    /// anything, so the caller does not say the same thing as a type mismatch.
    fn check_changed_argument(
        &mut self,
        name: &str,
        arg: &Expr,
        locals: &LocalTypeEnv,
        node: &str,
    ) -> bool {
        if !is_place_expr(arg) {
            self.diagnostics.push(
                Diagnostic::new(
                    "changed_argument_not_a_place",
                    node,
                    format!(
                        "'{name}' changes `{}` in place, so it needs a variable, a field, or an element; bind the value with `let` first",
                        crate::format::format_expr(arg)
                    ),
                )
                .suggest("bind_value_to_a_local"),
            );
            return true;
        }
        let before = self.diagnostics.len();
        self.check_place_writable(arg, locals, node);
        if self.diagnostics.len() > before {
            return true;
        }
        let found = self.infer_expr(arg, locals, node);
        self.diagnostics.truncate(before);
        let found = self.normalize_associated_type_projections(&found, locals);
        let place = crate::format::format_expr(arg);
        // A list lent for reading cannot be grown or reordered.
        if let Type::Slice { mutable: false, .. } = &found {
            self.diagnostics.push(
                Diagnostic::new(
                    "immutable_write",
                    node,
                    format!(
                        "'{name}' changes `{place}`, which is {}, lent for reading",
                        found.to_human()
                    ),
                )
                .suggest("change_parameter_to_mutable_slice"),
            );
            return true;
        }
        // A built-in declared in the table has its argument's type checked
        // against its header. The ones typed by hand have none, so say here
        // what they change: `push` and `pop` a `Vec`, the others a `Map`.
        let wanted = match name {
            "push" | "pop" => "Vec",
            "map_set" => "Map",
            _ => return false,
        };
        let fits = found == Type::Unknown
            || matches!(&found, Type::Generic { name, .. } if name == wanted);
        if !fits {
            self.diagnostics.push(
                Diagnostic::new(
                    "argument_type_mismatch",
                    node,
                    format!(
                        "'{name}' changes a {wanted} in place, and `{place}` is {}",
                        describe_value_type(&found)
                    ),
                )
                .suggest("replace_call_argument"),
            );
        }
        !fits
    }

    /// What an unknown name may have been meant as, as the end of a message:
    /// the name another language uses for something here, or the nearest name
    /// this call could have reached.
    fn did_you_mean(&self, name: &str, receiver: Option<&Type>) -> String {
        if let Some(module) = crate::stdlib::std_module_with(name) {
            return format!("; it is in `{module}`: add `import {module}` at the top");
        }
        let kind = receiver.map(receiver_kind).unwrap_or("call");
        if let Some(here) = crate::suggest::foreign_name(name, kind) {
            return format!("; did you mean {here}?");
        }
        let everyday = crate::builtins::all()
            .iter()
            .map(|builtin| builtin.decl.name.as_str())
            .chain(crate::builtins::HAND_TYPED.iter().copied());
        let prefix = receiver.and_then(method_prefix);
        let candidates = everyday
            .filter_map(|builtin| match (receiver, prefix) {
                // A method: the receiver type's own, and the built-ins any
                // value can be the receiver of.
                (Some(_), Some(prefix)) => builtin
                    .strip_prefix(prefix)
                    .or_else(|| (!has_method_prefix(builtin)).then_some(builtin)),
                (Some(_), None) => (!has_method_prefix(builtin)).then_some(builtin),
                (None, _) => Some(builtin),
            })
            .chain(
                self.program
                    .functions()
                    .map(|function| function.name.as_str()),
            );
        crate::suggest::nearest(name, candidates)
            .map(|near| format!("; did you mean `{near}`?"))
            .unwrap_or_default()
    }

    /// Whether the program itself declares a function of this name, as
    /// opposed to the name reaching a built-in from `builtins.rs`.
    fn declares_function(&self, name: &str) -> bool {
        self.program.find_function(name).is_some()
    }

    /// The table built-in a call by this name reaches, if the program has not
    /// taken the name for a function, struct, or capsule of its own.
    fn table_builtin(&self, name: &str) -> Option<&'static crate::builtins::Builtin> {
        let builtin = crate::builtins::lookup(name)?;
        let reached = self
            .type_env
            .functions
            .get(name)
            .is_some_and(|function| std::ptr::eq(*function, &builtin.decl));
        reached.then_some(builtin)
    }

    fn mutated_borrow_param_indices_by_name(&self, name: &str) -> Option<BTreeSet<usize>> {
        let function = self.type_env.functions.get(name)?;
        Some(lifetimes::mutated_borrow_param_indices(
            function,
            &self.type_env.functions,
        ))
    }

    fn normalize_safety_type(&self, ty: &Type) -> Type {
        self.normalize_associated_type_projections(ty, &LocalTypeEnv::default())
    }

    fn safety_expr_type(&self, expr: &Expr, env: &OwnershipEnv) -> Type {
        let ty = match expr {
            Expr::Lambda { params, .. } => {
                let mut args: Vec<Type> = params.iter().map(|param| param.ty.clone()).collect();
                args.push(Type::Unknown);
                Type::Generic {
                    name: "Fn".to_string(),
                    args,
                }
            }
            Expr::Int(_) => Type::Primitive("$int".to_string()),
            Expr::Float(_) => Type::Primitive("$float".to_string()),
            Expr::Bool(_) => Type::Bool,
            Expr::String(_) => Type::Primitive("str".to_string()),
            Expr::TraitConst {
                trait_name,
                name,
                for_type,
            } => self
                .program
                .traits()
                .find(|item| item.name == *trait_name)
                .and_then(|item| item.constants.iter().find(|item| item.name == *name))
                .map(|constant| {
                    substitute_type_params(
                        &constant.ty,
                        &["Self".to_string()],
                        &HashMap::from([("Self".to_string(), for_type.clone())]),
                    )
                })
                .unwrap_or(Type::Unknown),
            Expr::Var(name) => env
                .get(name)
                .map(|binding| binding.ty.clone())
                .unwrap_or(Type::Unknown),
            Expr::Unary { op, expr } => {
                if op == "!" {
                    Type::Bool
                } else {
                    self.safety_expr_type(expr, env)
                }
            }
            Expr::Try(expr) => self
                .safety_expr_type(expr, env)
                .try_payload_type()
                .unwrap_or(Type::Unknown),
            Expr::Binary { op, left, right } => match op.as_str() {
                "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" => Type::Bool,
                _ => {
                    let left_ty = self.safety_expr_type(left, env);
                    let right_ty = self.safety_expr_type(right, env);
                    if left_ty.is_numeric() && right_ty.is_numeric() {
                        arithmetic_result(&left_ty, &right_ty)
                    } else {
                        Type::Unknown
                    }
                }
            },
            Expr::Conditional {
                then_value,
                else_value,
                ..
            } => {
                let then_ty = self.safety_expr_type(then_value, env);
                if then_ty.is_literal() || then_ty == Type::Unknown {
                    self.safety_expr_type(else_value, env)
                } else {
                    then_ty
                }
            }
            Expr::Array(items) => Type::Generic {
                name: "Vec".to_string(),
                args: vec![items
                    .first()
                    .map(|item| self.safety_expr_type(item, env))
                    .unwrap_or(Type::Unknown)],
            },
            Expr::FormatString { .. } => Type::Primitive("str".to_string()),
            Expr::Call { name, args, .. } => {
                if let Some(ty) = builtin_call_type(name) {
                    ty
                } else if name == crate::ast::TUPLE || self.type_env.structs.contains_key(name) {
                    let found = args
                        .iter()
                        .map(|arg| self.safety_expr_type(arg, env))
                        .collect::<Vec<_>>();
                    self.constructed_type(name, &found).unwrap_or(Type::Unknown)
                } else {
                    self.type_env
                        .functions
                        .get(name)
                        .map(|function| function.ret.clone())
                        .unwrap_or(Type::Unknown)
                }
            }
            Expr::Cast { ty, .. } => ty.clone(),
            Expr::Field { base, field } => {
                let base_ty = self.safety_expr_type(base, env);
                if field == "len" && matches!(base_ty, Type::Slice { .. } | Type::Array { .. }) {
                    return Type::Primitive("usize".to_string());
                }
                self.field_type(&base_ty, field).unwrap_or(Type::Unknown)
            }
            Expr::Index { base, .. } => self
                .safety_expr_type(base, env)
                .element_type()
                .unwrap_or(Type::Unknown),
            Expr::SliceRange { base, .. } => match self.safety_expr_type(base, env) {
                Type::Slice { mutable, elem } => Type::Slice { mutable, elem },
                Type::Array { elem, .. } => Type::Slice {
                    mutable: false,
                    elem,
                },
                _ => Type::Unknown,
            },
        };
        self.normalize_safety_type(&ty)
    }

    /// Whether a value may be stored in this place. Every element step on the
    /// way to it must go through a list the code may change — a `Vec`, a
    /// `&mut [T]`, or a mutable pointer — so nothing is written through a
    /// shared borrow, however deep the place is: `rows[0].name = x` needs
    /// `rows` to be changeable just as `rows[0] = r` does.
    fn check_place_writable(&mut self, target: &Expr, locals: &LocalTypeEnv, node: &str) {
        let mut place = target;
        loop {
            let (base, element) = match place {
                Expr::Field { base, .. } => (base.as_ref(), false),
                Expr::Index { base, .. } => (base.as_ref(), true),
                Expr::Var(name) => {
                    if locals.lent.get(name) == Some(&Lent::Read) {
                        let ty = locals.get(name).map(Type::to_human).unwrap_or_default();
                        self.diagnostics.push(
                            Diagnostic::new(
                                "immutable_write",
                                node,
                                format!(
                                    "`{}` cannot change: '{name}' is lent to read, as `{name}: &{ty}`; to change it here, take it as `{name}: &mut {ty}`",
                                    crate::format::format_expr(target)
                                ),
                            )
                            .suggest("change_parameter_to_mutable_reference"),
                        );
                    }
                    return;
                }
                _ => return,
            };
            // Typed again only to judge the place; the assignment has already
            // reported whatever is wrong with the expression itself.
            let reported = self.diagnostics.len();
            let base_ty = self.infer_expr(base, locals, node);
            self.diagnostics.truncate(reported);
            let base_ty = self.normalize_associated_type_projections(&base_ty, locals);
            if element && base_ty != Type::Unknown && !is_mutable_index_target_type(&base_ty) {
                let message = if matches!(base, Expr::Var(_)) && std::ptr::eq(place, target) {
                    "indexed writes require a Vec, mutable slice, or mutable pointer target"
                        .to_string()
                } else {
                    format!(
                        "cannot store into `{}`: `{}` is {}, which this code may not change; indexed writes require a Vec, mutable slice, or mutable pointer target",
                        crate::format::format_expr(target),
                        crate::format::format_expr(base),
                        base_ty.to_human()
                    )
                };
                self.diagnostics.push(
                    Diagnostic::new("immutable_write", node, message)
                        .suggest("change_parameter_to_mutable_slice"),
                );
                return;
            }
            if let (false, Expr::Field { field, .. }) = (element, place) {
                if field == "len"
                    && self.has_property(&base_ty, "len")
                    && !matches!(base_ty, Type::Named(_))
                {
                    self.diagnostics.push(
                        Diagnostic::new(
                            "invalid_lvalue",
                            node,
                            format!(
                                "`{}` is the length of {}, which changes only as elements are added or removed",
                                crate::format::format_expr(place),
                                base_ty.to_human()
                            ),
                        )
                        .suggest("replace_assignment_target"),
                    );
                    return;
                }
            }
            place = base;
        }
    }
}

/// A list element type as a person reads it: the untyped `$int` and `$float`
/// a literal has before context fixes it are internal names, not types a user
/// wrote.
/// The parameter and result types of the text built-ins added with built-in
/// methods, checked like a function's. A list of strings to join may be a
/// `Vec[str]` or a lent `&[str]`.
fn string_builtin_signature(name: &str) -> Option<(Vec<Type>, Type)> {
    let text = || Type::Primitive("str".to_string());
    let option = |inner: &str| Type::Generic {
        name: "Option".to_string(),
        args: vec![Type::Primitive(inner.to_string())],
    };
    Some(match name {
        "str_trim" | "str_to_upper" | "str_to_lower" => (vec![text()], text()),
        "str_starts_with" | "str_ends_with" => (vec![text(), text()], Type::Bool),
        "str_replace" => (vec![text(), text(), text()], text()),
        "str_to_int" => (vec![text()], option("i64")),
        "markdown" => (vec![text()], Type::Void),
        "str_to_float" => (vec![text()], option("f64")),
        "vec_join" => (
            vec![
                Type::Slice {
                    mutable: false,
                    elem: Box::new(text()),
                },
                text(),
            ],
            text(),
        ),
        _ => return None,
    })
}

/// The built-in a method call on a value of this type reaches when its name
/// reaches nothing else: `line.split(",")` is `str_split(line, ",")`, and
/// `scores.get(name)` is `map_get(scores, name)`. Shared by every pass that
/// resolves a method call, so they agree on what it means.
pub(crate) fn builtin_method_name(receiver: &Type, method: &str) -> Option<String> {
    let candidate = format!("{}{method}", method_prefix(receiver)?);
    names_builtin(&candidate).then_some(candidate)
}

/// The prefix a receiver's type gives the built-in its methods reach.
fn method_prefix(receiver: &Type) -> Option<&'static str> {
    Some(match receiver {
        Type::Primitive(name) if name == "str" => "str_",
        Type::Primitive(name) if matches!(name.as_str(), "f32" | "f64" | "$float") => "float_",
        Type::Primitive(name) if crate::ast::is_numeric_name(name) => "int_",
        Type::Bool => "bool_",
        Type::Generic { name, .. } if name == "Vec" => "vec_",
        Type::Array { .. } | Type::Slice { .. } => "vec_",
        Type::Generic { name, .. } if name == "Map" => "map_",
        Type::Generic { name, .. } if name == "Option" => "option_",
        Type::Generic { name, .. } if name == "Result" => "result_",
        _ => return None,
    })
}

/// A table built-in as its caller wrote it in method form: `sort` for
/// `vec_sort`. Any other name is itself.
fn method_spelling(name: &str) -> &str {
    if crate::builtins::lookup(name).is_none() {
        return name;
    }
    METHOD_PREFIXES
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name)
}

/// The prefixes a receiver's type gives the built-in a method call reaches.
const METHOD_PREFIXES: [&str; 8] = [
    "str_", "vec_", "map_", "int_", "float_", "bool_", "option_", "result_",
];

/// The built-ins a method of this name reaches, one for each prefix of
/// `METHOD_PREFIXES` that has it.
pub(crate) fn builtin_methods(method: &str) -> [Option<std::rc::Rc<str>>; 8] {
    METHOD_PREFIXES.map(|prefix| {
        let candidate = format!("{prefix}{method}");
        names_builtin(&candidate).then(|| candidate.into())
    })
}

/// Whether this exact name is a built-in: one typed by hand here, or one
/// declared in the table.
fn names_builtin(name: &str) -> bool {
    is_builtin_call(name) || crate::builtins::lookup(name).is_some()
}

/// Whether a call by this name is answered by a built-in, before any local,
/// constructor, capsule, function, or trait method. The checker's own
/// dispatch order, shared so that every pass resolving a method call to a
/// trait agrees on what a built-in shadows.
pub(crate) fn is_builtin_call(name: &str) -> bool {
    const TYPED_INLINE: [&str; 8] = [
        "pop",
        "is_some",
        "is_none",
        "unwrap_or",
        "section_text",
        "section_bytes",
        "str_len",
        "str_contains",
    ];
    TYPED_INLINE.contains(&name) || builtin_call_type(name).is_some()
}

/// What a callee calls its parameters, for checking argument labels.
enum CalleeParams {
    Named(Vec<String>),
    /// A callee whose parameters have no names, described for a message.
    Unnamed(String),
    /// Not a callee at all; the call itself reports that.
    Unresolved,
}

/// One value's type as a person reads it: an untyped number is "an integer
/// literal" rather than the checker's internal name for it.
/// The part of a const's value that is not known before the program runs, if
/// any: a call, a local, a list. Literals, other consts, operators, casts, and
/// conditionals are.
fn non_constant_part(expr: &Expr, program: &Program) -> Option<String> {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::String(_) => None,
        Expr::Var(name) if program.find_const(name).is_some() => None,
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => non_constant_part(expr, program),
        Expr::Binary { left, right, .. } => {
            non_constant_part(left, program).or_else(|| non_constant_part(right, program))
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => non_constant_part(cond, program)
            .or_else(|| non_constant_part(then_value, program))
            .or_else(|| non_constant_part(else_value, program)),
        other => Some(crate::format::format_expr(other)),
    }
}

/// The consts a const's value reads.
fn const_reads(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Var(name) => out.push(name.clone()),
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => const_reads(expr, out),
        Expr::Binary { left, right, .. } => {
            const_reads(left, out);
            const_reads(right, out);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            const_reads(cond, out);
            const_reads(then_value, out);
            const_reads(else_value, out);
        }
        _ => {}
    }
}

/// The path by which a const reaches itself, `A -> B -> A`, if it does.
fn const_cycle(start: &crate::ast::ConstDecl, program: &Program) -> Option<Vec<String>> {
    fn walk(
        name: &str,
        start: &str,
        program: &Program,
        path: &mut Vec<String>,
        visited: &mut BTreeSet<String>,
    ) -> bool {
        let Some(decl) = program.find_const(name) else {
            return false;
        };
        let mut reads = Vec::new();
        const_reads(&decl.expr, &mut reads);
        for read in reads {
            path.push(read.clone());
            if read == start {
                return true;
            }
            if visited.insert(read.clone()) && walk(&read, start, program, path, visited) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = vec![start.name.clone()];
    let mut visited = BTreeSet::new();
    walk(&start.name, &start.name, program, &mut path, &mut visited).then_some(path)
}

/// Every name a body binds: `let`s, loop names, and match payloads.
fn collect_bound_names(body: &[Stmt], out: &mut Vec<String>) {
    for stmt in body {
        match stmt {
            Stmt::Let { name, .. } => out.push(name.clone()),
            Stmt::For { var, body, .. } => {
                out.push(var.clone());
                collect_bound_names(body, out);
            }
            Stmt::ForEach { key, var, body, .. } => {
                out.extend(key.iter().cloned());
                out.push(var.clone());
                collect_bound_names(body, out);
            }
            Stmt::While { body, .. } => collect_bound_names(body, out),
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_bound_names(then_body, out);
                collect_bound_names(else_body, out);
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    if let Pattern::Variant {
                        binding: Some(binding),
                        ..
                    } = &arm.pattern
                    {
                        out.push(binding.clone());
                    }
                    collect_bound_names(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// A `Map[K, V]`'s key and value types, which `for k, v in m:` binds.
fn map_entry_types(ty: &Type) -> Option<(Type, Type)> {
    match ty {
        Type::Generic { name, args } if name == "Map" && args.len() == 2 => {
            Some((args[0].clone(), args[1].clone()))
        }
        _ => None,
    }
}

fn describe_value_type(ty: &Type) -> String {
    match ty {
        Type::Primitive(name) if name == "$int" => "an integer literal".to_string(),
        Type::Primitive(name) if name == "$float" => "a float literal".to_string(),
        other => other.to_human(),
    }
}

/// A found type as a person reads it, including a list of untyped literals.
fn describe_found(ty: &Type) -> String {
    if let Type::Generic { name, args } = ty {
        match (name.as_str(), args.first()) {
            ("Vec", Some(Type::Primitive(elem))) if elem == "$int" => {
                return "a list of integer literals".to_string();
            }
            ("Vec", Some(Type::Primitive(elem))) if elem == "$float" => {
                return "a list of float literals".to_string();
            }
            _ => {}
        }
    }
    describe_value_type(ty)
}

/// Whether a format string can show a value of this type. `Unknown` passes,
/// since whatever made it unknown has already been reported.
/// The kind of receiver a type is, for what its methods are called
/// elsewhere: `"text"`, `"list"`, `"map"`, or `""`.
fn receiver_kind(ty: &Type) -> &'static str {
    match method_prefix(ty) {
        Some("str_") => "text",
        Some("vec_") => "list",
        Some("map_") => "map",
        _ => "",
    }
}

/// Whether a built-in's name carries the prefix of a receiver type.
fn has_method_prefix(name: &str) -> bool {
    METHOD_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// What a `match` can take its scrutinee apart by.
enum MatchShape<'a> {
    /// A program's enum: its variants.
    Enum(&'a crate::ast::EnumDecl),
    /// `Option[T]` or `Result[T, E]`: their variants, written bare, with the
    /// payload each carries.
    Builtin(&'static str, Vec<(&'static str, Option<Type>)>),
    /// `true` and `false`.
    Bool,
    /// An integer (`false`) or a string (`true`), matched by literals; only
    /// `_` covers the rest.
    Literals { text: bool },
    /// Not known: any pattern is accepted, so one mistake is not reported twice.
    Unknown,
    /// Something a match does not take apart.
    Unmatchable,
}

impl<'a> MatchShape<'a> {
    fn of(ty: &Type, program: &'a Program) -> Self {
        if let Some((kind, variants)) = builtin_variants(ty) {
            return MatchShape::Builtin(kind, variants);
        }
        match ty {
            Type::Unknown => MatchShape::Unknown,
            Type::Bool => MatchShape::Bool,
            Type::Primitive(name) if crate::ast::is_integer_name(name) || name == "str" => {
                MatchShape::Literals {
                    text: name == "str",
                }
            }
            Type::Named(name) => program
                .enums()
                .find(|decl| decl.name == *name)
                .map(MatchShape::Enum)
                .unwrap_or(MatchShape::Unmatchable),
            _ => MatchShape::Unmatchable,
        }
    }

    /// The variant a pattern names and the payload it carries; `None` when
    /// the scrutinee is unknown or unmatchable, which is reported elsewhere.
    #[allow(clippy::type_complexity)]
    fn variant(
        &self,
        path: &str,
    ) -> Result<Option<(String, Option<Type>)>, (&'static str, String)> {
        let bare = !path.contains("::");
        match self {
            MatchShape::Enum(decl) => {
                let (enum_name, variant_name) = path.split_once("::").unwrap_or(("", path));
                if bare || enum_name != decl.name {
                    return Err((
                        "pattern_type_mismatch",
                        format!("pattern '{path}' is not a variant of enum '{}'", decl.name),
                    ));
                }
                match decl
                    .variants
                    .iter()
                    .find(|variant| variant.name == variant_name)
                {
                    Some(variant) => Ok(Some((variant.name.clone(), variant.payload.clone()))),
                    None => Err((
                        "unknown_enum_variant",
                        format!("enum '{}' has no variant '{variant_name}'", decl.name),
                    )),
                }
            }
            MatchShape::Builtin(kind, variants) => {
                match variants.iter().find(|(name, _)| *name == path) {
                    Some((name, payload)) => Ok(Some((name.to_string(), payload.clone()))),
                    None => Err((
                        "pattern_type_mismatch",
                        format!(
                            "a {kind} is matched by {}, not '{path}'",
                            variants
                                .iter()
                                .map(|(name, payload)| if payload.is_some() {
                                    format!("{name}(x)")
                                } else {
                                    name.to_string()
                                })
                                .collect::<Vec<_>>()
                                .join(" and ")
                        ),
                    )),
                }
            }
            MatchShape::Bool | MatchShape::Literals { .. } => Err((
                "pattern_type_mismatch",
                format!(
                    "pattern '{path}' is a variant, and this match takes a value apart by literals"
                ),
            )),
            MatchShape::Unknown | MatchShape::Unmatchable => Ok(None),
        }
    }

    /// The case a literal pattern covers, if it is one this match counts.
    fn literal_case(&self, literal: &Expr, ty: &Type) -> Result<Option<String>, String> {
        let fits = match (self, literal) {
            (MatchShape::Bool, Expr::Bool(_)) => true,
            (MatchShape::Literals { text: false }, Expr::Int(_)) => true,
            (MatchShape::Literals { text: true }, Expr::String(_)) => true,
            (MatchShape::Unknown | MatchShape::Unmatchable, _) => return Ok(None),
            _ => false,
        };
        if !fits {
            return Err(format!(
                "the literal pattern `{}` cannot match {}",
                crate::format::format_expr(literal),
                describe_value_type(ty)
            ));
        }
        Ok(match literal {
            Expr::Bool(value) => Some(value.to_string()),
            _ => None,
        })
    }

    /// What a match without `_` leaves uncovered, as a message.
    fn uncovered(&self, covered: &BTreeSet<String>, ty: &Type) -> Option<String> {
        let all: Vec<String> = match self {
            MatchShape::Enum(decl) => decl.variants.iter().map(|v| v.name.clone()).collect(),
            MatchShape::Builtin(_, variants) => {
                variants.iter().map(|(name, _)| name.to_string()).collect()
            }
            MatchShape::Bool => vec!["true".to_string(), "false".to_string()],
            MatchShape::Literals { .. } => {
                return Some(format!(
                    "a match on {} covers every value only with `case _:`",
                    ty.to_human()
                ))
            }
            MatchShape::Unknown | MatchShape::Unmatchable => return None,
        };
        let missing = all
            .into_iter()
            .filter(|case| !covered.contains(case))
            .collect::<Vec<_>>();
        (!missing.is_empty()).then(|| format!("match does not cover: {}", missing.join(", ")))
    }
}

/// A built-in sum type's name, and its variants with what each carries.
type BuiltinVariants = (&'static str, Vec<(&'static str, Option<Type>)>);

/// The variants of an `Option` or a `Result` type, with what each carries.
fn builtin_variants(ty: &Type) -> Option<BuiltinVariants> {
    match ty {
        Type::Generic { name, args } if name == "Option" && args.len() == 1 => Some((
            "Option",
            vec![("Some", Some(args[0].clone())), ("None", None)],
        )),
        Type::Generic { name, args } if name == "Result" && args.len() == 2 => Some((
            "Result",
            vec![
                ("Ok", Some(args[0].clone())),
                ("Err", Some(args[1].clone())),
            ],
        )),
        _ => None,
    }
}

/// Whether an expression names a place: a variable, a field of a place, or an
/// element of a place.
/// A `&T` written where a type is, by how it was written: the type parser
/// reads the `&` as part of a name.
fn names_a_reference(ty: &Type) -> Option<String> {
    match ty {
        Type::Named(name) if name.starts_with('&') => Some(name.clone()),
        Type::Generic { name, .. } if name.starts_with('&') => Some(ty.to_human()),
        Type::Generic { args, .. } => args.iter().find_map(names_a_reference),
        Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
            names_a_reference(elem)
        }
        _ => None,
    }
}

fn collect_let_types(body: &[Stmt], out: &mut Vec<(String, Type)>) {
    for stmt in body {
        match stmt {
            Stmt::Let {
                name, ty: Some(ty), ..
            } => out.push((format!("'{name}'"), ty.clone())),
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_let_types(then_body, out);
                collect_let_types(else_body, out);
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                collect_let_types(body, out);
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    collect_let_types(&arm.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Whether two parameter lists lend alike.
fn same_lending(left: &[crate::ast::Param], right: &[crate::ast::Param]) -> bool {
    left.iter()
        .map(|param| param.lent)
        .eq(right.iter().map(|param| param.lent))
}

fn is_place_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Var(name) => !name.contains("::"),
        Expr::Field { base, .. } | Expr::Index { base, .. } => is_place_expr(base),
        _ => false,
    }
}

/// The form a built-in's list parameter takes for the argument it was given.
/// A built-in reads a `&[T]` from a fixed array as well as from a list, and
/// one that changes its first argument in place takes an owned list or array
/// where its header says `&mut [T]`: it holds the list only for the call.
fn lent_form(expected: Type, found: &Type, changed: bool) -> Type {
    let Type::Slice { mutable, elem } = &expected else {
        return expected;
    };
    match found {
        Type::Array { len, .. } if changed || !mutable => Type::Array {
            elem: elem.clone(),
            len: *len,
        },
        Type::Generic { name, .. } if name == "Vec" && changed => Type::Generic {
            name: "Vec".to_string(),
            args: vec![(**elem).clone()],
        },
        _ => expected,
    }
}

fn is_text(ty: &Type) -> bool {
    matches!(ty, Type::Primitive(name) if name == "str")
}

/// Whether a slice or an array of the same items is lent where a list is
/// taken.
fn lists_text(takes: &Type, found: &Type) -> bool {
    takes.element_type().is_some() && takes.element_type() == found.iterable_element_type()
}

fn is_displayable(ty: &Type) -> bool {
    match ty {
        Type::Bool | Type::Unknown => true,
        Type::Primitive(name) => crate::ast::is_numeric_name(name) || name == "str",
        _ => false,
    }
}

fn describe_list_element(ty: &Type) -> String {
    match ty {
        Type::Primitive(name) if name == "$int" => "integer literals".to_string(),
        Type::Primitive(name) if name == "$float" => "float literals".to_string(),
        other => other.to_human(),
    }
}

/// Unify two list-literal element types, or `None` when they disagree.
///
/// An untyped `$int` or `$float` defers to a concrete numeric type it fits;
/// `$int` and `$float` together are `$float`; `Unknown` defers to anything.
fn unify_list_element(current: &Type, found: &Type) -> Option<Type> {
    let untyped = |ty: &Type, name: &str| matches!(ty, Type::Primitive(n) if n == name);
    if current == found || *found == Type::Unknown {
        return Some(current.clone());
    }
    if *current == Type::Unknown {
        return Some(found.clone());
    }
    if untyped(current, "$int")
        && (found.is_integer() || found.is_float() || untyped(found, "$float"))
    {
        return Some(found.clone());
    }
    if untyped(found, "$int")
        && (current.is_integer() || current.is_float() || untyped(current, "$float"))
    {
        return Some(current.clone());
    }
    if untyped(current, "$float") && found.is_float() {
        return Some(found.clone());
    }
    if untyped(found, "$float") && current.is_float() {
        return Some(current.clone());
    }
    // `Some(1)` and `None` agree on an `Option` of an integer: the same
    // constructor, with each argument unified in turn.
    if let (
        Type::Generic { name, args },
        Type::Generic {
            name: found_name,
            args: found_args,
        },
    ) = (current, found)
    {
        if name == found_name && args.len() == found_args.len() {
            let args = args
                .iter()
                .zip(found_args)
                .map(|(current, found)| unify_list_element(current, found))
                .collect::<Option<Vec<_>>>()?;
            return Some(Type::Generic {
                name: name.clone(),
                args,
            });
        }
    }
    None
}

fn is_assignable(expected: &Type, found: &Type) -> bool {
    if expected == found || *expected == Type::Unknown || *found == Type::Unknown {
        return true;
    }
    if matches!(found, Type::Primitive(name) if name == "$int")
        && (expected.is_integer() || expected.is_float())
    {
        return true;
    }
    if matches!(found, Type::Primitive(name) if name == "$float") && expected.is_float() {
        return true;
    }
    if let (
        Type::Slice {
            mutable: false,
            elem: expected_elem,
        },
        Type::Slice {
            mutable: true,
            elem: found_elem,
        },
    ) = (expected, found)
    {
        return expected_elem == found_elem;
    }
    // An owned `Vec[T]` reads as an immutable `&[T]`. The shared borrow grants
    // no mutation and the borrow checker keeps it from outliving its owner, so
    // this only lets a caller lend a buffer it already owns. Mutable `&mut[T]`
    // is deliberately excluded: that would need an exclusive loan of the owner.
    if let (
        Type::Slice {
            mutable: false,
            elem: expected_elem,
        },
        Type::Generic { name, args },
    ) = (expected, found)
    {
        if name == "Vec" {
            if let [found_elem] = args.as_slice() {
                return expected_elem.as_ref() == found_elem;
            }
        }
    }
    if let (
        Some((expected_params, expected_ret, expected_effects)),
        Some((found_params, found_ret, found_effects)),
    ) = (expected.function_parts(), found.function_parts())
    {
        let expected_once = is_affine_function_type(expected);
        let found_once = is_affine_function_type(found);
        // A reusable callable can be safely consumed through a one-shot
        // contract, but an affine environment cannot satisfy a copyable Fn.
        if !expected_once && found_once {
            return false;
        }
        let expected_binders = expected.function_binders().unwrap_or_default();
        let found_binders = found.function_binders().unwrap_or_default();
        if expected_binders.len() != found_binders.len()
            || expected_binders.iter().zip(&found_binders).any(
                |((_, expected_bounds), (_, found_bounds))| {
                    let expected_bounds = expected_bounds.iter().collect::<BTreeSet<_>>();
                    found_bounds
                        .iter()
                        .any(|bound| !expected_bounds.contains(bound))
                },
            )
        {
            return false;
        }
        let found_type_params = found_binders
            .iter()
            .map(|(param, _)| param.clone())
            .collect::<Vec<_>>();
        let binder_bindings = found_binders
            .iter()
            .zip(&expected_binders)
            .map(|((found, _), (expected, _))| (found.clone(), Type::Named(expected.clone())))
            .collect::<HashMap<_, _>>();
        let found_params = found_params
            .iter()
            .map(|ty| substitute_type_params(ty, &found_type_params, &binder_bindings))
            .collect::<Vec<_>>();
        let found_ret = substitute_type_params(found_ret, &found_type_params, &binder_bindings);
        if expected_params.len() != found_params.len()
            || !expected_params
                .iter()
                .zip(&found_params)
                .all(|(expected, found)| is_assignable(expected, found))
            || !is_assignable(expected_ret, &found_ret)
        {
            return false;
        }
        let expected_effects = expected_effects
            .iter()
            .map(Type::to_agent)
            .collect::<BTreeSet<_>>();
        return found_effects
            .iter()
            .map(Type::to_agent)
            .all(|effect| expected_effects.contains(&effect));
    }
    // Same-constructor generics (e.g. `Vec<i32>` vs `Vec<$unknown>`): assignable
    // when the arguments are pairwise assignable. Lets a polymorphic constructor
    // like `vec_new()` bind to an annotated `Vec<T>`.
    if let (
        Type::Generic {
            name: expected_name,
            args: expected_args,
        },
        Type::Generic {
            name: found_name,
            args: found_args,
        },
    ) = (expected, found)
    {
        return expected_name == found_name
            && expected_args.len() == found_args.len()
            && expected_args
                .iter()
                .zip(found_args)
                .all(|(e, f)| is_assignable(e, f));
    }
    false
}

fn expose_trait_associated_projections(ty: &Type, trait_name: &str, self_ty: &Type) -> Type {
    match ty {
        Type::Named(name) if name.starts_with("Self::") => Type::Generic {
            name: format!("{trait_name}::{}", name.trim_start_matches("Self::")),
            args: vec![self_ty.clone()],
        },
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| expose_trait_associated_projections(arg, trait_name, self_ty))
                .collect(),
        },
        Type::Array { elem, len } => Type::Array {
            elem: Box::new(expose_trait_associated_projections(
                elem, trait_name, self_ty,
            )),
            len: *len,
        },
        Type::Slice { mutable, elem } => Type::Slice {
            mutable: *mutable,
            elem: Box::new(expose_trait_associated_projections(
                elem, trait_name, self_ty,
            )),
        },
        Type::Pointer { mutable, elem } => Type::Pointer {
            mutable: *mutable,
            elem: Box::new(expose_trait_associated_projections(
                elem, trait_name, self_ty,
            )),
        },
        other => other.clone(),
    }
}

fn is_borrow_type(ty: &Type) -> bool {
    matches!(ty, Type::Slice { .. })
}

fn type_contains_borrow(ty: &Type) -> bool {
    match ty {
        Type::Slice { .. } => true,
        Type::Array { elem, .. } => type_contains_borrow(elem),
        Type::Generic { args, .. } => args.iter().any(type_contains_borrow),
        Type::Bool
        | Type::Primitive(_)
        | Type::Named(_)
        | Type::Pointer { .. }
        | Type::Void
        | Type::Unknown => false,
    }
}

/// The borrowed slice a value of this type would hold, if it would hold one. A
/// function's type names what it takes and gives, and holds none of it.
fn borrow_held_in(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Slice { .. } => Some(ty),
        Type::Array { elem, .. } => borrow_held_in(elem),
        Type::Generic { name, .. } if matches!(name.as_str(), "Fn" | "FnOnce") => None,
        Type::Generic { args, .. } => args.iter().find_map(borrow_held_in),
        _ => None,
    }
}

fn is_mutable_borrow_type(ty: &Type) -> bool {
    matches!(ty, Type::Slice { mutable: true, .. })
}

fn is_raw_pointer_type(ty: &Type) -> bool {
    matches!(ty, Type::Pointer { .. })
}

fn is_copy_type(ty: &Type) -> bool {
    match ty {
        Type::Bool | Type::Primitive(_) | Type::Slice { .. } | Type::Pointer { .. } => true,
        Type::Void | Type::Unknown => true,
        // A function value is a name, not owned data (lang.4).
        Type::Generic { name, .. } if name == "Fn" => true,
        // Wake tokens are shared one-shot capabilities. Runtime clones retain
        // the same signal/waiter state; only the tasks they release are affine.
        Type::Named(name)
            if matches!(name.as_str(), "WakeToken" | "AsyncClock" | "IntervalTimer") =>
        {
            true
        }
        Type::Named(_) | Type::Generic { .. } | Type::Array { .. } => false,
    }
}

fn is_affine_function_type(ty: &Type) -> bool {
    matches!(ty, Type::Generic { name, .. } if name == "FnOnce")
}

fn is_const_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::String(_) => true,
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } => is_const_expr(expr),
        Expr::Var(_)
        | Expr::TraitConst { .. }
        | Expr::Call { .. }
        | Expr::Array(_)
        | Expr::FormatString { .. }
        | Expr::Try(_)
        | Expr::Binary { .. }
        | Expr::Conditional { .. }
        | Expr::Field { .. }
        | Expr::Index { .. }
        | Expr::SliceRange { .. }
        | Expr::Lambda { .. } => false,
    }
}

/// Structural unification for generic calls (lang.4): walk the declared
/// parameter type against the argument type, binding each of the callee's type
/// parameters to the first concrete type found in its position. Mismatches are
/// not reported here — they surface in the assignability check against the
/// substituted signature.
fn unify_type_params(
    param: &Type,
    found: &Type,
    type_params: &[String],
    bindings: &mut HashMap<String, Type>,
) {
    match (param, found) {
        // An Unknown argument type must not pin a type parameter.
        (Type::Named(name), _) if type_params.contains(name) && !matches!(found, Type::Unknown) => {
            // The first argument names the type, except that an untyped
            // literal gives way to a later argument that has one: in
            // `max(0, count)` the `0` is whatever `count` is.
            match bindings.get(name) {
                Some(bound) if !bound.is_literal() || found.is_literal() => {}
                _ => {
                    bindings.insert(name.clone(), found.clone());
                }
            }
        }
        // A list lent to a `&[T]` parameter.
        (Type::Slice { elem, .. }, Type::Generic { name, args })
            if name == "Vec" && args.len() == 1 =>
        {
            unify_type_params(elem, &args[0], type_params, bindings);
        }
        (Type::Slice { elem: l, .. }, Type::Array { elem: r, .. }) => {
            unify_type_params(l, r, type_params, bindings);
        }
        (
            Type::Generic {
                name: left,
                args: left_args,
            },
            Type::Generic {
                name: right,
                args: right_args,
            },
        ) if left == right => {
            for (l, r) in left_args.iter().zip(right_args) {
                unify_type_params(l, r, type_params, bindings);
            }
        }
        (Type::Slice { elem: l, .. }, Type::Slice { elem: r, .. })
        | (Type::Array { elem: l, .. }, Type::Array { elem: r, .. })
        | (Type::Pointer { elem: l, .. }, Type::Pointer { elem: r, .. }) => {
            unify_type_params(l, r, type_params, bindings);
        }
        _ => {}
    }
}

/// Substitute bound type parameters into a declared type. A declared-but-unbound
/// type parameter becomes `Unknown` (lenient) rather than leaking as a phantom
/// named type.
fn substitute_type_params(
    ty: &Type,
    type_params: &[String],
    bindings: &HashMap<String, Type>,
) -> Type {
    match ty {
        Type::Named(name) if type_params.contains(name) => {
            bindings.get(name).cloned().unwrap_or(Type::Unknown)
        }
        Type::Generic { name, args } => Type::Generic {
            name: name.clone(),
            args: args
                .iter()
                .map(|arg| substitute_type_params(arg, type_params, bindings))
                .collect(),
        },
        Type::Slice { mutable, elem } => Type::Slice {
            mutable: *mutable,
            elem: Box::new(substitute_type_params(elem, type_params, bindings)),
        },
        Type::Array { elem, len } => Type::Array {
            elem: Box::new(substitute_type_params(elem, type_params, bindings)),
            len: *len,
        },
        Type::Pointer { mutable, elem } => Type::Pointer {
            mutable: *mutable,
            elem: Box::new(substitute_type_params(elem, type_params, bindings)),
        },
        other => other.clone(),
    }
}

/// The `Fn[P…, R]` type of a function used as a value (lang.4): the parameter
/// types followed by the return type, as a bracket generic.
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

fn is_secret_type(ty: &Type) -> bool {
    matches!(ty, Type::Generic { name, .. } if name == "SecretKey")
}

fn secret_call_violation(
    name: &str,
    arg_types: &[Type],
    callee_effects: &[String],
    unsafe_fn: bool,
) -> Option<&'static str> {
    if unsafe_fn || !arg_types.iter().any(is_secret_type) || is_approved_secret_api(name) {
        return None;
    }
    if name.contains("log") || name.contains("print") || name.contains("debug") {
        return Some("log or print secret material");
    }
    if name.contains("serialize") || name.contains("export") {
        return Some("serialize secret material");
    }
    if name.contains("clone") || name.contains("copy") {
        return Some("copy secret material");
    }
    if callee_effects
        .iter()
        .any(|effect| matches!(effect.as_str(), "serialize" | "stream" | "io.write"))
    {
        return Some("send secret material to a serialization or output boundary");
    }
    None
}

fn is_approved_secret_api(name: &str) -> bool {
    matches!(
        name,
        "core_crypto_sign_ed25519"
            | "core_runtime_crypto_sign_ed25519"
            | "core_crypto_public_key_ed25519"
            | "core_runtime_crypto_public_key_ed25519"
    )
}

fn is_mutable_index_target_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Slice { mutable: true, .. } | Type::Pointer { mutable: true, .. }
    ) || matches!(ty, Type::Generic { name, .. } if name == "Vec")
}

fn collect_stmt_var_reads(body: &[Stmt]) -> BTreeSet<String> {
    let mut reads = BTreeSet::new();
    for stmt in body {
        collect_stmt_var_reads_into(stmt, &mut reads);
    }
    reads
}

fn collect_stmt_var_reads_into(stmt: &Stmt, out: &mut BTreeSet<String>) {
    match stmt {
        Stmt::Let { expr, .. } => collect_expr_var_reads(expr, out),
        Stmt::Return(Some(expr)) | Stmt::Require(expr) | Stmt::Expr(expr) => {
            collect_expr_var_reads(expr, out)
        }
        Stmt::Return(None) | Stmt::Asm(_) | Stmt::Break | Stmt::Continue => {}
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            collect_expr_var_reads(cond, out);
            for stmt in then_body.iter().chain(else_body) {
                collect_stmt_var_reads_into(stmt, out);
            }
        }
        Stmt::For {
            start, end, body, ..
        } => {
            collect_expr_var_reads(start, out);
            collect_expr_var_reads(end, out);
            for stmt in body {
                collect_stmt_var_reads_into(stmt, out);
            }
        }
        Stmt::ForEach { iterable, body, .. } => {
            collect_expr_var_reads(iterable, out);
            for stmt in body {
                collect_stmt_var_reads_into(stmt, out);
            }
        }
        Stmt::While { cond, body } => {
            collect_expr_var_reads(cond, out);
            for stmt in body {
                collect_stmt_var_reads_into(stmt, out);
            }
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_var_reads(scrutinee, out);
            for arm in arms {
                for stmt in &arm.body {
                    collect_stmt_var_reads_into(stmt, out);
                }
            }
        }
        Stmt::Assign { target, expr, .. } => {
            collect_assignment_target_reads(target, out);
            collect_expr_var_reads(expr, out);
        }
    }
}

fn collect_assignment_target_reads(target: &Expr, out: &mut BTreeSet<String>) {
    match target {
        Expr::Var(_) => {}
        Expr::Index { base, index } => {
            collect_expr_var_reads(base, out);
            collect_expr_var_reads(index, out);
        }
        Expr::SliceRange { base, start, end } => {
            collect_expr_var_reads(base, out);
            collect_expr_var_reads(start, out);
            collect_expr_var_reads(end, out);
        }
        Expr::Field { base, .. } => collect_assignment_target_reads(base, out),
        Expr::Cast { expr, .. } | Expr::Unary { expr, .. } => {
            collect_assignment_target_reads(expr, out)
        }
        _ => collect_expr_var_reads(target, out),
    }
}

fn collect_expr_var_reads(expr: &Expr, out: &mut BTreeSet<String>) {
    match expr {
        Expr::Lambda { params, body } => {
            // Free variables are captured (read); parameters are not reads.
            let mut inner = BTreeSet::new();
            collect_expr_var_reads(body, &mut inner);
            for param in params {
                inner.remove(&param.name);
            }
            out.extend(inner);
        }
        Expr::Var(name) => {
            out.insert(name.clone());
        }
        Expr::Unary { expr, .. } | Expr::Try(expr) | Expr::Cast { expr, .. } => {
            collect_expr_var_reads(expr, out)
        }
        Expr::Binary { left, right, .. } => {
            collect_expr_var_reads(left, out);
            collect_expr_var_reads(right, out);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            collect_expr_var_reads(cond, out);
            collect_expr_var_reads(then_value, out);
            collect_expr_var_reads(else_value, out);
        }
        Expr::Array(items) | Expr::FormatString { values: items, .. } => {
            for item in items {
                collect_expr_var_reads(item, out);
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_expr_var_reads(arg, out);
            }
        }
        Expr::Field { base, .. } => collect_expr_var_reads(base, out),
        Expr::Index { base, index } => {
            collect_expr_var_reads(base, out);
            collect_expr_var_reads(index, out);
        }
        Expr::SliceRange { base, start, end } => {
            collect_expr_var_reads(base, out);
            collect_expr_var_reads(start, out);
            collect_expr_var_reads(end, out);
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::TraitConst { .. } => {}
    }
}

fn root_var(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Var(name) => Some(name),
        Expr::Field { base, .. } | Expr::Index { base, .. } | Expr::SliceRange { base, .. } => {
            root_var(base)
        }
        _ => None,
    }
}

fn binding_borrow_places(name: &str, binding: &OwnershipBinding) -> Vec<BorrowPlace> {
    let mut places = Vec::new();
    if let Some(place) = binding
        .borrow_place
        .clone()
        .or_else(|| binding.borrow_root.clone().map(BorrowPlace::root))
        .or_else(|| {
            if is_borrow_type(&binding.ty) {
                Some(BorrowPlace::root(name.to_string()))
            } else {
                None
            }
        })
    {
        push_unique_place(&mut places, place);
    }
    for place in &binding.borrow_alternates {
        push_unique_place(&mut places, place.clone());
    }
    places
}

fn push_unique_place(places: &mut Vec<BorrowPlace>, place: BorrowPlace) {
    if !places.contains(&place) {
        places.push(place);
    }
}

fn place_sets_overlap(left: &[BorrowPlace], right: &[BorrowPlace]) -> bool {
    left.iter().any(|left_place| {
        right
            .iter()
            .any(|right_place| places_overlap(left_place, right_place))
    })
}

fn place_set_label(places: &[BorrowPlace]) -> String {
    match places {
        [] => "unknown".to_string(),
        [place] => place.label(),
        _ => places
            .iter()
            .map(BorrowPlace::label)
            .collect::<Vec<_>>()
            .join("|"),
    }
}

fn is_reborrow_descendant(child: &str, ancestor: &str, env: &OwnershipEnv) -> bool {
    let mut current = Some(child);
    let mut seen = BTreeSet::new();
    while let Some(name) = current {
        if name == ancestor {
            return true;
        }
        if !seen.insert(name.to_string()) {
            return false;
        }
        current = env
            .get(name)
            .and_then(|binding| binding.borrow_parent.as_deref());
    }
    false
}

fn places_overlap(left: &BorrowPlace, right: &BorrowPlace) -> bool {
    if left.root != right.root {
        return false;
    }
    for (left_projection, right_projection) in left.projections.iter().zip(right.projections.iter())
    {
        match (left_projection, right_projection) {
            (PlaceProjection::Field(left_field), PlaceProjection::Field(right_field)) => {
                if left_field != right_field {
                    return false;
                }
            }
            (PlaceProjection::IndexConst(left_index), PlaceProjection::IndexConst(right_index)) => {
                if left_index != right_index {
                    return false;
                }
            }
            (
                PlaceProjection::RangeConst(left_start, left_end),
                PlaceProjection::RangeConst(right_start, right_end),
            ) => {
                if left_end <= right_start || right_end <= left_start {
                    return false;
                }
            }
            (PlaceProjection::IndexConst(index), PlaceProjection::RangeConst(start, end))
            | (PlaceProjection::RangeConst(start, end), PlaceProjection::IndexConst(index)) => {
                if index < start || index >= end {
                    return false;
                }
            }
            (PlaceProjection::IndexUnknown, _)
            | (_, PlaceProjection::IndexUnknown)
            | (PlaceProjection::RangeUnknown, _)
            | (_, PlaceProjection::RangeUnknown)
            | (PlaceProjection::Field(_), PlaceProjection::IndexConst(_))
            | (PlaceProjection::IndexConst(_), PlaceProjection::Field(_))
            | (PlaceProjection::Field(_), PlaceProjection::RangeConst(_, _))
            | (PlaceProjection::RangeConst(_, _), PlaceProjection::Field(_)) => return true,
        }
    }
    true
}

fn move_path(expr: &Expr) -> Option<(String, Vec<String>)> {
    let mut path = Vec::new();
    let root = collect_move_path(expr, &mut path)?;
    Some((root, path))
}

fn collect_move_path(expr: &Expr, path: &mut Vec<String>) -> Option<String> {
    match expr {
        Expr::Var(name) => Some(name.clone()),
        Expr::Field { base, field } => {
            let root = collect_move_path(base, path)?;
            path.push(field.clone());
            Some(root)
        }
        _ => None,
    }
}

fn encode_move_path(path: &[String]) -> String {
    path.join(".")
}

fn split_move_path(path: &str) -> Vec<String> {
    path.split('.').map(|segment| segment.to_string()).collect()
}

fn move_path_label(root: &str, path: &[String]) -> String {
    if path.is_empty() {
        root.to_string()
    } else {
        format!("{root}.{}", encode_move_path(path))
    }
}

fn move_path_conflict<'a>(
    requested: &[String],
    moved_paths: &'a BTreeSet<String>,
) -> Option<&'a str> {
    for moved_path in moved_paths {
        let moved = split_move_path(moved_path);
        if requested.is_empty()
            || path_is_prefix(&moved, requested)
            || path_is_prefix(requested, &moved)
        {
            return Some(moved_path.as_str());
        }
    }
    None
}

fn move_path_assignment_conflict<'a>(
    assigned: &[String],
    moved_paths: &'a BTreeSet<String>,
) -> Option<&'a str> {
    for moved_path in moved_paths {
        let moved = split_move_path(moved_path);
        if moved.len() < assigned.len() && path_is_prefix(&moved, assigned) {
            return Some(moved_path.as_str());
        }
    }
    None
}

fn encoded_path_is_descendant(candidate: &str, parent: &str) -> bool {
    candidate
        .strip_prefix(parent)
        .is_some_and(|remaining| remaining.starts_with('.'))
}

fn path_is_prefix(prefix: &[String], path: &[String]) -> bool {
    prefix.len() <= path.len()
        && prefix
            .iter()
            .zip(path.iter())
            .all(|(left, right)| left == right)
}

fn single_borrow_param_index(indices: &BTreeSet<usize>) -> Option<usize> {
    if indices.len() == 1 {
        indices.iter().next().copied()
    } else {
        None
    }
}

/// What a built-in typed by hand returns, as far as its name says: enough to
/// tell which built-in a method called on the result reaches.
pub(crate) fn builtin_return_shape(name: &str) -> Option<Type> {
    builtin_call_type(name)
}

fn builtin_call_type(name: &str) -> Option<Type> {
    if let Some(ty) = standard_builtin_call_type(name) {
        return Some(ty);
    }
    if is_cpu_feature_probe(name) {
        return Some(Type::Bool);
    }
    match name {
        "Some" | "None" | "Ok" | "Err" | "unwrap_or" => Some(Type::Unknown),
        // Growable Vec<T> (lang.3). `vec_new` yields an empty vec whose element
        // type is pinned by the binding; `push` returns void; `pop` yields the
        // removed element as an `Option` (opaque element for now).
        "vec_new" => Some(Type::Generic {
            name: "Vec".to_string(),
            args: vec![Type::Unknown],
        }),
        "push" => Some(Type::Void),
        "pop" => Some(Type::Unknown),
        // String library (lang.3).
        "str_concat" | "int_to_str" | "str_slice" => Some(Type::Primitive("str".to_string())),
        // Payloads the file carries (see docs/project_filesystem.md).
        "section_text" => Some(Type::Primitive("str".to_string())),
        "section_bytes" => Some(Type::Generic {
            name: "Vec".to_string(),
            args: vec![Type::Primitive("u8".to_string())],
        }),
        "str_len" => Some(Type::Primitive("usize".to_string())),
        "str_find" => Some(Type::Unknown),
        "str_contains" => Some(Type::Bool),
        // Everyday text (lang.5): typed fully by `string_builtin_signature`.
        "str_trim" | "str_replace" | "str_to_upper" | "str_to_lower" | "vec_join" => {
            Some(Type::Primitive("str".to_string()))
        }
        "str_starts_with" | "str_ends_with" => Some(Type::Bool),
        "ok_or" => Some(Type::Unknown),
        // Notebook output: `show(value)` displays any value, `markdown(text)`
        // displays prose. Neither touches the world outside the notebook.
        "show" | "markdown" | "bar_chart" | "line_chart" => Some(Type::Void),
        "clone" => Some(Type::Unknown),
        // Lists and functions: typed by `infer_list_function`.
        "vec_map" | "vec_filter" | "vec_any" | "vec_all" | "vec_find" | "vec_fold"
        | "vec_contains" => Some(Type::Unknown),
        "str_to_int" | "str_to_float" => Some(Type::Unknown),
        "str_split" => Some(Type::Generic {
            name: "Vec".to_string(),
            args: vec![Type::Primitive("str".to_string())],
        }),
        // Growable Map[K, V] (lang.3).
        "map_new" => Some(Type::Generic {
            name: "Map".to_string(),
            args: vec![Type::Unknown, Type::Unknown],
        }),
        "map_set" => Some(Type::Void),
        "is_some" | "is_none" | "is_ok" | "is_err" => Some(Type::Bool),
        "aligned" | "crypto_verify" => Some(Type::Bool),
        "core_fs_scope_read"
        | "core_runtime_fs_scope_read"
        | "core_fs_scope_write"
        | "core_runtime_fs_scope_write" => Some(Type::Bool),
        "core_fs_read_text"
        | "core_runtime_fs_read_text"
        | "core_net_http_get"
        | "core_runtime_net_http_get"
        | "core_net_http_post"
        | "core_runtime_net_http_post" => Some(Type::Generic {
            name: "Result".to_string(),
            args: vec![
                Type::Primitive("str".to_string()),
                Type::Primitive("str".to_string()),
            ],
        }),
        "core_fs_write_text"
        | "core_runtime_fs_write_text"
        | "core_fs_copy_text"
        | "core_runtime_fs_copy_text"
        | "core_net_tcp_send"
        | "core_runtime_net_tcp_send"
        | "core_net_udp_send"
        | "core_runtime_net_udp_send"
        | "core_net_websocket_send"
        | "core_runtime_net_websocket_send" => Some(Type::Generic {
            name: "Result".to_string(),
            args: vec![
                Type::Primitive("usize".to_string()),
                Type::Primitive("str".to_string()),
            ],
        }),
        "core_serialize_text_len"
        | "core_runtime_serialize_text_len"
        | "core_stream_count_bytes"
        | "core_runtime_stream_count_bytes" => Some(Type::Primitive("usize".to_string())),
        _ => crate::builtins::typed_call(name)
            .map(|(base, ty)| crate::builtins::typed_call_shape(base, ty).1),
    }
}

fn generic_element_type(
    found: Option<&Type>,
    constructor: &str,
    operation: &str,
    node: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Type {
    match found {
        Some(Type::Generic { name, args }) if name == constructor && args.len() == 1 => {
            args[0].clone()
        }
        Some(found) => {
            diagnostics.push(
                Diagnostic::new(
                    "concurrency_handle_type",
                    node,
                    format!("{operation} requires a {constructor}[T] handle"),
                )
                .with_types(&Type::Named(constructor.to_string()), found)
                .suggest("replace_concurrency_handle"),
            );
            Type::Unknown
        }
        None => Type::Unknown,
    }
}

fn expect_generic_value(
    found: Option<&Type>,
    constructor: &str,
    operation: &str,
    node: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let _ = generic_element_type(found, constructor, operation, node, diagnostics);
}

fn expect_named_value(
    found: Option<&Type>,
    expected: &str,
    operation: &str,
    node: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if matches!(found, Some(Type::Named(name)) if name == expected)
        || matches!(found, None | Some(Type::Unknown))
    {
        return;
    }
    if let Some(found) = found {
        diagnostics.push(
            Diagnostic::new(
                "concurrency_handle_type",
                node,
                format!("{operation} requires a {expected} handle"),
            )
            .with_types(&Type::Named(expected.to_string()), found)
            .suggest("replace_concurrency_handle"),
        );
    }
}

fn is_castable(found: &Type, target: &Type) -> bool {
    if *found == Type::Unknown || *target == Type::Unknown || found == target {
        return true;
    }
    found.is_numeric() && target.is_numeric()
}

fn are_comparable(left: &Type, right: &Type) -> bool {
    is_assignable(left, right) || is_assignable(right, left)
}

fn is_known_trait(program: &Program, trait_name: &str) -> bool {
    trait_name == "Eq"
        || program.traits().any(|decl| decl.name == trait_name)
        || crate::builtins::is_bound(trait_name)
}

/// Whether a type is in one of the closed sets a built-in's type parameter may
/// be bound by (`Show`, `Ord`, `Num`). A program's trait of the same name is
/// asked first, by the caller.
fn builtin_bound_admits(ty: &Type, bound: &str) -> bool {
    match ty {
        Type::Unknown => true,
        Type::Bool => bound == "Show",
        Type::Primitive(name) => {
            let numeric = crate::ast::is_numeric_name(name);
            match bound {
                "Show" | "Ord" => numeric || name == "str",
                "Num" => numeric,
                _ => false,
            }
        }
        _ => false,
    }
}

fn type_mentions_param(ty: &Type, param: &str) -> bool {
    match ty {
        Type::Named(name) => name == param,
        Type::Generic { args, .. } => args.iter().any(|arg| type_mentions_param(arg, param)),
        Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
            type_mentions_param(elem, param)
        }
        Type::Bool | Type::Primitive(_) | Type::Void | Type::Unknown => false,
    }
}

fn impl_patterns_overlap(
    left: &Type,
    left_params: &[String],
    right: &Type,
    right_params: &[String],
) -> bool {
    if matches!(left, Type::Named(name) if left_params.contains(name))
        || matches!(right, Type::Named(name) if right_params.contains(name))
    {
        return true;
    }
    match (left, right) {
        (
            Type::Generic {
                name: left_name,
                args: left_args,
            },
            Type::Generic {
                name: right_name,
                args: right_args,
            },
        ) => {
            left_name == right_name
                && left_args.len() == right_args.len()
                && left_args.iter().zip(right_args).all(|(left, right)| {
                    impl_patterns_overlap(left, left_params, right, right_params)
                })
        }
        (
            Type::Array {
                elem: left_elem,
                len: left_len,
            },
            Type::Array {
                elem: right_elem,
                len: right_len,
            },
        ) => {
            left_len == right_len
                && impl_patterns_overlap(left_elem, left_params, right_elem, right_params)
        }
        (
            Type::Slice {
                elem: left_elem, ..
            },
            Type::Slice {
                elem: right_elem, ..
            },
        ) => impl_patterns_overlap(left_elem, left_params, right_elem, right_params),
        (
            Type::Pointer {
                mutable: left_mutable,
                elem: left_elem,
            },
            Type::Pointer {
                mutable: right_mutable,
                elem: right_elem,
            },
        ) => {
            left_mutable == right_mutable
                && impl_patterns_overlap(left_elem, left_params, right_elem, right_params)
        }
        _ => left == right || is_assignable(left, right) || is_assignable(right, left),
    }
}

fn impl_pattern_matches(
    pattern: &Type,
    found: &Type,
    type_params: &[String],
    bindings: &mut HashMap<String, Type>,
) -> bool {
    if matches!(found, Type::Unknown) {
        return false;
    }
    if let Type::Named(name) = pattern {
        if type_params.contains(name) {
            return match bindings.get(name) {
                Some(existing) => {
                    existing == found
                        || is_assignable(existing, found)
                        || is_assignable(found, existing)
                }
                None => {
                    bindings.insert(name.clone(), found.clone());
                    true
                }
            };
        }
    }
    match (pattern, found) {
        (
            Type::Generic {
                name: pattern_name,
                args: pattern_args,
            },
            Type::Generic {
                name: found_name,
                args: found_args,
            },
        ) => {
            pattern_name == found_name
                && pattern_args.len() == found_args.len()
                && pattern_args.iter().zip(found_args).all(|(pattern, found)| {
                    impl_pattern_matches(pattern, found, type_params, bindings)
                })
        }
        (
            Type::Array {
                elem: pattern_elem,
                len: pattern_len,
            },
            Type::Array {
                elem: found_elem,
                len: found_len,
            },
        ) => {
            pattern_len == found_len
                && impl_pattern_matches(pattern_elem, found_elem, type_params, bindings)
        }
        (
            Type::Slice {
                mutable: pattern_mutable,
                elem: pattern_elem,
            },
            Type::Slice {
                mutable: found_mutable,
                elem: found_elem,
            },
        ) => {
            (*pattern_mutable == *found_mutable || (!pattern_mutable && *found_mutable))
                && impl_pattern_matches(pattern_elem, found_elem, type_params, bindings)
        }
        (
            Type::Pointer {
                mutable: pattern_mutable,
                elem: pattern_elem,
            },
            Type::Pointer {
                mutable: found_mutable,
                elem: found_elem,
            },
        ) => {
            pattern_mutable == found_mutable
                && impl_pattern_matches(pattern_elem, found_elem, type_params, bindings)
        }
        _ => is_assignable(pattern, found),
    }
}

fn trait_impl_applies(
    implementation: &crate::ast::TraitImplDecl,
    ty: &Type,
    locals: &LocalTypeEnv,
    program: &Program,
    visiting: &mut BTreeSet<String>,
) -> bool {
    trait_impl_bindings(implementation, ty, locals, program, visiting).is_some()
}

fn trait_impl_bindings(
    implementation: &crate::ast::TraitImplDecl,
    ty: &Type,
    locals: &LocalTypeEnv,
    program: &Program,
    visiting: &mut BTreeSet<String>,
) -> Option<HashMap<String, Type>> {
    let mut bindings = HashMap::new();
    if !impl_pattern_matches(
        &implementation.for_type,
        ty,
        &implementation.type_params,
        &mut bindings,
    ) {
        return None;
    }
    let bounds_hold = implementation.type_bounds.iter().all(|bound| {
        let Some(found) = bindings.get(&bound.type_param) else {
            return false;
        };
        bound
            .traits
            .iter()
            .all(|trait_name| type_satisfies_trait(found, trait_name, locals, program, visiting))
    });
    bounds_hold.then_some(bindings)
}

fn type_satisfies_trait(
    ty: &Type,
    trait_name: &str,
    locals: &LocalTypeEnv,
    program: &Program,
    visiting: &mut BTreeSet<String>,
) -> bool {
    if let Type::Named(name) = ty {
        if locals.is_type_param(name) {
            return locals.has_trait_bound(name, trait_name);
        }
    }
    if crate::builtins::is_bound(trait_name)
        && !program.traits().any(|decl| decl.name == trait_name)
    {
        return builtin_bound_admits(ty, trait_name);
    }
    if trait_name != "Eq" {
        let key = format!("{trait_name}:{}", ty.to_agent());
        if !visiting.insert(key.clone()) {
            return false;
        }
        let result = program.trait_impls().any(|implementation| {
            implementation.trait_name == trait_name
                && trait_impl_applies(implementation, ty, locals, program, visiting)
        });
        visiting.remove(&key);
        return result;
    }
    match ty {
        Type::Unknown => true,
        Type::Bool | Type::Primitive(_) => true,
        Type::Named(name) => {
            let key = format!("named:{name}");
            if !visiting.insert(key.clone()) {
                return false;
            }
            let result = if let Some(decl) = program.structs().find(|decl| decl.name == *name) {
                decl.fields
                    .iter()
                    .all(|field| type_satisfies_trait(&field.ty, "Eq", locals, program, visiting))
            } else if let Some(decl) = program.enums().find(|decl| decl.name == *name) {
                decl.variants.iter().all(|variant| {
                    variant.payload.as_ref().is_none_or(|payload| {
                        type_satisfies_trait(payload, "Eq", locals, program, visiting)
                    })
                })
            } else {
                false
            };
            visiting.remove(&key);
            result
        }
        Type::Generic { name, args }
            if matches!(
                name.as_str(),
                "Vec" | "Map" | "Option" | "Result" | crate::ast::TUPLE
            ) =>
        {
            args.iter()
                .all(|arg| type_satisfies_trait(arg, "Eq", locals, program, visiting))
        }
        Type::Generic { .. } if program.struct_of(ty).is_some() => {
            let key = format!("named:{}", ty.to_agent());
            if !visiting.insert(key.clone()) {
                return true;
            }
            let decl = program.struct_of(ty).expect("checked");
            let result = decl
                .fields
                .iter()
                .all(|field| type_satisfies_trait(&field.ty, "Eq", locals, program, visiting));
            visiting.remove(&key);
            result
        }
        Type::Array { elem, .. } => type_satisfies_trait(elem, "Eq", locals, program, visiting),
        Type::Generic { .. } | Type::Slice { .. } | Type::Pointer { .. } | Type::Void => false,
    }
}

fn numeric_operands_compatible(left: &Type, right: &Type) -> bool {
    left == right || is_assignable(left, right) || is_assignable(right, left)
}

fn arithmetic_result(left: &Type, right: &Type) -> Type {
    if matches!(left, Type::Primitive(name) if name == "$float")
        && matches!(right, Type::Primitive(name) if name == "$float")
    {
        return Type::Primitive("$float".to_string());
    }
    if matches!(left, Type::Primitive(name) if name == "$float") {
        return if right.is_float() {
            right.clone()
        } else {
            Type::Primitive("f32".to_string())
        };
    }
    if matches!(right, Type::Primitive(name) if name == "$float") {
        return if left.is_float() {
            left.clone()
        } else {
            Type::Primitive("f32".to_string())
        };
    }
    if !left.is_literal() {
        left.clone()
    } else if !right.is_literal() {
        right.clone()
    } else {
        Type::Primitive("$int".to_string())
    }
}

fn integer_literal_value(expr: &Expr) -> Option<i128> {
    match expr {
        Expr::Int(value) => Some(i128::from(*value)),
        Expr::Unary { op, expr } if op == "-" => match expr.as_ref() {
            Expr::Int(value) => Some(-i128::from(*value)),
            _ => None,
        },
        _ => None,
    }
}

fn integer_bounds(ty: &Type) -> Option<(i128, i128)> {
    let Type::Primitive(name) = ty else {
        return None;
    };
    match name.as_str() {
        "u8" => Some((0, i128::from(u8::MAX))),
        "u16" => Some((0, i128::from(u16::MAX))),
        "u32" => Some((0, i128::from(u32::MAX))),
        "u64" => Some((0, i128::from(u64::MAX))),
        "usize" => Some((0, i128::from(u64::MAX))),
        "i8" => Some((i128::from(i8::MIN), i128::from(i8::MAX))),
        "i16" => Some((i128::from(i16::MIN), i128::from(i16::MAX))),
        "i32" => Some((i128::from(i32::MIN), i128::from(i32::MAX))),
        "i64" | "isize" => Some((i128::from(i64::MIN), i128::from(i64::MAX))),
        _ => None,
    }
}
