use crate::ast::{
    AsmBlock, Attribute, BlobPayload, BlobSection, Capsule, CapsuleBinding, CapsuleFixture,
    CellBody, CellDecl, ConstDecl, DataSection, EnumDecl, Expr, FunctionDecl, Item, NoteNode,
    PipelineDecl, Program, SectionMeta, ShareDecl, Stmt, StructDecl, TestDecl, TestExpectation,
    TraitDecl, TraitImplDecl,
};

pub fn format_human(program: &Program) -> String {
    // A file that declares elisions is written as it declares, so `fgx fmt`
    // keeps its style; `elide::explicit` gives the other.
    let elided;
    let program = if program.elide.any() {
        elided = crate::elide::elided(program);
        &elided
    } else {
        program
    };
    let mut out = header_text(program, "module", "import");
    if program.elide.any() {
        out.push_str(&format!("@elide({})\n\n", program.elide.names().join(", ")));
    }
    for (idx, item) in program.items.iter().enumerate() {
        if idx > 0 && !consts_in_a_row(program, idx) {
            out.push_str("\n\n");
        }
        let start = out.len();
        match item {
            Item::Const(decl) => format_const(&mut out, decl, false),
            Item::Struct(decl) => format_struct_human(&mut out, decl),
            Item::Enum(decl) => format_enum_human(&mut out, decl),
            Item::Trait(decl) => format_trait_human(&mut out, decl),
            Item::TraitImpl(decl) => format_trait_impl_human(&mut out, decl),
            Item::Function(function) => format_function_human(&mut out, function),
            Item::Test(test) => format_test_human(&mut out, test),
            Item::Capsule(capsule) => format_capsule_human(&mut out, capsule),
            Item::Share(share) => format_share_human(&mut out, share),
            Item::Pipeline(pipeline) => format_pipeline_human(&mut out, pipeline),
            Item::Data(section) => format_data_human(&mut out, section),
            Item::Blob(section) => format_blob_human(&mut out, section),
            Item::Note(note) => format_note_human(&mut out, note),
            Item::Cell(cell) => format_cell_human(&mut out, cell),
        }
        mark_export(&mut out, start, program, item, '@');
    }
    finish_document(out)
}

pub fn format_agent(program: &Program) -> String {
    let elided;
    let program = if program.elide.any() {
        elided = crate::elide::elided(program);
        &elided
    } else {
        program
    };
    let mut out = header_text(program, "M", "I");
    if program.elide.any() {
        out.push_str(&format!("ELIDE {}\n", program.elide.names().join(",")));
    }
    for (idx, item) in program.items.iter().enumerate() {
        if idx > 0 && !consts_in_a_row(program, idx) {
            out.push_str("\n\n");
        }
        let start = out.len();
        match item {
            Item::Const(decl) => format_const(&mut out, decl, true),
            Item::Struct(decl) => format_struct_agent(&mut out, decl),
            Item::Enum(decl) => format_enum_agent(&mut out, decl),
            Item::Trait(decl) => format_trait_agent(&mut out, decl),
            Item::TraitImpl(decl) => format_trait_impl_agent(&mut out, decl),
            Item::Function(function) => format_function_agent(&mut out, function),
            Item::Test(test) => format_test_agent(&mut out, test),
            Item::Capsule(capsule) => format_capsule_agent(&mut out, capsule),
            Item::Share(share) => format_share_agent(&mut out, share),
            Item::Pipeline(pipeline) => format_pipeline_agent(&mut out, pipeline),
            Item::Data(section) => format_data_agent(&mut out, section),
            Item::Blob(section) => format_blob_agent(&mut out, section),
            Item::Note(note) => format_note_agent(&mut out, note),
            Item::Cell(cell) => format_cell_agent(&mut out, cell),
        }
        mark_export(&mut out, start, program, item, 'A');
    }
    // Render high-frequency builtins with their short two-letter aliases.
    finish_document(crate::prelude::apply_aliases(&out))
}

/// A file's `module` and `import` lines, above its items.
fn header_text(program: &Program, module: &str, import: &str) -> String {
    let mut out = String::new();
    if let Some(name) = &program.header.module {
        out.push_str(&format!("{module} {name}\n"));
    }
    for name in &program.header.imports {
        out.push_str(&format!("{import} {name}\n"));
    }
    if !out.is_empty() && !program.items.is_empty() {
        out.push('\n');
    }
    out
}

/// Put an exported item's `pub` or `export` back on the line that names it,
/// below any attributes, which start with `attribute`.
fn mark_export(out: &mut String, start: usize, program: &Program, item: &Item, attribute: char) {
    let Some(word) = program.header.exported.get(crate::section::item_id(item)) else {
        return;
    };
    let mut at = start;
    for line in out[start..].split_inclusive('\n') {
        let is_attribute = if attribute == '@' {
            line.starts_with('@')
        } else {
            line.starts_with("A ")
        };
        if !line.trim().is_empty() && !is_attribute {
            break;
        }
        at += line.len();
    }
    let word = if attribute == '@' {
        word.clone()
    } else {
        word.to_uppercase()
    };
    out.insert_str(at, &format!("{word} "));
}

fn finish_document(out: String) -> String {
    format!("{}\n", out.trim_end_matches('\n'))
}

fn format_struct_human(out: &mut String, decl: &StructDecl) {
    format_attrs_human(out, &decl.attrs, 0);
    let params = format_decl_type_params(&decl.type_params, &[]);
    out.push_str(&format!("struct {}{params}:\n", decl.name));
    for field in &decl.fields {
        format_attrs_human(out, &field.attrs, 1);
        out.push_str(&format!("    {}: {}\n", field.name, field.ty.to_human()));
    }
}

fn format_enum_human(out: &mut String, decl: &EnumDecl) {
    format_attrs_human(out, &decl.attrs, 0);
    out.push_str(&format!("enum {}:\n", decl.name));
    for variant in &decl.variants {
        match &variant.payload {
            Some(ty) if ty.tuple_parts().is_some() => {
                out.push_str(&format!("    {}{}\n", variant.name, ty.to_human()));
            }
            Some(ty) => out.push_str(&format!("    {}({})\n", variant.name, ty.to_human())),
            None => out.push_str(&format!("    {}\n", variant.name)),
        }
    }
}

fn format_enum_agent(out: &mut String, decl: &EnumDecl) {
    // Dense agent keyword: EN = enum; variants on one line, ';'-separated.
    // `variant_repr` renders the optional payload as `Name(Type)`.
    let variants = decl
        .variants
        .iter()
        .map(crate::ast::variant_repr)
        .collect::<Vec<_>>()
        .join("; ");
    out.push_str(&format!("EN {} {{ {} }}\n", decl.name, variants));
}

fn format_trait_human(out: &mut String, decl: &TraitDecl) {
    format_attrs_human(out, &decl.attrs, 0);
    out.push_str(&format!("trait {}:\n", decl.name));
    for associated_type in &decl.associated_types {
        out.push_str(&format!("    requires type {}\n", associated_type.name));
    }
    for method in &decl.methods {
        let params = method
            .params
            .iter()
            .map(|p| format!("{}: {}", p.name, p.human_type()))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "    requires {}({}) -> {}{}\n",
            method.name,
            params,
            method.ret.to_human(),
            method
                .default_function
                .as_ref()
                .map_or(String::new(), |function| format!(" default {function}"))
        ));
    }
    for constant in &decl.constants {
        out.push_str(&format!(
            "    requires const {}: {}\n",
            constant.name,
            constant.ty.to_human()
        ));
    }
}

fn format_trait_impl_human(out: &mut String, decl: &TraitImplDecl) {
    format_attrs_human(out, &decl.attrs, 0);
    out.push_str(&format!(
        "impl{} {} for {}:\n",
        format_decl_type_params(&decl.type_params, &decl.type_bounds),
        decl.trait_name,
        decl.for_type.to_human()
    ));
    for associated_type in &decl.associated_types {
        out.push_str(&format!(
            "    type {} = {}\n",
            associated_type.name,
            associated_type.ty.to_human()
        ));
    }
    for method in &decl.methods {
        out.push_str(&format!("    {} = {}\n", method.method, method.function));
    }
    for constant in &decl.constants {
        out.push_str(&format!(
            "    const {} = {}\n",
            constant.name,
            format_expr(&constant.value)
        ));
    }
}

fn format_trait_agent(out: &mut String, decl: &TraitDecl) {
    format_attrs_agent(out, &decl.attrs);
    out.push_str(&format!("TR {} {{\n", decl.name));
    for associated_type in &decl.associated_types {
        out.push_str(&format!("  TYPE {}\n", associated_type.name));
    }
    for method in &decl.methods {
        let params = method
            .params
            .iter()
            .map(|p| format!("{} {}", p.name, p.agent_type()))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "  REQ {}({}) -> {}{}\n",
            method.name,
            params,
            method.ret.to_agent(),
            method
                .default_function
                .as_ref()
                .map_or(String::new(), |function| format!(" DEFAULT {function}"))
        ));
    }
    for constant in &decl.constants {
        out.push_str(&format!(
            "  CONST {} {}\n",
            constant.name,
            constant.ty.to_agent()
        ));
    }
    out.push_str("}\n");
}

fn format_trait_impl_agent(out: &mut String, decl: &TraitImplDecl) {
    format_attrs_agent(out, &decl.attrs);
    out.push_str(&format!(
        "IM{} {} {} {{\n",
        format_decl_type_params(&decl.type_params, &decl.type_bounds),
        decl.trait_name,
        decl.for_type.to_agent()
    ));
    for associated_type in &decl.associated_types {
        out.push_str(&format!(
            "  TYPE {} = {}\n",
            associated_type.name,
            associated_type.ty.to_agent()
        ));
    }
    for method in &decl.methods {
        out.push_str(&format!("  BIND {} {}\n", method.method, method.function));
    }
    for constant in &decl.constants {
        out.push_str(&format!(
            "  CONST {} = {}\n",
            constant.name,
            format_expr(&constant.value)
        ));
    }
    out.push_str("}\n");
}

/// `[T, U]` when a function is generic (lang.4); empty otherwise. Identical on
/// both syntax surfaces (brackets are already the dense form).
fn format_decl_type_params(
    type_params: &[String],
    type_bounds: &[crate::ast::TypeParamBound],
) -> String {
    if type_params.is_empty() {
        String::new()
    } else {
        let params = type_params
            .iter()
            .map(|param| {
                let bounds = type_bounds
                    .iter()
                    .find(|bound| bound.type_param == *param)
                    .map_or(&[][..], |bound| bound.traits.as_slice());
                if bounds.is_empty() {
                    param.clone()
                } else {
                    format!("{param}: {}", bounds.join(" + "))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{params}]")
    }
}

fn format_type_params(function: &FunctionDecl) -> String {
    format_decl_type_params(&function.type_params, &function.type_bounds)
}

fn format_function_human(out: &mut String, function: &FunctionDecl) {
    format_attrs_human(out, &function.attrs, 0);
    let params = function
        .params
        .iter()
        .map(|param| format!("{}: {}", param.name, param.human_type()))
        .collect::<Vec<_>>()
        .join(", ");
    let head = format!(
        "{}fn {}{}(",
        if function.unsafe_fn { "unsafe " } else { "" },
        function.name,
        format_type_params(function)
    );
    let tail = format!(
        ") -> {}{}:\n",
        function.ret.to_human(),
        format_effects_human(&function.effects)
    );
    let length = [&head, &params, &tail]
        .iter()
        .map(|part| part.chars().count())
        .sum::<usize>();
    if length > HUMAN_LINE + 1 && function.params.len() > 1 {
        out.push_str(&format!("{head}\n"));
        for param in &function.params {
            out.push_str(&format!("    {}: {},\n", param.name, param.human_type()));
        }
        out.push_str(&tail);
    } else {
        out.push_str(&format!("{head}{params}{tail}"));
    }
    format_stmts_human(out, &function.body, 1);
}

fn format_test_human(out: &mut String, test: &TestDecl) {
    if test.xfail {
        out.push_str("xfail ");
    }
    out.push_str(&format!("test {}:\n", quoted_string(&test.name)));
    for expectation in &test.expectations {
        match expectation {
            TestExpectation::Expr { expr } => {
                out.push_str(&format!("    expect {}\n", format_expr(expr)));
            }
            TestExpectation::Diagnostic { code } => {
                out.push_str(&format!("    expect_diagnostic {code}\n"));
            }
        }
    }
}

fn format_attrs_human(out: &mut String, attrs: &[Attribute], level: usize) {
    let pad = "    ".repeat(level);
    for attr in attrs {
        out.push_str(&pad);
        out.push('@');
        out.push_str(&format_attr_body(attr, true));
        out.push('\n');
    }
}

fn format_effects_human(effects: &[String]) -> String {
    if effects.is_empty() {
        String::new()
    } else {
        format!(" effects [{}]", effects.join(", "))
    }
}

/// The pattern, the body, and the `else` of a match written `if let`: two
/// arms, the second `_`. A match of any other shape prints as a match.
fn if_let_parts(stmt: &Stmt) -> Option<(&crate::ast::Pattern, &[Stmt], &[Stmt])> {
    match stmt {
        Stmt::Match {
            arms, if_let: true, ..
        } => match arms.as_slice() {
            [first, second] if matches!(second.pattern, crate::ast::Pattern::Wildcard) => {
                Some((&first.pattern, &first.body, &second.body))
            }
            _ => None,
        },
        _ => None,
    }
}

/// How long a line of the human view gets before a list, a map, or a call in
/// it is written with one entry per line. The agent view is never wrapped.
const HUMAN_LINE: usize = 100;

/// An expression in `.fgx` that starts `used` columns into its line: on that
/// line if it fits, and otherwise with the entries of its outermost list, map,
/// tuple, or call on lines of their own, one level deeper than `level`.
fn format_wrapped(expr: &Expr, level: usize, used: usize) -> String {
    let line = format_expr(expr);
    if used + line.chars().count() <= HUMAN_LINE {
        return line;
    }
    let Some((open, entries, close)) = wrappable(expr) else {
        return line;
    };
    let pad = "    ".repeat(level + 1);
    // What holds one thing holds on to it: `println(join(` ... `))`.
    if let [(label, only)] = entries.as_slice() {
        if wrappable(only).is_none() {
            return line;
        }
        let head = format!("{open}{label}");
        let inside = format_wrapped(only, level, used + head.chars().count());
        return format!("{head}{inside}{close}");
    }
    let mut out = format!("{open}\n");
    // Numbers and the like are packed, as many to a line as fit.
    let short = |entry: &(String, &Expr)| {
        entry.0.is_empty() && matches!(entry.1, Expr::Int(_) | Expr::Float(_) | Expr::Bool(_))
    };
    if entries.iter().all(short) {
        let mut row = pad.clone();
        for (_, entry) in &entries {
            let entry = format!("{},", format_expr(entry));
            if row.len() > pad.len() && row.len() + 1 + entry.len() > HUMAN_LINE {
                out.push_str(&row);
                out.push('\n');
                row = pad.clone();
            } else if row.len() > pad.len() {
                row.push(' ');
            }
            row.push_str(&entry);
        }
        out.push_str(&row);
        out.push('\n');
    } else {
        for (label, entry) in &entries {
            let head = format!("{pad}{label}");
            // One column is for the comma.
            let entry = format_wrapped(entry, level + 1, head.chars().count() + 1);
            out.push_str(&format!("{head}{entry},\n"));
        }
    }
    out.push_str(&"    ".repeat(level));
    out.push_str(close);
    out
}

/// What an expression can be broken into: its text up to its first entry, each
/// entry with what is written before it, a label or a key, and its closing
/// bracket.
#[allow(clippy::type_complexity)]
fn wrappable(expr: &Expr) -> Option<(String, Vec<(String, &Expr)>, &'static str)> {
    match expr {
        Expr::Array(items) if !items.is_empty() => {
            let entries = items.iter().map(|item| (String::new(), item)).collect();
            Some(("[".to_string(), entries, "]"))
        }
        Expr::Call {
            name,
            args,
            method,
            labels,
        } => {
            if let Some((keys, values)) = map_literal(name, args, *method, labels) {
                let entries = keys.iter().zip(values);
                let entries = entries
                    .map(|(key, value)| (format!("{}: ", format_expr(key)), value))
                    .collect::<Vec<_>>();
                return (!entries.is_empty()).then(|| ("{".to_string(), entries, "}"));
            }
            let (open, skip) = match args.first() {
                _ if name == crate::ast::TUPLE => ("(".to_string(), 0),
                Some(receiver) if *method => {
                    (format!("{}.{name}(", format_postfix_base(receiver)), 1)
                }
                _ => (format!("{name}("), 0),
            };
            let entries = args
                .iter()
                .enumerate()
                .skip(skip)
                .map(|(index, arg)| match labels.get(index) {
                    Some(Some(label)) => (format!("{label}: "), arg),
                    _ => (String::new(), arg),
                })
                .collect::<Vec<_>>();
            (!entries.is_empty()).then_some((open, entries, ")"))
        }
        _ => None,
    }
}

/// A statement's whole value in `.fgx`, `used` columns into its line: a string
/// of several lines as a text block, its lines one level deeper than the
/// statement, and anything else as `format_wrapped` writes it. Only text a
/// block can hold exactly is written as one: no `"""`, no tab, no other
/// control character but the newline.
fn format_value_human(expr: &Expr, level: usize, used: usize) -> String {
    let Expr::String(text) = expr else {
        return format_wrapped(expr, level, used);
    };
    let fits = text.contains('\n')
        && !text.contains("\"\"\"")
        && !text.chars().any(|ch| ch.is_control() && ch != '\n')
        && !text
            .lines()
            .any(|line| line.trim_start().starts_with("\"\"\""));
    if !fits {
        return format_expr(expr);
    }
    let pad = "    ".repeat(level + 1);
    let mut block = String::from("\"\"\"\n");
    for line in text.split('\n') {
        if !line.is_empty() {
            block.push_str(&pad);
            block.push_str(line);
        }
        block.push('\n');
    }
    block.push_str(&pad);
    block.push_str("\"\"\"");
    block
}

fn format_stmts_human(out: &mut String, body: &[Stmt], level: usize) {
    for stmt in body.iter().filter(|stmt| !stmt.is_tuple_part()) {
        let pad = "    ".repeat(level);
        match stmt {
            Stmt::Let { name, ty, expr } => {
                let name = crate::ast::spell_binding(name);
                let head = match ty {
                    Some(ty) => format!("{pad}let {name}: {} = ", ty.to_human()),
                    None => format!("{pad}let {name} = "),
                };
                let value = format_value_human(expr, level, head.chars().count());
                out.push_str(&format!("{head}{value}\n"));
            }
            Stmt::Return(Some(expr)) => {
                let value = format_value_human(expr, level, pad.len() + "return ".len());
                out.push_str(&format!("{pad}return {value}\n"));
            }
            Stmt::Return(None) => {
                out.push_str(&format!("{pad}return\n"));
            }
            Stmt::Break => out.push_str(&format!("{pad}break\n")),
            Stmt::Continue => out.push_str(&format!("{pad}continue\n")),
            Stmt::Require(expr) => {
                out.push_str(&format!("{pad}require {}\n", format_expr(expr)));
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push_str(&format!("{pad}if {}:\n", format_expr(cond)));
                format_stmts_human(out, then_body, level + 1);
                // Flatten an `else { if … }` chain into `else if …:`.
                let mut chain: &[Stmt] = else_body;
                loop {
                    if chain.is_empty() {
                        break;
                    }
                    if let [Stmt::If {
                        cond,
                        then_body,
                        else_body,
                    }] = chain
                    {
                        out.push_str(&format!("{pad}else if {}:\n", format_expr(cond)));
                        format_stmts_human(out, then_body, level + 1);
                        chain = else_body;
                        continue;
                    }
                    out.push_str(&format!("{pad}else:\n"));
                    format_stmts_human(out, chain, level + 1);
                    break;
                }
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let counter = match var_ty {
                    Some(ty) => format!("{var}: {}", ty.to_human()),
                    None => var.clone(),
                };
                out.push_str(&format!(
                    "{pad}for {counter} in {} .. {}:\n",
                    format_expr(start),
                    format_expr(end)
                ));
                format_stmts_human(out, body, level + 1);
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                let var = crate::ast::spell_binding(var);
                let names = match key {
                    Some(key) => format!("{key}, {var}"),
                    None => var.into_owned(),
                };
                out.push_str(&format!("{pad}for {names} in {}:\n", format_expr(iterable)));
                format_stmts_human(out, body, level + 1);
            }
            Stmt::While { cond, body } => {
                out.push_str(&format!("{pad}while {}:\n", format_expr(cond)));
                format_stmts_human(out, body, level + 1);
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                if let Some((pattern, then_body, else_body)) = if_let_parts(stmt) {
                    out.push_str(&format!(
                        "{pad}if let {} = {}:\n",
                        crate::ast::pattern_to_string(pattern),
                        format_expr(scrutinee)
                    ));
                    format_stmts_human(out, then_body, level + 1);
                    if !else_body.is_empty() {
                        out.push_str(&format!("{pad}else:\n"));
                        format_stmts_human(out, else_body, level + 1);
                    }
                    continue;
                }
                out.push_str(&format!("{pad}match {}:\n", format_expr(scrutinee)));
                let arm_pad = "    ".repeat(level + 1);
                for arm in arms {
                    out.push_str(&format!(
                        "{arm_pad}case {}:\n",
                        crate::ast::pattern_to_string(&arm.pattern)
                    ));
                    format_stmts_human(out, &arm.body, level + 2);
                }
            }
            Stmt::Assign { target, expr, .. } => {
                let (op, value) = compound_parts(stmt).unwrap_or(("", expr));
                let head = format!("{pad}{} {op}= ", format_expr(target));
                let value = format_wrapped(value, level, head.chars().count());
                out.push_str(&format!("{head}{value}\n"));
            }
            Stmt::Expr(expr) => {
                // A call whose one argument is text of several lines takes a
                // text block, `println("""` ... `""")`.
                let text_call = match expr {
                    Expr::Call {
                        name,
                        args,
                        method: false,
                        labels,
                    } if labels.is_empty() && matches!(args.as_slice(), [Expr::String(_)]) => {
                        let block = format_value_human(&args[0], level, pad.len());
                        block
                            .starts_with("\"\"\"")
                            .then(|| format!("{name}({block})"))
                    }
                    _ => None,
                };
                let shown = text_call.unwrap_or_else(|| format_wrapped(expr, level, pad.len()));
                out.push_str(&format!("{pad}{shown}\n"));
            }
            Stmt::Asm(asm) => {
                format_asm_human(out, asm, level);
            }
        }
    }
}

fn format_asm_human(out: &mut String, asm: &AsmBlock, level: usize) {
    let pad = "    ".repeat(level);
    let inner = "    ".repeat(level + 1);
    out.push_str(&format!("{pad}asm {}:\n", asm.target));
    for input in &asm.inputs {
        out.push_str(&format!("{inner}in {}: {}\n", input.register, input.value));
    }
    for output in &asm.outputs {
        out.push_str(&format!(
            "{inner}out {}: {}\n",
            output.register, output.value
        ));
    }
    for clobber in &asm.clobbers {
        out.push_str(&format!("{inner}clobber {clobber}\n"));
    }
    for op in &asm.ops {
        out.push_str(&format!("{inner}op {}\n", op.join(" ")));
    }
}

fn format_struct_agent(out: &mut String, decl: &StructDecl) {
    format_attrs_agent(out, &decl.attrs);
    let fields = decl
        .fields
        .iter()
        .map(|field| {
            let attrs = if field.attrs.is_empty() {
                String::new()
            } else {
                format!(
                    " {}",
                    field
                        .attrs
                        .iter()
                        .map(|attr| format!("@{}", format_attr_body(attr, false)))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            };
            format!("{} {}{}", field.name, field.ty.to_agent(), attrs)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let params = format_decl_type_params(&decl.type_params, &[]);
    out.push_str(&format!("S {}{params} {{ {} }}\n", decl.name, fields));
}

fn format_function_agent(out: &mut String, function: &FunctionDecl) {
    format_attrs_agent(out, &function.attrs);
    let params = function
        .params
        .iter()
        .map(|param| format!("{} {}", param.name, param.agent_type()))
        .collect::<Vec<_>>()
        .join(", ");
    if function.unsafe_fn {
        out.push_str("UF ");
    } else {
        out.push_str("F ");
    }
    out.push_str(&format!(
        "{}{}({}) -> {}{} {{\n",
        function.name,
        format_type_params(function),
        params,
        function.ret.to_agent(),
        format_effects_agent(&function.effects)
    ));
    format_stmts_agent(out, &function.body, 1);
    out.push_str("}\n");
}

fn format_test_agent(out: &mut String, test: &TestDecl) {
    if test.xfail {
        out.push_str("XTEST ");
    } else {
        out.push_str("TEST ");
    }
    out.push_str(&format!("{} {{\n", quoted_string(&test.name)));
    for expectation in &test.expectations {
        match expectation {
            TestExpectation::Expr { expr } => {
                out.push_str(&format!("  EXPECT {}\n", format_expr(expr)));
            }
            TestExpectation::Diagnostic { code } => {
                out.push_str(&format!("  EXPECT_DIAGNOSTIC {code}\n"));
            }
        }
    }
    out.push_str("}\n");
}

/// Consts declared one after another are one block, with no blank lines
/// between them.
fn consts_in_a_row(program: &Program, idx: usize) -> bool {
    matches!(
        (&program.items[idx - 1], &program.items[idx]),
        (Item::Const(_), Item::Const(_))
    )
}

/// `const LIMIT: i64 = 10` in `.fgx`, `CONST LIMIT i64 = 10` in `.fgai`.
fn format_const(out: &mut String, decl: &ConstDecl, agent: bool) {
    if agent {
        format_attrs_agent(out, &decl.attrs);
        out.push_str(&format!(
            "CONST {} {} = {}\n",
            decl.name,
            decl.ty.to_agent(),
            format_expr(&decl.expr)
        ));
    } else {
        format_attrs_human(out, &decl.attrs, 0);
        out.push_str(&format!(
            "const {}: {} = {}\n",
            decl.name,
            decl.ty.to_human(),
            format_expr(&decl.expr)
        ));
    }
}

fn format_share_human(out: &mut String, share: &ShareDecl) {
    format_attrs_human(out, &share.attrs, 0);
    out.push_str(&format!("share {}: {}", share.name, share.ty.to_human()));
    if let Some(default) = &share.default {
        out.push_str(&format!(" = {}", default.to_literal()));
    }
    out.push('\n');
}

fn format_share_agent(out: &mut String, share: &ShareDecl) {
    format_attrs_agent(out, &share.attrs);
    out.push_str(&format!("SHARE {} {}", share.name, share.ty.to_agent()));
    if let Some(default) = &share.default {
        out.push_str(&format!(" = {}", default.to_literal()));
    }
    out.push('\n');
}

fn format_pipeline_human(out: &mut String, pipeline: &PipelineDecl) {
    format_attrs_human(out, &pipeline.attrs, 0);
    out.push_str(&format!("pipeline {}:\n", pipeline.name));
    for stage in &pipeline.stages {
        out.push_str(&format!("    stage {stage}\n"));
    }
    for edge in &pipeline.edges {
        out.push_str(&format!(
            "    edge {} -> {} via {}\n",
            edge.from, edge.to, edge.share
        ));
    }
}

fn format_pipeline_agent(out: &mut String, pipeline: &PipelineDecl) {
    format_attrs_agent(out, &pipeline.attrs);
    out.push_str(&format!("PIPELINE {}\n", pipeline.name));
    for stage in &pipeline.stages {
        out.push_str(&format!("STAGE {stage}\n"));
    }
    for edge in &pipeline.edges {
        out.push_str(&format!(
            "EDGE {} -> {} VIA {}\n",
            edge.from, edge.to, edge.share
        ));
    }
    out.push_str("ENDPIPELINE\n");
}

fn format_capsule_fixture(fixture: &CapsuleFixture) -> String {
    let render = |values: &[crate::ast::CapsuleValue]| {
        values
            .iter()
            .map(|value| value.to_literal())
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{} -> {}",
        render(&fixture.inputs),
        render(&fixture.outputs)
    )
}

fn capsule_header_suffix(capsule: &Capsule) -> String {
    let mut suffix = String::new();
    if let Some(env) = &capsule.env {
        suffix.push_str(&format!(" env {}", quoted_string(env)));
    }
    if !capsule.effects.is_empty() {
        suffix.push_str(&format!(" effects [{}]", capsule.effects.join(", ")));
    }
    suffix
}

fn format_capsule_human(out: &mut String, capsule: &Capsule) {
    format_attrs_human(out, &capsule.attrs, 0);
    out.push_str(&format!(
        "foreign {} {} version {}{}:\n",
        capsule.name,
        capsule.language,
        quoted_string(&capsule.version),
        capsule_header_suffix(capsule)
    ));
    for input in &capsule.inputs {
        out.push_str(&format!(
            "    input {}: {}\n",
            input.name,
            input.ty.to_human()
        ));
    }
    for output in &capsule.outputs {
        out.push_str(&format!(
            "    output {}: {}\n",
            output.name,
            output.ty.to_human()
        ));
    }
    for dep in &capsule.deps {
        out.push_str(&format!("    dep {}\n", quoted_string(&dep.source)));
    }
    for rule in &capsule.sandbox {
        out.push_str(&format!("    sandbox {}\n", quoted_string(rule)));
    }
    for binding in &capsule.bindings {
        out.push_str(&format!(
            "    bind {} {}\n",
            binding.name,
            binding.mode.as_str()
        ));
    }
    for fixture in &capsule.fixtures {
        out.push_str(&format!("    mock {}\n", format_capsule_fixture(fixture)));
    }
    out.push_str("    code:\n");
    for line in &capsule.code {
        if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str(&format!("        {line}\n"));
        }
    }
}

fn format_capsule_agent(out: &mut String, capsule: &Capsule) {
    format_attrs_agent(out, &capsule.attrs);
    out.push_str(&format!(
        "CAP {} {} {}{}\n",
        capsule.name,
        capsule.language,
        quoted_string(&capsule.version),
        capsule_header_suffix(capsule)
    ));
    let binding = |out: &mut String, label: &str, bindings: &[CapsuleBinding]| {
        for b in bindings {
            out.push_str(&format!("  {label} {} {}\n", b.name, b.ty.to_agent()));
        }
    };
    binding(out, "IN", &capsule.inputs);
    binding(out, "OUT", &capsule.outputs);
    for dep in &capsule.deps {
        out.push_str(&format!("  DEP {}\n", quoted_string(&dep.source)));
    }
    for rule in &capsule.sandbox {
        out.push_str(&format!("  SBX {}\n", quoted_string(rule)));
    }
    for binding in &capsule.bindings {
        out.push_str(&format!(
            "  BIND {} {}\n",
            binding.name,
            binding.mode.as_str()
        ));
    }
    for fixture in &capsule.fixtures {
        out.push_str(&format!("  MOCK {}\n", format_capsule_fixture(fixture)));
    }
    out.push_str(&format!("  CODE {}\n", capsule.code.len()));
    for line in &capsule.code {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDCAP\n");
}

fn format_attrs_agent(out: &mut String, attrs: &[Attribute]) {
    for attr in attrs {
        out.push_str("A ");
        out.push_str(&format_attr_body(attr, false));
        out.push('\n');
    }
}

fn format_attr_body(attr: &Attribute, human_spacing: bool) -> String {
    if attr.args.is_empty() {
        attr.name.clone()
    } else {
        let separator = if human_spacing { ", " } else { "," };
        format!("{}({})", attr.name, attr.args.join(separator))
    }
}

fn format_effects_agent(effects: &[String]) -> String {
    if effects.is_empty() {
        String::new()
    } else {
        format!(" effects[{}]", effects.join(","))
    }
}

fn format_stmts_agent(out: &mut String, body: &[Stmt], level: usize) {
    let pad = "  ".repeat(level);
    for stmt in body.iter().filter(|stmt| !stmt.is_tuple_part()) {
        match stmt {
            Stmt::Let { name, ty, expr } => {
                let name = crate::ast::spell_binding(name);
                if let Some(ty) = ty {
                    out.push_str(&format!(
                        "{pad}LET {name}: {} = {}\n",
                        ty.to_agent(),
                        format_expr(expr)
                    ));
                } else {
                    out.push_str(&format!("{pad}LET {name} = {}\n", format_expr(expr)));
                }
            }
            Stmt::Return(Some(expr)) => out.push_str(&format!("{pad}R {}\n", format_expr(expr))),
            Stmt::Return(None) => out.push_str(&format!("{pad}R\n")),
            Stmt::Break => out.push_str(&format!("{pad}BR\n")),
            Stmt::Continue => out.push_str(&format!("{pad}CN\n")),
            Stmt::Require(expr) => out.push_str(&format!("{pad}REQ {}\n", format_expr(expr))),
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push_str(&format!("{pad}IF {} {{\n", format_expr(cond)));
                format_stmts_agent(out, then_body, level + 1);
                out.push_str(&format!("{pad}}}\n"));
                // Dense agent keywords: EL = else, EI = else if.
                let mut chain: &[Stmt] = else_body;
                loop {
                    if chain.is_empty() {
                        break;
                    }
                    if let [Stmt::If {
                        cond,
                        then_body,
                        else_body,
                    }] = chain
                    {
                        out.push_str(&format!("{pad}EI {} {{\n", format_expr(cond)));
                        format_stmts_agent(out, then_body, level + 1);
                        out.push_str(&format!("{pad}}}\n"));
                        chain = else_body;
                        continue;
                    }
                    out.push_str(&format!("{pad}EL {{\n"));
                    format_stmts_agent(out, chain, level + 1);
                    out.push_str(&format!("{pad}}}\n"));
                    break;
                }
            }
            Stmt::For {
                var,
                var_ty,
                start,
                end,
                body,
            } => {
                let counter = match var_ty {
                    Some(ty) => format!("{var}:{}", ty.to_agent()),
                    None => var.clone(),
                };
                // The start is one word, so one with a space in it is
                // parenthesized: `FOR i (a + 1) n {`.
                let start = format_expr(start);
                let start = if start.contains(char::is_whitespace) {
                    format!("({start})")
                } else {
                    start
                };
                out.push_str(&format!(
                    "{pad}FOR {counter} {start} {} {{\n",
                    format_expr(end)
                ));
                format_stmts_agent(out, body, level + 1);
                out.push_str(&format!("{pad}}}\n"));
            }
            Stmt::ForEach {
                key,
                var,
                iterable,
                body,
            } => {
                let var = crate::ast::spell_binding(var);
                let names = match key {
                    Some(key) => format!("{key},{var}"),
                    None => var.into_owned(),
                }
                .replace(' ', "");
                out.push_str(&format!("{pad}FE {names} {} {{\n", format_expr(iterable)));
                format_stmts_agent(out, body, level + 1);
                out.push_str(&format!("{pad}}}\n"));
            }
            Stmt::While { cond, body } => {
                // Dense agent keyword: WH = while.
                out.push_str(&format!("{pad}WH {} {{\n", format_expr(cond)));
                format_stmts_agent(out, body, level + 1);
                out.push_str(&format!("{pad}}}\n"));
            }
            Stmt::Match { scrutinee, .. } if if_let_parts(stmt).is_some() => {
                let (pattern, then_body, else_body) = if_let_parts(stmt).expect("checked");
                out.push_str(&format!(
                    "{pad}IF LET {} = {} {{\n",
                    crate::ast::pattern_to_string(pattern),
                    format_expr(scrutinee)
                ));
                format_stmts_agent(out, then_body, level + 1);
                out.push_str(&format!("{pad}}}\n"));
                if !else_body.is_empty() {
                    out.push_str(&format!("{pad}EL {{\n"));
                    format_stmts_agent(out, else_body, level + 1);
                    out.push_str(&format!("{pad}}}\n"));
                }
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                // Dense agent keyword: MT = match; each arm is `<pat> => { … }`.
                out.push_str(&format!("{pad}MT {} {{\n", format_expr(scrutinee)));
                let arm_pad = "  ".repeat(level + 1);
                for arm in arms {
                    out.push_str(&format!(
                        "{arm_pad}{} => {{\n",
                        crate::ast::pattern_to_string(&arm.pattern)
                    ));
                    format_stmts_agent(out, &arm.body, level + 2);
                    out.push_str(&format!("{arm_pad}}}\n"));
                }
                out.push_str(&format!("{pad}}}\n"));
            }
            Stmt::Assign { target, expr, .. } => {
                let (op, value) = compound_parts(stmt).unwrap_or(("", expr));
                out.push_str(&format!(
                    "{pad}SET {} {op}= {}\n",
                    format_expr(target),
                    format_expr(value)
                ));
            }
            Stmt::Expr(expr) => out.push_str(&format!("{pad}{}\n", format_expr(expr))),
            Stmt::Asm(asm) => format_asm_agent(out, asm, level),
        }
    }
}

fn format_asm_agent(out: &mut String, asm: &AsmBlock, level: usize) {
    let pad = "  ".repeat(level);
    let inner = "  ".repeat(level + 1);
    out.push_str(&format!("{pad}ASM {} {{\n", asm.target));
    for input in &asm.inputs {
        out.push_str(&format!("{inner}IN {} {}\n", input.register, input.value));
    }
    for output in &asm.outputs {
        out.push_str(&format!(
            "{inner}OUT {} {}\n",
            output.register, output.value
        ));
    }
    for clobber in &asm.clobbers {
        out.push_str(&format!("{inner}CLOBBER {clobber}\n"));
    }
    for op in &asm.ops {
        out.push_str(&format!("{inner}OP {}\n", op.join(" ")));
    }
    out.push_str(&format!("{pad}}}\n"));
}

pub fn format_expr(expr: &Expr) -> String {
    format_expr_prec(expr, 0)
}

/// The keys and values of a call that a map literal writes,
/// `map_of([k, ...], [v, ...])` with lists of one length.
fn map_literal<'e>(
    name: &str,
    args: &'e [Expr],
    method: bool,
    labels: &[Option<String>],
) -> Option<(&'e [Expr], &'e [Expr])> {
    match args {
        [Expr::Array(keys), Expr::Array(values)]
            if name == "map_of" && !method && labels.is_empty() && keys.len() == values.len() =>
        {
            Some((keys, values))
        }
        _ => None,
    }
}

fn format_expr_prec(expr: &Expr, parent_prec: u8) -> String {
    match expr {
        Expr::Int(value) => value.to_string(),
        Expr::Float(value) => float_text(*value),
        Expr::Bool(value) => value.to_string(),
        Expr::String(value) => quoted_string(value),
        Expr::Var(name) => name.clone(),
        Expr::TraitConst {
            trait_name,
            name,
            for_type,
        } => format!("{trait_name}::{name}[{}]", for_type.to_agent()),
        // A closure (lang.4). One rendering on both syntax surfaces: brackets
        // and the pipe form are already dense, and parse_expr is shared.
        // A closure's body runs to the end of the expression, so as an operand
        // it is parenthesized; printed bare it would swallow what follows.
        Expr::Lambda { params, body } => {
            let text = format!(
                "|{}| {}",
                params
                    .iter()
                    .map(|param| format!("{}: {}", param.name, param.human_type()))
                    .collect::<Vec<_>>()
                    .join(", "),
                format_expr_prec(body, 0)
            );
            if parent_prec > 0 {
                format!("({text})")
            } else {
                text
            }
        }
        Expr::Unary { op, expr } => {
            format!("{}{}", op, format_expr_prec(expr, PREFIX_PRECEDENCE))
        }
        Expr::Try(expr) => format!("{}?", format_postfix_base(expr)),
        Expr::Binary { op, left, right } => {
            let prec = expr_precedence(expr);
            let text = format!(
                "{} {} {}",
                format_expr_prec(left, prec),
                op,
                format_expr_prec(right, prec + 1)
            );
            if prec < parent_prec {
                format!("({text})")
            } else {
                text
            }
        }
        // The loosest-binding expression, so parenthesized as any operand. Its
        // value and condition cannot be bare conditionals; its else side can, and
        // nests to the right as it parses.
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            let text = format!(
                "{} if {} else {}",
                format_expr_prec(then_value, 1),
                format_expr_prec(cond, 1),
                format_expr_prec(else_value, 0)
            );
            if parent_prec > 0 {
                format!("({text})")
            } else {
                text
            }
        }
        Expr::Array(items) => format!(
            "[{}]",
            items.iter().map(format_expr).collect::<Vec<_>>().join(", ")
        ),
        Expr::FormatString {
            texts,
            values,
            specs,
        } => crate::ast::format_string_source(texts, values, specs, format_expr),
        Expr::Call {
            name,
            args,
            method,
            labels,
        } => match args.split_first() {
            _ if name == crate::ast::TUPLE => {
                let parts = args.iter().map(format_expr).collect::<Vec<_>>();
                format!("({})", parts.join(", "))
            }
            // `None` holds nothing, so it is written without parentheses.
            None if name == "None" && !*method => name.clone(),
            // `map_of` of two list literals of one length is a map literal.
            _ if map_literal(name, args, *method, labels).is_some() => {
                let (keys, values) = map_literal(name, args, *method, labels).expect("checked");
                let entries = keys
                    .iter()
                    .zip(values)
                    .map(|(key, value)| format!("{}: {}", format_expr(key), format_expr(value)))
                    .collect::<Vec<_>>();
                format!("{{{}}}", entries.join(", "))
            }
            Some((receiver, rest)) if *method => format!(
                "{}.{name}({})",
                format_postfix_base(receiver),
                crate::ast::spell_call_args(rest, labels.get(1..).unwrap_or(&[]), format_expr)
            ),
            _ => format!(
                "{name}({})",
                crate::ast::spell_call_args(args, labels, format_expr)
            ),
        },
        Expr::Cast { ty, expr } => format!("{}({})", ty.to_agent(), format_expr(expr)),
        Expr::Field { base, field } => format!("{}.{}", format_postfix_base(base), field),
        Expr::Index { base, index } => {
            format!("{}[{}]", format_postfix_base(base), format_expr(index))
        }
        Expr::SliceRange { base, start, end } => format!(
            "{}[{} .. {}]",
            format_postfix_base(base),
            format_expr(start),
            format_expr(end)
        ),
    }
}

/// The operand of a postfix — `.field`, `[i]`, `.name(..)` — which binds
/// tighter than every prefix and infix operator, so an operand built from one
/// is parenthesized: `(-x).abs()` is not `-x.abs()`. A number is too, since
/// `3.abs()` would read as the start of a float.
fn format_postfix_base(base: &Expr) -> String {
    match base {
        Expr::Unary { .. } | Expr::Lambda { .. } | Expr::Int(_) | Expr::Float(_) => {
            format!("({})", format_expr(base))
        }
        _ => format_expr_prec(base, POSTFIX_PRECEDENCE),
    }
}

/// The operator and the value a compound assignment was written with:
/// `("+", 1)` for `x += 1`. `None` for a plain assignment.
pub(crate) fn compound_parts(stmt: &Stmt) -> Option<(&str, &Expr)> {
    match stmt {
        Stmt::Assign {
            expr: Expr::Binary { op, right, .. },
            compound: true,
            ..
        } => Some((op, right)),
        _ => None,
    }
}

const PREFIX_PRECEDENCE: u8 = 11;
const POSTFIX_PRECEDENCE: u8 = 12;

fn expr_precedence(expr: &Expr) -> u8 {
    match expr {
        // The parser's table: xor sits between or and and, as in C and Rust.
        Expr::Binary { op, .. } => match op.as_str() {
            "||" => 1,
            "&&" => 2,
            "==" | "!=" => 3,
            "<" | ">" | "<=" | ">=" => 4,
            "|" => 5,
            "^" => 6,
            "&" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => 0,
        },
        Expr::Unary { .. } => PREFIX_PRECEDENCE,
        Expr::Call { .. }
        | Expr::Cast { .. }
        | Expr::Field { .. }
        | Expr::Index { .. }
        | Expr::SliceRange { .. } => POSTFIX_PRECEDENCE,
        _ => POSTFIX_PRECEDENCE + 1,
    }
}

/// A float as its literal is written: `2.0`, not `2`. A format string shows a
/// float the same way, so the text a program prints reads back as the value.
pub(crate) fn float_text(value: f64) -> String {
    let mut text = value.to_string();
    if value.is_finite() && !text.contains('.') {
        text.push_str(".0");
    }
    text
}

fn quoted_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        crate::ast::push_escaped_char(&mut out, ch);
    }
    out.push('"');
    out
}

// ---- Carried sections: data, blobs, and the note graph --------------------
//
// These render in the same shape as a capsule, which is the shape both
// audiences already know: a header line, indented metadata, then one verbatim
// block. The agent view prefixes the block with its line count, so a reader can
// skip a payload without scanning it — the same trick `CODE <n>` uses.

fn format_meta_human(out: &mut String, meta: &SectionMeta) {
    if let Some(created) = &meta.created {
        out.push_str(&format!("    created {}", quoted_string(created)));
        if let Some(by) = &meta.created_by {
            out.push_str(&format!(" by {}", quoted_string(by)));
        }
        out.push('\n');
    }
    if let Some(modified) = &meta.modified {
        out.push_str(&format!("    modified {}", quoted_string(modified)));
        if let Some(by) = &meta.modified_by {
            out.push_str(&format!(" by {}", quoted_string(by)));
        }
        out.push('\n');
    }
}

fn format_verbatim_human(out: &mut String, label: &str, lines: &[String]) {
    out.push_str(&format!("    {label}:\n"));
    for line in lines {
        if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str(&format!("        {line}\n"));
        }
    }
}

fn format_data_human(out: &mut String, section: &DataSection) {
    format_attrs_human(out, &section.attrs, 0);
    out.push_str(&format!("data {} {}:\n", section.name, section.kind));
    format_meta_human(out, &section.meta);
    format_verbatim_human(out, "content", &section.content);
    trim_trailing_newline(out);
}

fn format_blob_human(out: &mut String, section: &BlobSection) {
    format_attrs_human(out, &section.attrs, 0);
    out.push_str(&format!("blob {} {}:\n", section.name, section.media_type));
    format_meta_human(out, &section.meta);
    out.push_str(&format!("    bytes {}\n", section.bytes));
    if let Some(hash) = &section.sha256 {
        out.push_str(&format!("    sha256 {}\n", quoted_string(hash)));
    }
    match &section.payload {
        BlobPayload::Inline(lines) => format_verbatim_human(out, "inline", lines),
        BlobPayload::Store(path) => out.push_str(&format!("    store {}\n", quoted_string(path))),
    }
    trim_trailing_newline(out);
}

fn format_note_human(out: &mut String, note: &NoteNode) {
    format_attrs_human(out, &note.attrs, 0);
    out.push_str(&format!(
        "note {} on {}:\n",
        note.name,
        quoted_string(&note.target)
    ));
    out.push_str(&format!("    by {}\n", quoted_string(&note.author)));
    if let Some(created) = &note.created {
        out.push_str(&format!("    created {}\n", quoted_string(created)));
    }
    if let Some(reply_to) = &note.reply_to {
        out.push_str(&format!("    reply-to {}\n", quoted_string(reply_to)));
    }
    out.push_str(&format!("    status {}\n", quoted_string(&note.status)));
    format_verbatim_human(out, "text", &note.text);
    trim_trailing_newline(out);
}

fn trim_trailing_newline(out: &mut String) {
    while out.ends_with('\n') {
        out.pop();
    }
}

fn format_meta_agent(out: &mut String, meta: &SectionMeta) {
    if let Some(created) = &meta.created {
        out.push_str(&format!("  CRT {}", quoted_string(created)));
        if let Some(by) = &meta.created_by {
            out.push_str(&format!(" BY {}", quoted_string(by)));
        }
        out.push('\n');
    }
    if let Some(modified) = &meta.modified {
        out.push_str(&format!("  MOD {}", quoted_string(modified)));
        if let Some(by) = &meta.modified_by {
            out.push_str(&format!(" BY {}", quoted_string(by)));
        }
        out.push('\n');
    }
}

fn format_verbatim_agent(out: &mut String, label: &str, lines: &[String]) {
    out.push_str(&format!("  {label} {}\n", lines.len()));
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
}

/// One cell as `fgx fmt` writes it, for showing a cell's source on its own.
pub(crate) fn format_cell_source(cell: &CellDecl) -> String {
    let mut out = String::new();
    format_cell_human(&mut out, cell);
    out
}

/// `cell <name> markdown:` with the prose indented, or `cell <name>
/// effects [...]:` with statements, as a function body is written.
fn format_cell_human(out: &mut String, cell: &CellDecl) {
    format_attrs_human(out, &cell.attrs, 0);
    match &cell.body {
        CellBody::Markdown(lines) => {
            out.push_str(&format!("cell {} markdown:\n", cell.name));
            for line in lines {
                if !line.is_empty() {
                    out.push_str("    ");
                    out.push_str(line);
                }
                out.push('\n');
            }
        }
        CellBody::Code { effects, body } => {
            let effects = if effects.is_empty() {
                String::new()
            } else {
                format!(" effects [{}]", effects.join(", "))
            };
            out.push_str(&format!("cell {}{effects}:\n", cell.name));
            format_stmts_human(out, body, 1);
        }
    }
}

/// `CELL <name> effects[...] { ... }`, or `MDCELL <name>` with a counted body,
/// as a data section carries its payload.
fn format_cell_agent(out: &mut String, cell: &CellDecl) {
    format_attrs_agent(out, &cell.attrs);
    match &cell.body {
        CellBody::Markdown(lines) => {
            out.push_str(&format!("MDCELL {}\n", cell.name));
            format_verbatim_agent(out, "BODY", lines);
            out.push_str("ENDCELL");
        }
        CellBody::Code { effects, body } => {
            out.push_str(&format!(
                "CELL {}{} {{\n",
                cell.name,
                format_effects_agent(effects)
            ));
            format_stmts_agent(out, body, 1);
            out.push_str("}\n");
        }
    }
}

fn format_data_agent(out: &mut String, section: &DataSection) {
    format_attrs_agent(out, &section.attrs);
    out.push_str(&format!("DATA {} {}\n", section.name, section.kind));
    format_meta_agent(out, &section.meta);
    format_verbatim_agent(out, "BODY", &section.content);
    out.push_str("ENDDATA");
}

fn format_blob_agent(out: &mut String, section: &BlobSection) {
    format_attrs_agent(out, &section.attrs);
    out.push_str(&format!(
        "BLOB {} {}\n",
        section.name,
        quoted_string(&section.media_type)
    ));
    format_meta_agent(out, &section.meta);
    out.push_str(&format!("  SIZE {}\n", section.bytes));
    if let Some(hash) = &section.sha256 {
        out.push_str(&format!("  HASH {}\n", quoted_string(hash)));
    }
    match &section.payload {
        BlobPayload::Inline(lines) => format_verbatim_agent(out, "B64", lines),
        BlobPayload::Store(path) => out.push_str(&format!("  STORE {}\n", quoted_string(path))),
    }
    out.push_str("ENDBLOB");
}

fn format_note_agent(out: &mut String, note: &NoteNode) {
    format_attrs_agent(out, &note.attrs);
    out.push_str(&format!(
        "NOTE {} ON {}\n",
        note.name,
        quoted_string(&note.target)
    ));
    out.push_str(&format!("  BY {}\n", quoted_string(&note.author)));
    if let Some(created) = &note.created {
        out.push_str(&format!("  CRT {}\n", quoted_string(created)));
    }
    if let Some(reply_to) = &note.reply_to {
        out.push_str(&format!("  RE {}\n", quoted_string(reply_to)));
    }
    out.push_str(&format!("  ST {}\n", quoted_string(&note.status)));
    format_verbatim_agent(out, "TXT", &note.text);
    out.push_str("ENDNOTE");
}
