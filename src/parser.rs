use std::path::Path;

use crate::ast::{
    is_primitive_name, AsmBinding, AsmBlock, Attribute, BlobPayload, BlobSection, Capsule,
    CapsuleBinding, CapsuleDep, CapsuleFixture, CapsuleShareBinding, CapsuleValue, CellBody,
    CellDecl, ConstDecl, DataSection, EnumDecl, EnumVariant, Expr, Field, FunctionDecl, Item,
    MatchArm, NoteNode, Param, Pattern, PipelineDecl, PipelineEdgeDecl, Program, SectionMeta,
    ShareDecl, ShareMode, Stmt, StructDecl, TestDecl, TestExpectation, TraitConstDecl,
    TraitConstImpl, TraitDecl, TraitImplDecl, TraitMethodDecl, TraitMethodImpl, TraitTypeDecl,
    TraitTypeImpl, Type, TypeParamBound,
};
use crate::lexer::{lex, Comment, Token};
use crate::span::{ParseDiagnostic, SourceMap, SourceSpan};

// (name, type_params, type_bounds, unsafe, params, return type, effects)
type FunctionHeader = (
    String,
    Vec<String>,
    Vec<TypeParamBound>,
    bool,
    Vec<Param>,
    Type,
    Vec<String>,
);

/// Split `name[T, U]` into the name and its generic type parameters (lang.4).
/// A plain `name` yields no parameters.
fn split_fn_type_params(raw: &str) -> Result<(String, Vec<String>, Vec<TypeParamBound>), String> {
    let raw = raw.trim();
    let Some(open) = raw.find('[') else {
        return Ok((raw.to_string(), Vec::new(), Vec::new()));
    };
    let inner = raw[open + 1..]
        .strip_suffix(']')
        .ok_or_else(|| format!("type parameter list must close with ']': {raw}"))?;
    let mut params = Vec::new();
    let mut bounds = Vec::new();
    for raw_param in inner.split(',') {
        let raw_param = raw_param.trim();
        if raw_param.is_empty() {
            continue;
        }
        let (name, trait_text) = raw_param
            .split_once(':')
            .map_or((raw_param, None), |(name, traits)| {
                (name.trim(), Some(traits))
            });
        if name.is_empty() {
            return Err(format!("type parameter name must not be empty: {raw}"));
        }
        params.push(name.to_string());
        if let Some(trait_text) = trait_text {
            let traits = trait_text
                .split('+')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            if traits.is_empty() {
                return Err(format!(
                    "type parameter bound must not be empty: {raw_param}"
                ));
            }
            bounds.push(TypeParamBound {
                type_param: name.to_string(),
                traits,
            });
        }
    }
    if params.is_empty() {
        return Err(format!("type parameter list must not be empty: {raw}"));
    }
    Ok((raw[..open].trim().to_string(), params, bounds))
}

fn split_impl_type_params(raw: &str) -> Result<(&str, Vec<String>, Vec<TypeParamBound>), String> {
    let raw = raw.trim();
    if !raw.starts_with('[') {
        return Ok((raw, Vec::new(), Vec::new()));
    }
    let close = raw
        .find(']')
        .ok_or_else(|| format!("type parameter list must close with ']': {raw}"))?;
    let parameter_text = format!("impl{}", &raw[..=close]);
    let (_, type_params, type_bounds) = split_fn_type_params(&parameter_text)?;
    Ok((raw[close + 1..].trim(), type_params, type_bounds))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParseOutput {
    pub program: Option<Program>,
    pub source_map: SourceMap,
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<ParseDiagnostic>,
}

pub fn parse_file(path: &Path, source: &str) -> Result<Program, String> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("fgai") => parse_agent(source),
        Some("fgx") => parse_human(source),
        _ => parse_human(source),
    }
}

pub fn parse_file_detailed(path: &Path, source: &str) -> ParseOutput {
    let file = path.display().to_string();
    let lexed = lex(&file, source);
    let mut diagnostics = lexed.diagnostics.clone();
    match parse_file(path, source) {
        Ok(program) => {
            let source_map = build_source_map(path, source, &program, lexed.comments.clone());
            ParseOutput {
                program: Some(program),
                source_map,
                tokens: lexed.tokens,
                diagnostics,
            }
        }
        Err(message) => {
            diagnostics.push(parse_error_to_diagnostic(&file, source, &message));
            ParseOutput {
                program: None,
                source_map: SourceMap::new(file, lexed.comments.clone()),
                tokens: lexed.tokens,
                diagnostics,
            }
        }
    }
}

pub fn parse_human(source: &str) -> Result<Program, String> {
    // Blank lines and comments mean nothing outside the content a file
    // carries, so no block has to look out for them.
    let lines = source_lines(source)
        .into_iter()
        .filter(|line| line.carried || !line.text.is_empty())
        .collect::<Vec<_>>();
    let mut program = Program::empty();
    let mut index = 0;
    let mut exports = Exports::default();
    let mut pending_attrs = Vec::new();
    while index < lines.len() {
        let line = &lines[index];
        if line.text.is_empty() {
            index += 1;
            continue;
        }
        if line.indent != 0 {
            return Err(format!(
                "top-level item must start at column 0: {}",
                line.text
            ));
        }
        if is_human_module_marker(&line.text) {
            read_module_marker(&mut program, &line.text);
            index += 1;
            continue;
        }
        if let Some(kinds) = line
            .text
            .strip_prefix("@elide(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            declare_elisions(
                &mut program,
                kinds,
                !pending_attrs.is_empty(),
                "@elide(...)",
            )?;
            index += 1;
            continue;
        }
        if line.text.starts_with('@') {
            pending_attrs.push(parse_attribute_line(&line.text)?);
            index += 1;
            continue;
        }
        let item_text = strip_visibility_marker(&line.text);
        exports.see(&mut program, &line.text);
        if let Some(name) = item_text
            .strip_prefix("trait ")
            .and_then(|text| text.strip_suffix(':'))
        {
            let name = name.trim().to_string();
            index += 1;
            let mut methods = Vec::new();
            let mut constants = Vec::new();
            let mut associated_types = Vec::new();
            while index < lines.len() && lines[index].indent > 0 {
                let item = lines[index].text.trim();
                if item.starts_with("requires const ") {
                    constants.push(parse_human_trait_const(item)?);
                } else if let Some(name) = item.strip_prefix("requires type ") {
                    associated_types.push(TraitTypeDecl {
                        name: name.trim().to_string(),
                    });
                } else {
                    methods.push(parse_human_trait_method(item)?);
                }
                index += 1;
            }
            program.items.push(Item::Trait(TraitDecl {
                id: format!("@trait.{name}"),
                name,
                attrs: std::mem::take(&mut pending_attrs),
                methods,
                constants,
                associated_types,
            }));
            continue;
        }
        if let Some(spec) = item_text
            .strip_prefix("impl")
            .and_then(|text| text.strip_suffix(':'))
        {
            let (spec, type_params, type_bounds) = split_impl_type_params(spec)?;
            let (trait_name, for_type) = spec.split_once(" for ").ok_or_else(|| {
                format!("trait impl must use 'impl[T] Trait for Type:': {item_text}")
            })?;
            let trait_name = trait_name.trim().to_string();
            let for_type = Type::parse(for_type);
            index += 1;
            let mut methods = Vec::new();
            let mut constants = Vec::new();
            let mut associated_types = Vec::new();
            while index < lines.len() && lines[index].indent > 0 {
                if let Some(binding) = lines[index].text.trim().strip_prefix("type ") {
                    let (name, ty) = binding.split_once('=').ok_or_else(|| {
                        format!("trait type impl must use 'type name = Type': {binding}")
                    })?;
                    associated_types.push(TraitTypeImpl {
                        name: name.trim().to_string(),
                        ty: Type::parse(ty),
                    });
                    index += 1;
                    continue;
                }
                if let Some(binding) = lines[index].text.trim().strip_prefix("const ") {
                    let (name, value) = binding.split_once('=').ok_or_else(|| {
                        format!("trait constant impl must use 'const name = value': {binding}")
                    })?;
                    constants.push(TraitConstImpl {
                        name: name.trim().to_string(),
                        value: parse_expr(value.trim())?,
                    });
                    index += 1;
                    continue;
                }
                let (method, function) =
                    lines[index].text.trim().split_once('=').ok_or_else(|| {
                        format!(
                            "trait method impl must use 'method = function': {}",
                            lines[index].text
                        )
                    })?;
                methods.push(TraitMethodImpl {
                    method: method.trim().to_string(),
                    function: function.trim().to_string(),
                });
                index += 1;
            }
            program.items.push(Item::TraitImpl(TraitImplDecl {
                id: format!("@impl.{}.{}", trait_name, for_type.to_agent()),
                trait_name,
                for_type,
                type_params,
                type_bounds,
                attrs: std::mem::take(&mut pending_attrs),
                methods,
                constants,
                associated_types,
            }));
            continue;
        }
        if let Some(name) = item_text
            .strip_prefix("struct ")
            .and_then(|s| s.strip_suffix(':'))
        {
            index += 1;
            let mut fields = Vec::new();
            let mut pending_field_attrs = Vec::new();
            while index < lines.len() && lines[index].indent > 0 {
                let field_line = lines[index].text.trim();
                if !field_line.is_empty() {
                    if field_line.starts_with('@') {
                        pending_field_attrs.push(parse_attribute_line(field_line)?);
                    } else {
                        let (name, ty) = split_once(field_line, ":")
                            .ok_or_else(|| format!("invalid struct field: {field_line}"))?;
                        fields.push(Field {
                            name: name.trim().to_string(),
                            ty: Type::parse(ty),
                            attrs: std::mem::take(&mut pending_field_attrs),
                        });
                    }
                }
                index += 1;
            }
            let attrs = std::mem::take(&mut pending_attrs);
            program
                .items
                .push(Item::Struct(struct_decl(name, attrs, fields)?));
            continue;
        }
        if let Some(name) = item_text
            .strip_prefix("enum ")
            .and_then(|s| s.strip_suffix(':'))
        {
            index += 1;
            let mut variants = Vec::new();
            while index < lines.len() && lines[index].indent > 0 {
                let variant = lines[index].text.trim();
                if !variant.is_empty() {
                    variants.push(parse_enum_variant(variant)?);
                }
                index += 1;
            }
            let name = name.trim().to_string();
            program.items.push(Item::Enum(EnumDecl {
                id: format!("@enum.{name}"),
                name,
                attrs: std::mem::take(&mut pending_attrs),
                variants,
            }));
            continue;
        }
        if item_text.starts_with("enum ") {
            return Err(format!(
                "enum declaration must end with ':' and contain indented variants: {item_text}"
            ));
        }
        if item_text.starts_with("struct ") {
            return Err(format!(
                "struct declaration must end with ':' and contain indented fields: {}",
                item_text
            ));
        }
        if item_text.starts_with("fn ") || item_text.starts_with("unsafe fn ") {
            let (name, type_params, type_bounds, unsafe_fn, params, ret, effects) =
                parse_human_function_header(item_text)?;
            index += 1;
            let body = parse_human_block(&lines, &mut index, 4)?;
            let mut function = FunctionDecl::new(name, unsafe_fn, params, ret, body);
            function.type_params = type_params;
            function.type_bounds = type_bounds;
            function.effects = effects;
            function.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Function(function));
            continue;
        }
        if item_text.starts_with("test ") || item_text.starts_with("xfail test ") {
            let (name, xfail) = parse_human_test_header(item_text)?;
            index += 1;
            let expectations = parse_human_test_block(&lines, &mut index, 4)?;
            let _ = std::mem::take(&mut pending_attrs);
            program
                .items
                .push(Item::Test(TestDecl::new(name, xfail, expectations)));
            continue;
        }
        if item_text.starts_with("cell ") && item_text.ends_with(':') {
            let mut cell = parse_cell_human(item_text, &lines, &mut index)?;
            cell.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Cell(cell));
            continue;
        }
        if item_text.starts_with("data ") && item_text.ends_with(':') {
            let mut section = parse_data_human(item_text, &lines, &mut index)?;
            section.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Data(section));
            continue;
        }
        if item_text.starts_with("blob ") && item_text.ends_with(':') {
            let mut section = parse_blob_human(item_text, &lines, &mut index)?;
            section.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Blob(section));
            continue;
        }
        if item_text.starts_with("note ") && item_text.ends_with(':') {
            let mut note = parse_note_human(item_text, &lines, &mut index)?;
            note.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Note(note));
            continue;
        }
        if item_text.starts_with("foreign ") {
            let mut capsule = parse_capsule_human(item_text, &lines, &mut index)?;
            capsule.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Capsule(capsule));
            continue;
        }
        if let Some(rest) = item_text.strip_prefix("const ") {
            let mut decl = parse_const_decl(rest, false)?;
            decl.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Const(decl));
            index += 1;
            continue;
        }
        if let Some(rest) = item_text.strip_prefix("share ") {
            let mut share = parse_share_decl(rest, false)?;
            share.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Share(share));
            index += 1;
            continue;
        }
        if let Some(name) = item_text
            .strip_prefix("pipeline ")
            .and_then(|text| text.strip_suffix(':'))
        {
            let mut pipeline = PipelineDecl::new(name.trim().to_string());
            pipeline.attrs = std::mem::take(&mut pending_attrs);
            index += 1;
            while index < lines.len() && lines[index].indent > 0 {
                let entry = lines[index].text.trim();
                if let Some(stage) = entry.strip_prefix("stage ") {
                    pipeline.stages.push(stage.trim().to_string());
                } else if let Some(edge) = entry.strip_prefix("edge ") {
                    pipeline.edges.push(parse_pipeline_edge(edge, false)?);
                } else if !entry.is_empty() {
                    return Err(format!("unknown pipeline entry: {entry}"));
                }
                index += 1;
            }
            program.items.push(Item::Pipeline(pipeline));
            continue;
        }
        return Err(format!("unknown top-level item: {}", item_text));
    }
    // What the file declared it left out is put back here, so every pass
    // after the parser sees the explicit program.
    exports.settle(&mut program);
    crate::elide::restore(&mut program);
    Ok(program)
}

// ---- Carried sections: data, blobs, and the note graph --------------------
//
// Payload blocks are read from raw source, exactly as capsule bodies are: a
// CSV, YAML, or SQL payload may contain `#`, which the line comment-stripper
// would otherwise truncate.

/// Read an indented verbatim block introduced by `<label>:`.
fn parse_section_block(
    lines: &[SourceLine],
    index: &mut usize,
    label: &str,
) -> Result<Vec<String>, String> {
    let header = lines[*index].text.trim();
    if header != format!("{label}:") {
        return Err(format!("expected '{label}:' block, found: {header}"));
    }
    *index += 1;
    let mut block = Vec::new();
    while *index < lines.len() {
        let line = &lines[*index];
        if line.raw.trim().is_empty() {
            block.push(String::new());
            *index += 1;
            continue;
        }
        if line.indent < 8 {
            break;
        }
        block.push(strip_leading_spaces(&line.raw, 8));
        *index += 1;
    }
    while block.last().map(|line| line.is_empty()).unwrap_or(false) {
        block.pop();
    }
    Ok(block)
}

/// `created "<when>" by "<who>"` / `modified "<when>" by "<who>"`.
fn parse_meta_line(meta: &mut SectionMeta, keyword: &str, rest: &str) -> Result<(), String> {
    let (when, rest) = take_quoted(rest.trim())?;
    let by = match rest.trim().strip_prefix("by ") {
        Some(author) => Some(take_quoted(author.trim())?.0),
        None if rest.trim().is_empty() => None,
        None => return Err(format!("unknown {keyword} detail: {rest}")),
    };
    if keyword == "created" {
        meta.created = Some(when);
        meta.created_by = by;
    } else {
        meta.modified = Some(when);
        meta.modified_by = by;
    }
    Ok(())
}

/// `cell <name> markdown:` followed by indented prose kept verbatim, or
/// `cell <name>:` / `cell <name> effects [...]:` followed by statements.
fn parse_cell_human(
    header: &str,
    lines: &[SourceLine],
    index: &mut usize,
) -> Result<CellDecl, String> {
    let header = header.trim().trim_end_matches(':');
    let rest = header
        .strip_prefix("cell ")
        .ok_or_else(|| format!("cell header must start with 'cell ': {header}"))?;
    let (name, rest) = take_word(rest)?;
    let rest = rest.trim();
    if rest == "markdown" {
        *index += 1;
        let mut text = Vec::new();
        while *index < lines.len() {
            let line = &lines[*index];
            if line.raw.trim().is_empty() {
                text.push(String::new());
                *index += 1;
                continue;
            }
            if line.indent < 4 {
                break;
            }
            text.push(strip_leading_spaces(&line.raw, 4));
            *index += 1;
        }
        while text.last().is_some_and(|line| line.is_empty()) {
            text.pop();
        }
        return Ok(CellDecl::new(name, CellBody::Markdown(text)));
    }
    let (before, effects) = split_effects_clause(rest)?;
    if !before.trim().is_empty() {
        return Err(format!(
            "a cell is 'cell {name}:', 'cell {name} effects [...]:', or 'cell {name} markdown:', not: {header}"
        ));
    }
    *index += 1;
    let body = parse_human_block(lines, index, 4)?;
    Ok(CellDecl::new(name, CellBody::Code { effects, body }))
}

fn parse_data_human(
    header: &str,
    lines: &[SourceLine],
    index: &mut usize,
) -> Result<DataSection, String> {
    let header = header.trim().trim_end_matches(':');
    let rest = header
        .strip_prefix("data ")
        .ok_or_else(|| format!("data section header must start with 'data ': {header}"))?;
    let (name, rest) = take_word(rest)?;
    let kind = rest.trim();
    if kind.is_empty() {
        return Err(format!(
            "data section '{name}' must declare a shape, for example 'data {name} csv:'"
        ));
    }
    let mut section = DataSection::new(name, kind.to_string());
    *index += 1;
    let mut saw_content = false;
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent == 0 {
            break;
        }
        let text = line.text.trim().to_string();
        if let Some(rest) = text.strip_prefix("created ") {
            parse_meta_line(&mut section.meta, "created", rest)?;
        } else if let Some(rest) = text.strip_prefix("modified ") {
            parse_meta_line(&mut section.meta, "modified", rest)?;
        } else if text == "content:" {
            section.content = parse_section_block(lines, index, "content")?;
            saw_content = true;
            continue;
        } else {
            return Err(format!("unknown data section line: {text}"));
        }
        *index += 1;
    }
    if !saw_content {
        return Err(format!(
            "data section '{}' is missing its 'content:' block",
            section.name
        ));
    }
    Ok(section)
}

fn parse_blob_human(
    header: &str,
    lines: &[SourceLine],
    index: &mut usize,
) -> Result<BlobSection, String> {
    let header = header.trim().trim_end_matches(':');
    let rest = header
        .strip_prefix("blob ")
        .ok_or_else(|| format!("blob section header must start with 'blob ': {header}"))?;
    let (name, rest) = take_word(rest)?;
    let media_type = rest.trim();
    if media_type.is_empty() {
        return Err(format!(
            "blob section '{name}' must declare a media type, for example 'blob {name} image/png:'"
        ));
    }
    let mut section = BlobSection::new(
        name,
        media_type.to_string(),
        BlobPayload::Inline(Vec::new()),
    );
    let mut payload = None;
    *index += 1;
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent == 0 {
            break;
        }
        let text = line.text.trim().to_string();
        if let Some(rest) = text.strip_prefix("created ") {
            parse_meta_line(&mut section.meta, "created", rest)?;
        } else if let Some(rest) = text.strip_prefix("modified ") {
            parse_meta_line(&mut section.meta, "modified", rest)?;
        } else if let Some(rest) = text.strip_prefix("bytes ") {
            section.bytes = rest
                .trim()
                .parse()
                .map_err(|_| format!("invalid blob byte count: {rest}"))?;
        } else if let Some(rest) = text.strip_prefix("sha256 ") {
            section.sha256 = Some(take_quoted(rest.trim())?.0);
        } else if let Some(rest) = text.strip_prefix("store ") {
            payload = Some(BlobPayload::Store(take_quoted(rest.trim())?.0));
        } else if text == "inline:" {
            payload = Some(BlobPayload::Inline(parse_section_block(
                lines, index, "inline",
            )?));
            continue;
        } else {
            return Err(format!("unknown blob section line: {text}"));
        }
        *index += 1;
    }
    section.payload = payload.ok_or_else(|| {
        format!(
            "blob section '{}' must carry its bytes with 'inline:' or name a 'store'",
            section.name
        )
    })?;
    Ok(section)
}

fn parse_note_human(
    header: &str,
    lines: &[SourceLine],
    index: &mut usize,
) -> Result<NoteNode, String> {
    let header = header.trim().trim_end_matches(':');
    let rest = header
        .strip_prefix("note ")
        .ok_or_else(|| format!("note header must start with 'note ': {header}"))?;
    let (name, rest) = take_word(rest)?;
    let target = rest.trim().strip_prefix("on ").ok_or_else(|| {
        format!("note '{name}' must name what it is on: note {name} on \"@...\":")
    })?;
    let (target, _) = take_quoted(target.trim())?;
    let mut note = NoteNode::new(name, target, String::new());
    *index += 1;
    let mut saw_text = false;
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent == 0 {
            break;
        }
        let text = line.text.trim().to_string();
        if let Some(rest) = text.strip_prefix("by ") {
            note.author = take_quoted(rest.trim())?.0;
        } else if let Some(rest) = text.strip_prefix("created ") {
            note.created = Some(take_quoted(rest.trim())?.0);
        } else if let Some(rest) = text.strip_prefix("reply-to ") {
            note.reply_to = Some(take_quoted(rest.trim())?.0);
        } else if let Some(rest) = text.strip_prefix("status ") {
            note.status = take_quoted(rest.trim())?.0;
        } else if text == "text:" {
            note.text = parse_section_block(lines, index, "text")?;
            saw_text = true;
            continue;
        } else {
            return Err(format!("unknown note line: {text}"));
        }
        *index += 1;
    }
    if note.author.is_empty() {
        return Err(format!(
            "note '{}' must record who wrote it: by \"agent:<name>\" or by \"human:<name>\"",
            note.name
        ));
    }
    if !saw_text {
        return Err(format!("note '{}' is missing its 'text:' block", note.name));
    }
    Ok(note)
}

// ---- Foreign capsule parsing (v2.0) -------------------------------------
//
// Capsule contract lines are read from raw source because dependency
// references carry `#` (for example `#sha256:...`) and foreign code bodies
// may contain `#` comments, both of which the line comment-stripper would
// otherwise truncate.

fn parse_capsule_human(
    header: &str,
    lines: &[SourceLine],
    index: &mut usize,
) -> Result<Capsule, String> {
    let header = header
        .trim()
        .strip_suffix(':')
        .ok_or_else(|| format!("foreign capsule header must end with ':': {header}"))?;
    let rest = header
        .strip_prefix("foreign ")
        .ok_or_else(|| format!("capsule header must start with 'foreign ': {header}"))?;
    let mut capsule = parse_capsule_header(rest, true)?;
    *index += 1;
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent == 0 {
            break;
        }
        let content = line.text.trim();
        if let Some(binding) = content.strip_prefix("input ") {
            capsule.inputs.push(parse_capsule_binding(binding, false)?);
        } else if let Some(binding) = content.strip_prefix("output ") {
            capsule.outputs.push(parse_capsule_binding(binding, false)?);
        } else if let Some(dep) = content.strip_prefix("dep ") {
            let (source, _) = take_quoted(dep.trim())?;
            capsule.deps.push(CapsuleDep { source });
        } else if let Some(rule) = content.strip_prefix("sandbox ") {
            let (rule, _) = take_quoted(rule.trim())?;
            capsule.sandbox.push(rule);
        } else if let Some(binding) = content.strip_prefix("bind ") {
            capsule.bindings.push(parse_capsule_share_binding(binding)?);
        } else if let Some(fixture) = content.strip_prefix("mock ") {
            capsule.fixtures.push(parse_capsule_fixture(fixture)?);
        } else if content == "code:" {
            *index += 1;
            let mut code = Vec::new();
            while *index < lines.len() {
                let code_line = &lines[*index];
                if code_line.raw.trim().is_empty() {
                    code.push(String::new());
                    *index += 1;
                    continue;
                }
                if code_line.indent < 8 {
                    break;
                }
                code.push(strip_leading_spaces(&code_line.raw, 8));
                *index += 1;
            }
            while code.last().map(|line| line.is_empty()).unwrap_or(false) {
                code.pop();
            }
            capsule.code = code;
            continue;
        } else {
            return Err(format!("unknown capsule line: {content}"));
        }
        *index += 1;
    }
    Ok(capsule)
}

/// Pull every `CAP ... ENDCAP` block out of agent source before the normal
/// line-oriented agent parser runs, replacing each block with a single
/// `CAPREF <index>` marker so ordering is preserved.
fn extract_agent_capsules(source: &str) -> Result<(String, Vec<Capsule>), String> {
    let raw: Vec<&str> = source.lines().collect();
    let mut out_lines: Vec<String> = Vec::new();
    let mut capsules: Vec<Capsule> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let trimmed = strip_comment(raw[i]).trim();
        let Some(header) = trimmed.strip_prefix("CAP ") else {
            out_lines.push(raw[i].to_string());
            i += 1;
            continue;
        };
        let mut capsule = parse_capsule_header(header, false)?;
        i += 1;
        let mut saw_code = false;
        while i < raw.len() {
            let line = strip_comment(raw[i]).trim();
            if line.is_empty() {
                i += 1;
                continue;
            }
            if let Some(binding) = line.strip_prefix("IN ") {
                capsule.inputs.push(parse_capsule_binding(binding, true)?);
            } else if let Some(binding) = line.strip_prefix("OUT ") {
                capsule.outputs.push(parse_capsule_binding(binding, true)?);
            } else if let Some(dep) = line.strip_prefix("DEP ") {
                let (source, _) = take_quoted(dep.trim())?;
                capsule.deps.push(CapsuleDep { source });
            } else if let Some(rule) = line.strip_prefix("SBX ") {
                let (rule, _) = take_quoted(rule.trim())?;
                capsule.sandbox.push(rule);
            } else if let Some(binding) = line.strip_prefix("BIND ") {
                capsule.bindings.push(parse_capsule_share_binding(binding)?);
            } else if let Some(fixture) = line.strip_prefix("MOCK ") {
                capsule.fixtures.push(parse_capsule_fixture(fixture)?);
            } else if let Some(count) = line.strip_prefix("CODE ") {
                let count: usize = count
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid CODE line count: {count}"))?;
                i += 1;
                let mut code = Vec::new();
                for _ in 0..count {
                    if i >= raw.len() {
                        return Err("capsule CODE block ends before its line count".to_string());
                    }
                    code.push(raw[i].to_string());
                    i += 1;
                }
                capsule.code = code;
                while i < raw.len() && strip_comment(raw[i]).trim().is_empty() {
                    i += 1;
                }
                if i >= raw.len() || strip_comment(raw[i]).trim() != "ENDCAP" {
                    return Err("capsule is missing 'ENDCAP'".to_string());
                }
                i += 1;
                saw_code = true;
                break;
            } else {
                return Err(format!("unknown capsule line: {line}"));
            }
            i += 1;
        }
        if !saw_code {
            return Err("capsule is missing a 'CODE <n>' block".to_string());
        }
        out_lines.push(format!("CAPREF {}", capsules.len()));
        capsules.push(capsule);
    }
    Ok((out_lines.join("\n"), capsules))
}

/// One carried section lifted out of agent source before the line-oriented
/// parser runs, in the same way capsules are.
enum AgentSection {
    Data(DataSection),
    Blob(BlobSection),
    Note(NoteNode),
    MarkdownCell(CellDecl),
}

/// Read a `<LABEL> <count>` block: the count comes first so a reader can skip a
/// payload without scanning it, which is the whole point of the dense view.
fn take_counted_block(
    raw: &[&str],
    i: &mut usize,
    label: &str,
    count: &str,
) -> Result<Vec<String>, String> {
    let count: usize = count
        .trim()
        .parse()
        .map_err(|_| format!("invalid {label} line count: {count}"))?;
    *i += 1;
    let mut block = Vec::new();
    for _ in 0..count {
        if *i >= raw.len() {
            return Err(format!("{label} block ends before its line count"));
        }
        block.push(raw[*i].to_string());
        *i += 1;
    }
    Ok(block)
}

fn parse_agent_meta(meta: &mut SectionMeta, keyword: &str, rest: &str) -> Result<(), String> {
    let (when, rest) = take_quoted(rest.trim())?;
    let by = match rest.trim().strip_prefix("BY ") {
        Some(author) => Some(take_quoted(author.trim())?.0),
        None if rest.trim().is_empty() => None,
        None => return Err(format!("unknown {keyword} detail: {rest}")),
    };
    if keyword == "CRT" {
        meta.created = Some(when);
        meta.created_by = by;
    } else {
        meta.modified = Some(when);
        meta.modified_by = by;
    }
    Ok(())
}

/// Pull every `DATA`/`BLOB`/`NOTE` block out of agent source, replacing each
/// with a `SECREF <index>` marker so ordering survives.
fn extract_agent_sections(source: &str) -> Result<(String, Vec<AgentSection>), String> {
    let raw: Vec<&str> = source.lines().collect();
    let mut out_lines: Vec<String> = Vec::new();
    let mut sections: Vec<AgentSection> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let trimmed = strip_comment(raw[i]).trim();
        let kind = if trimmed.starts_with("DATA ") {
            "DATA"
        } else if trimmed.starts_with("MDCELL ") {
            "MDCELL"
        } else if trimmed.starts_with("BLOB ") {
            "BLOB"
        } else if trimmed.starts_with("NOTE ") {
            "NOTE"
        } else {
            out_lines.push(raw[i].to_string());
            i += 1;
            continue;
        };
        let header = trimmed[kind.len() + 1..].trim();
        let section = match kind {
            "MDCELL" => {
                let (name, _) = take_word(header)?;
                let mut text = Vec::new();
                i += 1;
                loop {
                    if i >= raw.len() {
                        return Err("markdown cell is missing 'ENDCELL'".to_string());
                    }
                    let line = strip_comment(raw[i]).trim();
                    if line == "ENDCELL" {
                        i += 1;
                        break;
                    }
                    if let Some(count) = line.strip_prefix("BODY ") {
                        text = take_counted_block(&raw, &mut i, "BODY", count)?;
                        continue;
                    } else if line.is_empty() {
                        i += 1;
                        continue;
                    }
                    return Err(format!("unknown markdown cell line: {line}"));
                }
                AgentSection::MarkdownCell(CellDecl::new(name, CellBody::Markdown(text)))
            }
            "DATA" => {
                let (name, rest) = take_word(header)?;
                let mut section = DataSection::new(name, rest.trim().to_string());
                i += 1;
                loop {
                    if i >= raw.len() {
                        return Err("data section is missing 'ENDDATA'".to_string());
                    }
                    let line = strip_comment(raw[i]).trim();
                    if line == "ENDDATA" {
                        i += 1;
                        break;
                    }
                    if let Some(rest) = line.strip_prefix("CRT ") {
                        parse_agent_meta(&mut section.meta, "CRT", rest)?;
                    } else if let Some(rest) = line.strip_prefix("MOD ") {
                        parse_agent_meta(&mut section.meta, "MOD", rest)?;
                    } else if let Some(count) = line.strip_prefix("BODY ") {
                        section.content = take_counted_block(&raw, &mut i, "BODY", count)?;
                        continue;
                    } else if line.is_empty() {
                        i += 1;
                        continue;
                    } else {
                        return Err(format!("unknown data section line: {line}"));
                    }
                    i += 1;
                }
                AgentSection::Data(section)
            }
            "BLOB" => {
                let (name, rest) = take_word(header)?;
                let (media_type, _) = take_quoted(rest.trim())?;
                let mut section =
                    BlobSection::new(name, media_type, BlobPayload::Inline(Vec::new()));
                let mut payload = None;
                i += 1;
                loop {
                    if i >= raw.len() {
                        return Err("blob section is missing 'ENDBLOB'".to_string());
                    }
                    let line = strip_comment(raw[i]).trim();
                    if line == "ENDBLOB" {
                        i += 1;
                        break;
                    }
                    if let Some(rest) = line.strip_prefix("CRT ") {
                        parse_agent_meta(&mut section.meta, "CRT", rest)?;
                    } else if let Some(rest) = line.strip_prefix("MOD ") {
                        parse_agent_meta(&mut section.meta, "MOD", rest)?;
                    } else if let Some(rest) = line.strip_prefix("SIZE ") {
                        section.bytes = rest
                            .trim()
                            .parse()
                            .map_err(|_| format!("invalid blob byte count: {rest}"))?;
                    } else if let Some(rest) = line.strip_prefix("HASH ") {
                        section.sha256 = Some(take_quoted(rest.trim())?.0);
                    } else if let Some(rest) = line.strip_prefix("STORE ") {
                        payload = Some(BlobPayload::Store(take_quoted(rest.trim())?.0));
                    } else if let Some(count) = line.strip_prefix("B64 ") {
                        payload = Some(BlobPayload::Inline(take_counted_block(
                            &raw, &mut i, "B64", count,
                        )?));
                        continue;
                    } else if line.is_empty() {
                        i += 1;
                        continue;
                    } else {
                        return Err(format!("unknown blob section line: {line}"));
                    }
                    i += 1;
                }
                section.payload = payload.ok_or_else(|| {
                    format!(
                        "blob section '{}' must carry its bytes with 'B64' or name a 'STORE'",
                        section.name
                    )
                })?;
                AgentSection::Blob(section)
            }
            _ => {
                let (name, rest) = take_word(header)?;
                let target = rest
                    .trim()
                    .strip_prefix("ON ")
                    .ok_or_else(|| format!("note '{name}' must name what it is on"))?;
                let (target, _) = take_quoted(target.trim())?;
                let mut note = NoteNode::new(name, target, String::new());
                i += 1;
                loop {
                    if i >= raw.len() {
                        return Err("note is missing 'ENDNOTE'".to_string());
                    }
                    let line = strip_comment(raw[i]).trim();
                    if line == "ENDNOTE" {
                        i += 1;
                        break;
                    }
                    if let Some(rest) = line.strip_prefix("BY ") {
                        note.author = take_quoted(rest.trim())?.0;
                    } else if let Some(rest) = line.strip_prefix("CRT ") {
                        note.created = Some(take_quoted(rest.trim())?.0);
                    } else if let Some(rest) = line.strip_prefix("RE ") {
                        note.reply_to = Some(take_quoted(rest.trim())?.0);
                    } else if let Some(rest) = line.strip_prefix("ST ") {
                        note.status = take_quoted(rest.trim())?.0;
                    } else if let Some(count) = line.strip_prefix("TXT ") {
                        note.text = take_counted_block(&raw, &mut i, "TXT", count)?;
                        continue;
                    } else if line.is_empty() {
                        i += 1;
                        continue;
                    } else {
                        return Err(format!("unknown note line: {line}"));
                    }
                    i += 1;
                }
                if note.author.is_empty() {
                    return Err(format!("note '{}' must record who wrote it", note.name));
                }
                AgentSection::Note(note)
            }
        };
        out_lines.push(format!("SECREF {}", sections.len()));
        sections.push(section);
    }
    Ok((out_lines.join("\n"), sections))
}

fn parse_capsule_header(rest: &str, expect_version_keyword: bool) -> Result<Capsule, String> {
    let (name, rest) = take_word(rest)?;
    let (language, rest) = take_word(rest)?;
    let mut rest = rest.trim_start();
    if expect_version_keyword {
        rest = rest
            .strip_prefix("version ")
            .ok_or_else(|| "capsule header is missing 'version'".to_string())?
            .trim_start();
    }
    let (version, mut rest) = take_quoted(rest.trim_start())?;
    let mut capsule = Capsule::new(name, language, version);
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix("env ") {
            let (env, after) = take_quoted(after.trim_start())?;
            capsule.env = Some(env);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("effects ") {
            let (list, after) = take_bracketed(after.trim_start())?;
            capsule.effects = split_comma_list(&list);
            rest = after;
        } else {
            return Err(format!("unexpected capsule header token near: {rest}"));
        }
    }
    Ok(capsule)
}

fn parse_capsule_binding(content: &str, agent: bool) -> Result<CapsuleBinding, String> {
    let content = content.trim();
    let (name, ty) = if agent {
        content
            .split_once(char::is_whitespace)
            .ok_or_else(|| format!("capsule binding needs a name and type: {content}"))?
    } else {
        content
            .split_once(':')
            .ok_or_else(|| format!("capsule binding needs 'name: type': {content}"))?
    };
    Ok(CapsuleBinding {
        name: name.trim().to_string(),
        ty: Type::parse(ty.trim()),
    })
}

/// Declare the elisions a file names at its top: `@elide(let_types)` in
/// `.fgx`, `ELIDE let_types` in `.fgai`, several separated by commas. A
/// declaration after the first item, or between an attribute and its item,
/// is refused, so a file says how it is written before it is written.
fn declare_elisions(
    program: &mut Program,
    kinds: &str,
    after_attribute: bool,
    spelled: &str,
) -> Result<(), String> {
    if !program.items.is_empty() || after_attribute {
        return Err(format!(
            "{spelled} declares how a whole file is written, so it comes before the file's first item"
        ));
    }
    for kind in kinds.split(',') {
        program.elide.declare(kind.trim())?;
    }
    Ok(())
}

/// `LIMIT: i64 = 10` after `const`, or `LIMIT i64 = 10` after `CONST`.
fn parse_const_decl(rest: &str, agent: bool) -> Result<ConstDecl, String> {
    let spelled = if agent {
        "CONST NAME TYPE = VALUE"
    } else {
        "const NAME: TYPE = VALUE"
    };
    let (decl, value) = rest
        .split_once('=')
        .ok_or_else(|| format!("a const has a value: `{spelled}`, not `{}`", rest.trim()))?;
    let (name, ty) = if agent {
        decl.trim().split_once(char::is_whitespace)
    } else {
        decl.split_once(':')
    }
    .ok_or_else(|| format!("a const names its type: `{spelled}`, not `{}`", rest.trim()))?;
    let name = name.trim();
    let mut chars = name.chars();
    let is_name = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if !is_name {
        return Err(format!("a const's name is a name, not `{name}`"));
    }
    Ok(ConstDecl::new(
        name.to_string(),
        Type::parse(ty.trim()),
        parse_expr(value.trim())?,
    ))
}

fn parse_share_decl(rest: &str, agent: bool) -> Result<ShareDecl, String> {
    let rest = rest.trim();
    let (decl_part, default_part) = match rest.split_once('=') {
        Some((decl, value)) => (decl.trim(), Some(value.trim())),
        None => (rest, None),
    };
    let (name, ty_text) = if agent {
        decl_part
            .split_once(char::is_whitespace)
            .ok_or_else(|| format!("share needs a name and type: {decl_part}"))?
    } else {
        decl_part
            .split_once(':')
            .ok_or_else(|| format!("share needs 'name: type': {decl_part}"))?
    };
    let default = match default_part {
        Some(value) => Some(expr_to_capsule_value(&parse_expr(value)?)?),
        None => None,
    };
    Ok(ShareDecl::new(
        name.trim().to_string(),
        Type::parse(ty_text.trim()),
        default,
    ))
}

fn parse_pipeline_edge(rest: &str, agent: bool) -> Result<PipelineEdgeDecl, String> {
    let (nodes, share) = if agent {
        rest.split_once(" VIA ")
            .ok_or_else(|| format!("pipeline edge needs 'VIA share': {rest}"))?
    } else {
        rest.split_once(" via ")
            .ok_or_else(|| format!("pipeline edge needs 'via share': {rest}"))?
    };
    let (from, to) = nodes
        .split_once(" -> ")
        .ok_or_else(|| format!("pipeline edge needs 'from -> to': {rest}"))?;
    let from = from.trim();
    let to = to.trim();
    let share = share.trim();
    if from.is_empty() || to.is_empty() || share.is_empty() {
        return Err(format!("pipeline edge names must not be empty: {rest}"));
    }
    Ok(PipelineEdgeDecl {
        from: from.to_string(),
        to: to.to_string(),
        share: share.to_string(),
    })
}

fn parse_capsule_share_binding(content: &str) -> Result<CapsuleShareBinding, String> {
    let mut parts = content.split_whitespace();
    let name = parts
        .next()
        .ok_or_else(|| format!("capsule bind needs a name: {content}"))?
        .to_string();
    let mode_text = parts
        .next()
        .ok_or_else(|| format!("capsule bind needs a mode (read|move|update|rw): {content}"))?;
    let mode = ShareMode::parse(mode_text)
        .ok_or_else(|| format!("unknown capsule bind mode '{mode_text}'"))?;
    crate::ast::split_share_reference(&name)?;
    if parts.next().is_some() {
        return Err(format!(
            "capsule bind has unexpected trailing fields: {content}"
        ));
    }
    Ok(CapsuleShareBinding { name, mode })
}

/// Parse `<in>, <in> -> <out>, <out>` literal lists into a fixture.
fn parse_capsule_fixture(content: &str) -> Result<CapsuleFixture, String> {
    let (inputs_text, outputs_text) = content
        .split_once("->")
        .ok_or_else(|| format!("capsule mock fixture needs '->': {content}"))?;
    Ok(CapsuleFixture {
        inputs: parse_capsule_value_list(inputs_text)?,
        outputs: parse_capsule_value_list(outputs_text)?,
    })
}

/// Parse a comma-separated list of capsule literal values, used by the
/// `fgx capsule-run --input` execution hook.
pub fn parse_capsule_values(text: &str) -> Result<Vec<CapsuleValue>, String> {
    parse_capsule_value_list(text)
}

fn parse_capsule_value_list(text: &str) -> Result<Vec<CapsuleValue>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|item| {
            let expr = parse_expr(item.trim())?;
            expr_to_capsule_value(&expr)
        })
        .collect()
}

fn expr_to_capsule_value(expr: &Expr) -> Result<CapsuleValue, String> {
    match expr {
        Expr::Int(value) => Ok(CapsuleValue::Int(*value)),
        Expr::Float(value) => Ok(CapsuleValue::Float(*value)),
        Expr::Bool(value) => Ok(CapsuleValue::Bool(*value)),
        Expr::String(value) => Ok(CapsuleValue::Str(value.clone())),
        Expr::Unary { op, expr } if op == "-" => match expr_to_capsule_value(expr)? {
            CapsuleValue::Int(value) => Ok(CapsuleValue::Int(-value)),
            CapsuleValue::Float(value) => Ok(CapsuleValue::Float(-value)),
            _ => Err("capsule fixture negation requires a numeric literal".to_string()),
        },
        _ => Err("capsule fixture values must be literals".to_string()),
    }
}

fn take_word(input: &str) -> Result<(String, &str), String> {
    let input = input.trim_start();
    let end = input.find(char::is_whitespace).unwrap_or(input.len());
    if end == 0 {
        return Err("expected an identifier in capsule header".to_string());
    }
    Ok((input[..end].to_string(), &input[end..]))
}

fn take_quoted(input: &str) -> Result<(String, &str), String> {
    let input = input.trim_start();
    let mut chars = input.char_indices();
    if chars.next().map(|(_, ch)| ch) != Some('"') {
        return Err(format!("expected a quoted value: {input}"));
    }
    let mut value = String::new();
    let mut escaped = false;
    for (idx, ch) in chars {
        if escaped {
            match ch {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                other => value.push(other),
            }
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => {
                let rest = &input[idx + 1..];
                return Ok((value, rest));
            }
            other => value.push(other),
        }
    }
    Err(format!("unterminated quoted value: {input}"))
}

fn take_bracketed(input: &str) -> Result<(String, &str), String> {
    let input = input.trim_start();
    let inner = input
        .strip_prefix('[')
        .ok_or_else(|| format!("expected '[': {input}"))?;
    let end = inner
        .find(']')
        .ok_or_else(|| format!("expected ']': {input}"))?;
    Ok((inner[..end].to_string(), &inner[end + 1..]))
}

fn split_comma_list(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

fn strip_leading_spaces(line: &str, count: usize) -> String {
    let mut removed = 0;
    let mut chars = line.chars();
    let mut prefix_len = 0;
    for ch in chars.by_ref() {
        if ch == ' ' && removed < count {
            removed += 1;
            prefix_len += 1;
        } else {
            break;
        }
    }
    line[prefix_len..].to_string()
}

pub fn parse_agent(source: &str) -> Result<Program, String> {
    let (clean_source, capsules) = extract_agent_capsules(source)?;
    // Carried sections come out the same way, so their payloads never reach the
    // line-oriented parser.
    let (clean_source, sections) = extract_agent_sections(&clean_source)?;
    let source = clean_source.as_str();
    let lines: Vec<String> = fold_agent_fields(
        source
            .lines()
            .map(|line| strip_comment(line).trim())
            .filter(|line| !line.is_empty()),
    );
    let mut program = Program::empty();
    let mut index = 0;
    let mut exports = Exports::default();
    let mut pending_attrs = Vec::new();
    while index < lines.len() {
        let line = strip_agent_visibility_marker(&lines[index]);
        if is_agent_module_marker(line) {
            read_module_marker(&mut program, line);
            index += 1;
            continue;
        }
        exports.see(&mut program, &lines[index]);
        if let Some(kinds) = line.strip_prefix("ELIDE ") {
            declare_elisions(&mut program, kinds, !pending_attrs.is_empty(), "ELIDE")?;
            index += 1;
            continue;
        }
        if line.starts_with("A ") {
            pending_attrs.push(parse_agent_attribute_line(line)?);
            index += 1;
            continue;
        }
        if let Some(name) = line.strip_prefix("TR ") {
            let name = name.trim_end_matches('{').trim().to_string();
            index += 1;
            let mut methods = Vec::new();
            let mut constants = Vec::new();
            let mut associated_types = Vec::new();
            while index < lines.len() && lines[index] != "}" {
                let item = lines[index].trim();
                if item.starts_with("CONST ") {
                    constants.push(parse_agent_trait_const(item)?);
                } else if let Some(name) = item.strip_prefix("TYPE ") {
                    associated_types.push(TraitTypeDecl {
                        name: name.trim().to_string(),
                    });
                } else {
                    methods.push(parse_agent_trait_method(item)?);
                }
                index += 1;
            }
            if index >= lines.len() {
                return Err(format!("unterminated trait {name}"));
            }
            program.items.push(Item::Trait(TraitDecl {
                id: format!("@trait.{name}"),
                name,
                attrs: std::mem::take(&mut pending_attrs),
                methods,
                constants,
                associated_types,
            }));
            index += 1;
            continue;
        }
        if let Some(spec) = line.strip_prefix("IM") {
            let spec = spec.trim_end_matches('{').trim();
            let (spec, type_params, type_bounds) = split_impl_type_params(spec)?;
            let (trait_name, for_type) = spec
                .split_once(' ')
                .ok_or_else(|| format!("invalid agent trait impl: {line}"))?;
            let trait_name = trait_name.trim().to_string();
            let for_type = Type::parse(for_type);
            index += 1;
            let mut methods = Vec::new();
            let mut constants = Vec::new();
            let mut associated_types = Vec::new();
            while index < lines.len() && lines[index] != "}" {
                if let Some(binding) = lines[index].strip_prefix("TYPE ") {
                    let (name, ty) = binding
                        .split_once('=')
                        .ok_or_else(|| format!("invalid trait type binding: {}", lines[index]))?;
                    associated_types.push(TraitTypeImpl {
                        name: name.trim().to_string(),
                        ty: Type::parse(ty),
                    });
                    index += 1;
                    continue;
                }
                if let Some(binding) = lines[index].strip_prefix("CONST ") {
                    let (name, value) = binding.split_once('=').ok_or_else(|| {
                        format!("invalid trait constant binding: {}", lines[index])
                    })?;
                    constants.push(TraitConstImpl {
                        name: name.trim().to_string(),
                        value: parse_expr(value.trim())?,
                    });
                    index += 1;
                    continue;
                }
                let parts = lines[index]
                    .strip_prefix("BIND ")
                    .ok_or_else(|| format!("invalid trait method binding: {}", lines[index]))?
                    .split_whitespace()
                    .collect::<Vec<_>>();
                if parts.len() != 2 {
                    return Err(format!("invalid trait method binding: {}", lines[index]));
                }
                methods.push(TraitMethodImpl {
                    method: parts[0].to_string(),
                    function: parts[1].to_string(),
                });
                index += 1;
            }
            if index >= lines.len() {
                return Err(format!("unterminated trait impl {trait_name}"));
            }
            program.items.push(Item::TraitImpl(TraitImplDecl {
                id: format!("@impl.{}.{}", trait_name, for_type.to_agent()),
                trait_name,
                for_type,
                type_params,
                type_bounds,
                attrs: std::mem::take(&mut pending_attrs),
                methods,
                constants,
                associated_types,
            }));
            index += 1;
            continue;
        }
        if line.starts_with("S ") {
            let mut decl = parse_agent_struct(line)?;
            decl.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Struct(decl));
            index += 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("EN ") {
            let (name, body) = rest
                .split_once('{')
                .ok_or_else(|| format!("invalid agent enum: {line}"))?;
            let body = body.trim_end().trim_end_matches('}');
            let variants = split_top_level(body, ';')
                .into_iter()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(parse_enum_variant)
                .collect::<Result<Vec<_>, _>>()?;
            let name = name.trim().to_string();
            program.items.push(Item::Enum(EnumDecl {
                id: format!("@enum.{name}"),
                name,
                attrs: std::mem::take(&mut pending_attrs),
                variants,
            }));
            index += 1;
            continue;
        }
        if line.starts_with("F ") || line.starts_with("UF ") || line.starts_with("unsafe F ") {
            let (name, type_params, type_bounds, unsafe_fn, params, ret, effects) =
                parse_agent_function_header(line)?;
            index += 1;
            let body = parse_agent_block(&lines, &mut index)?;
            let mut function = FunctionDecl::new(name, unsafe_fn, params, ret, body);
            function.type_params = type_params;
            function.type_bounds = type_bounds;
            function.effects = effects;
            function.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Function(function));
            continue;
        }
        if let Some(header) = line.strip_prefix("CELL ") {
            let header = header.trim_end_matches('{').trim();
            let (name, rest) = take_word(header)?;
            let (before, effects) = split_effects_clause(rest.trim())?;
            if !before.trim().is_empty() {
                return Err(format!("invalid agent cell header: {line}"));
            }
            index += 1;
            let body = parse_agent_block(&lines, &mut index)?;
            let mut cell = CellDecl::new(name, CellBody::Code { effects, body });
            cell.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Cell(cell));
            continue;
        }
        if line.starts_with("TEST ") || line.starts_with("XTEST ") {
            let (name, xfail) = parse_agent_test_header(line)?;
            index += 1;
            let expectations = parse_agent_test_block(&lines, &mut index)?;
            let _ = std::mem::take(&mut pending_attrs);
            program
                .items
                .push(Item::Test(TestDecl::new(name, xfail, expectations)));
            continue;
        }
        if let Some(reference) = line.strip_prefix("SECREF ") {
            let section_index: usize = reference
                .trim()
                .parse()
                .map_err(|_| format!("invalid section reference: {line}"))?;
            let attrs = std::mem::take(&mut pending_attrs);
            match sections
                .get(section_index)
                .ok_or_else(|| format!("section reference out of range: {line}"))?
            {
                AgentSection::Data(section) => {
                    let mut section = section.clone();
                    section.attrs = attrs;
                    program.items.push(Item::Data(section));
                }
                AgentSection::Blob(section) => {
                    let mut section = section.clone();
                    section.attrs = attrs;
                    program.items.push(Item::Blob(section));
                }
                AgentSection::Note(note) => {
                    let mut note = note.clone();
                    note.attrs = attrs;
                    program.items.push(Item::Note(note));
                }
                AgentSection::MarkdownCell(cell) => {
                    let mut cell = cell.clone();
                    cell.attrs = attrs;
                    program.items.push(Item::Cell(cell));
                }
            }
            index += 1;
            continue;
        }
        if let Some(reference) = line.strip_prefix("CAPREF ") {
            let capsule_index: usize = reference
                .trim()
                .parse()
                .map_err(|_| format!("invalid capsule reference: {line}"))?;
            let mut capsule = capsules
                .get(capsule_index)
                .cloned()
                .ok_or_else(|| format!("capsule reference out of range: {line}"))?;
            capsule.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Capsule(capsule));
            index += 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("CONST ") {
            let mut decl = parse_const_decl(rest, true)?;
            decl.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Const(decl));
            index += 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("SHARE ") {
            let mut share = parse_share_decl(rest, true)?;
            share.attrs = std::mem::take(&mut pending_attrs);
            program.items.push(Item::Share(share));
            index += 1;
            continue;
        }
        if let Some(name) = line.strip_prefix("PIPELINE ") {
            let mut pipeline = PipelineDecl::new(name.trim().to_string());
            pipeline.attrs = std::mem::take(&mut pending_attrs);
            index += 1;
            while index < lines.len() && lines[index] != "ENDPIPELINE" {
                if let Some(stage) = lines[index].strip_prefix("STAGE ") {
                    pipeline.stages.push(stage.trim().to_string());
                } else if let Some(edge) = lines[index].strip_prefix("EDGE ") {
                    pipeline.edges.push(parse_pipeline_edge(edge, true)?);
                } else {
                    return Err(format!("unknown pipeline entry: {}", lines[index]));
                }
                index += 1;
            }
            if index >= lines.len() {
                return Err(format!("unterminated pipeline {}", pipeline.name));
            }
            program.items.push(Item::Pipeline(pipeline));
            index += 1;
            continue;
        }
        return Err(format!("unknown agent item: {line}"));
    }
    exports.settle(&mut program);
    crate::elide::restore(&mut program);
    Ok(program)
}

pub fn parse_expr(source: &str) -> Result<Expr, String> {
    if open_brackets(source) > 0 {
        return Err(format!(
            "a bracket is left open in '{}'; close it, or go on in lines indented deeper",
            source.trim()
        ));
    }
    let tokens = tokenize_expr(source)?;
    let mut parser = ExprParser { tokens, pos: 0 };
    let expr = parser.parse_min_prec(0)?;
    if parser.pos != parser.tokens.len() {
        return Err(format!(
            "unexpected token '{}' in expression '{}'",
            parser.tokens[parser.pos], source
        ));
    }
    Ok(expr)
}

fn build_source_map(
    path: &Path,
    source: &str,
    program: &Program,
    comments: Vec<Comment>,
) -> SourceMap {
    let file = path.display().to_string();
    let mut map = SourceMap::new(file.clone(), comments);
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("fgai") => map_agent_source(&file, source, program, &mut map),
        _ => map_human_source(&file, source, program, &mut map),
    }
    map.sort_and_dedup();
    map
}

fn map_human_source(file: &str, source: &str, program: &Program, map: &mut SourceMap) {
    let lines = source_lines(source);
    let mut index = 0;
    for item in &program.items {
        match item {
            Item::Const(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("const {}:", decl.name))
                }) {
                    index = line_idx + 1;
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                }
            }
            Item::Struct(decl) => {
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    strip_visibility_marker(&line.text) == format!("struct {}:", decl.name)
                }) else {
                    continue;
                };
                index = header_idx + 1;
                let header_span = line_span(file, &lines[header_idx]);
                map.add(&decl.id, header_span.clone());
                for field in &decl.fields {
                    if let Some(field_idx) = find_line_from(&lines, index, |line| {
                        line.indent > 0 && line.text.starts_with(&format!("{}:", field.name))
                    }) {
                        map.add(
                            format!("{}.field.{}", decl.id, field.name),
                            line_span(file, &lines[field_idx]),
                        );
                        index = field_idx + 1;
                    }
                }
            }
            Item::Enum(decl) => {
                // Enums were previously skipped entirely, so no enum or variant
                // had a source position: `fgx check` could report one and the
                // editor had nothing to anchor it to.
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    strip_visibility_marker(&line.text) == format!("enum {}:", decl.name)
                }) else {
                    continue;
                };
                index = header_idx + 1;
                map.add(&decl.id, line_span(file, &lines[header_idx]));
                for variant in &decl.variants {
                    if let Some(variant_idx) = find_line_from(&lines, index, |line| {
                        let text = line.text.trim();
                        line.indent > 0
                            && (text == variant.name
                                || text.starts_with(&format!("{}(", variant.name)))
                    }) {
                        map.add(
                            format!("{}.variant.{}", decl.id, variant.name),
                            line_span(file, &lines[variant_idx]),
                        );
                        index = variant_idx + 1;
                    }
                }
            }
            Item::Trait(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_visibility_marker(&line.text) == format!("trait {}:", decl.name)
                }) {
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                    index = line_idx + 1;
                }
            }
            Item::TraitImpl(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_visibility_marker(&line.text)
                        == format!("impl {} for {}:", decl.trait_name, decl.for_type.to_human())
                }) {
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                    index = line_idx + 1;
                }
            }
            Item::Function(function) => {
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    let text = strip_visibility_marker(&line.text);
                    text.starts_with(&format!("fn {}(", function.name))
                        || text.starts_with(&format!("unsafe fn {}(", function.name))
                }) else {
                    continue;
                };
                index = header_idx + 1;
                let header_span = line_span(file, &lines[header_idx]);
                map.add(&function.id, header_span.clone());
                if function.unsafe_fn {
                    map.add(format!("{}.unsafe", function.id), header_span.clone());
                }
                for param in &function.params {
                    map.add(
                        format!("{}.param.{}", function.id, param.name),
                        header_span.clone(),
                    );
                }
                map_human_stmt_spans(
                    file,
                    &lines,
                    &mut index,
                    4,
                    &function.body,
                    &function.id,
                    map,
                );
            }
            Item::Test(test) => {
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    let text = strip_visibility_marker(&line.text);
                    text == format!("test \"{}\":", test.name)
                        || text == format!("xfail test \"{}\":", test.name)
                }) else {
                    continue;
                };
                index = header_idx + 1;
                let header_span = line_span(file, &lines[header_idx]);
                map.add(&test.id, header_span.clone());
                for idx in 0..test.expectations.len() {
                    if let Some(line_idx) = find_line_from(&lines, index, |line| line.indent == 4) {
                        map.add(
                            format!("{}.expect.{idx}", test.id),
                            line_span(file, &lines[line_idx]),
                        );
                        index = line_idx + 1;
                    }
                }
            }
            Item::Capsule(capsule) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("foreign {} ", capsule.name))
                }) {
                    index = header_idx + 1;
                    map.add(&capsule.id, line_span(file, &lines[header_idx]));
                }
            }
            // A carried section is addressed by its header line: that is where
            // an editor or an agent should land when it opens the id.
            Item::Data(section) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("data {} ", section.name))
                }) {
                    index = header_idx + 1;
                    map.add(&section.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Blob(section) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("blob {} ", section.name))
                }) {
                    index = header_idx + 1;
                    map.add(&section.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Note(note) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("note {} on ", note.name))
                }) {
                    index = header_idx + 1;
                    map.add(&note.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Cell(cell) => {
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    let text = line.text.trim_end_matches(':');
                    text == format!("cell {}", cell.name)
                        || text.starts_with(&format!("cell {} ", cell.name))
                }) else {
                    continue;
                };
                index = header_idx + 1;
                map.add(&cell.id, line_span(file, &lines[header_idx]));
                if let CellBody::Code { body, .. } = &cell.body {
                    map_human_stmt_spans(file, &lines, &mut index, 4, body, &cell.id, map);
                }
            }
            Item::Share(share) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("share {}:", share.name))
                }) {
                    index = line_idx + 1;
                    map.add(&share.id, line_span(file, &lines[line_idx]));
                }
            }
            Item::Pipeline(pipeline) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text == format!("pipeline {}:", pipeline.name)
                }) {
                    index = line_idx + 1;
                    map.add(&pipeline.id, line_span(file, &lines[line_idx]));
                }
            }
        }
    }
}

fn map_human_stmt_spans(
    file: &str,
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
    body: &[Stmt],
    prefix: &str,
    map: &mut SourceMap,
) {
    let mut line_idx = *index;
    for (stmt_idx, stmt) in body.iter().enumerate() {
        // A tuple binding's parts are on its line.
        if !stmt.is_tuple_part() {
            let Some(next) = next_stmt_line(lines, index, indent) else {
                return;
            };
            line_idx = next;
            *index = next + 1;
        } else if line_idx == *index {
            line_idx = line_idx.saturating_sub(1);
        }
        let id = format!("{prefix}.stmt.{stmt_idx}");
        let span = line_span(file, &lines[line_idx]);
        map_stmt_and_expr_spans(stmt, &id, span.clone(), map);
        map_human_child_bodies(file, lines, index, indent, stmt, &id, map);
        if matches!(stmt, Stmt::Asm(_)) {
            // An assembly block's lines are opaque; skip past its whole body.
            while *index < lines.len()
                && (lines[*index].text.is_empty()
                    || (lines[*index].indent >= indent + 4 && !lines[*index].text.is_empty()))
            {
                if !lines[*index].text.is_empty() && lines[*index].indent < indent + 4 {
                    break;
                }
                *index += 1;
            }
        }
    }
}

/// Map the nested bodies of a compound statement, using the same id scheme the
/// interpreter walks: `.then`/`.else` for a branch, `.body` for a loop, and
/// `.arm.<n>` for a match arm. Every branch is covered here so a nested
/// statement is never left without a source position — `while` bodies, `else`
/// bodies, and match arms previously had none, which left a debugger step
/// inside a loop with no line to open.
fn map_human_child_bodies(
    file: &str,
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
    stmt: &Stmt,
    id: &str,
    map: &mut SourceMap,
) {
    match stmt {
        Stmt::If {
            then_body,
            else_body,
            ..
        } => {
            map_human_nested_stmt_spans(
                file,
                lines,
                index,
                indent + 4,
                then_body,
                &format!("{id}.then"),
                map,
            );
            if !else_body.is_empty() {
                // `else:` sits at the `if`'s own indent, so the scanner would
                // otherwise hand it to the next sibling statement — which
                // silently gave that statement the `else:` line as its
                // position.
                skip_block_header(lines, index, indent, "else:");
                map_human_nested_stmt_spans(
                    file,
                    lines,
                    index,
                    indent + 4,
                    else_body,
                    &format!("{id}.else"),
                    map,
                );
            }
        }
        Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
            map_human_nested_stmt_spans(
                file,
                lines,
                index,
                indent + 4,
                body,
                &format!("{id}.body"),
                map,
            )
        }
        // `if let` has its arms where an `if` has its bodies.
        Stmt::Match {
            arms, if_let: true, ..
        } => {
            for (arm_idx, arm) in arms.iter().enumerate() {
                if arm_idx == 1 {
                    if arm.body.is_empty() {
                        continue;
                    }
                    skip_block_header(lines, index, indent, "else:");
                }
                map_human_nested_stmt_spans(
                    file,
                    lines,
                    index,
                    indent + 4,
                    &arm.body,
                    &format!("{id}.arm.{arm_idx}"),
                    map,
                );
            }
        }
        Stmt::Match { arms, .. } => {
            for (arm_idx, arm) in arms.iter().enumerate() {
                // Each `case ...:` header sits at the match's body indent.
                skip_case_header(lines, index, indent + 4);
                map_human_nested_stmt_spans(
                    file,
                    lines,
                    index,
                    indent + 8,
                    &arm.body,
                    &format!("{id}.arm.{arm_idx}"),
                    map,
                );
            }
        }
        _ => {}
    }
}

/// Advance past a block header (`else:`) sitting at `indent`, so it is not
/// mistaken for the next statement at that level.
fn skip_block_header(lines: &[SourceLine], index: &mut usize, indent: usize, header: &str) {
    let mut probe = *index;
    while probe < lines.len() {
        let line = &lines[probe];
        if line.text.is_empty() {
            probe += 1;
            continue;
        }
        if line.indent == indent && line.text.trim() == header {
            *index = probe + 1;
        }
        return;
    }
}

/// Advance past a `case ...:` arm header sitting at `indent`.
fn skip_case_header(lines: &[SourceLine], index: &mut usize, indent: usize) {
    let mut probe = *index;
    while probe < lines.len() {
        let line = &lines[probe];
        if line.text.is_empty() {
            probe += 1;
            continue;
        }
        if line.indent == indent && line.text.trim_start().starts_with("case ") {
            *index = probe + 1;
        }
        return;
    }
}

fn map_human_nested_stmt_spans(
    file: &str,
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
    body: &[Stmt],
    prefix: &str,
    map: &mut SourceMap,
) {
    let mut line_idx = *index;
    for (stmt_idx, stmt) in body.iter().enumerate() {
        // A tuple binding's parts are on its line.
        if !stmt.is_tuple_part() {
            let Some(next) = next_stmt_line(lines, index, indent) else {
                return;
            };
            line_idx = next;
            *index = next + 1;
        } else if line_idx == *index {
            line_idx = line_idx.saturating_sub(1);
        }
        let id = format!("{prefix}.{stmt_idx}");
        let span = line_span(file, &lines[line_idx]);
        map_stmt_and_expr_spans(stmt, &id, span.clone(), map);
        map_human_child_bodies(file, lines, index, indent, stmt, &id, map);
    }
}

fn map_agent_source(file: &str, source: &str, program: &Program, map: &mut SourceMap) {
    // The agent view closes blocks with `}`, so its lines are never joined.
    let lines = physical_lines(source);
    let mut index = 0;
    for item in &program.items {
        match item {
            Item::Const(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("CONST {} ", decl.name))
                }) {
                    index = line_idx + 1;
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                }
            }
            Item::Data(section) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("DATA {} ", section.name))
                }) {
                    index = header_idx + 1;
                    map.add(&section.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Blob(section) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("BLOB {} ", section.name))
                }) {
                    index = header_idx + 1;
                    map.add(&section.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Note(note) => {
                if let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("NOTE {} ON ", note.name))
                }) {
                    index = header_idx + 1;
                    map.add(&note.id, line_span(file, &lines[header_idx]));
                }
            }
            Item::Cell(cell) => {
                let Some(header_idx) = find_line_from(&lines, index, |line| {
                    line.text == format!("MDCELL {}", cell.name)
                        || line.text.starts_with(&format!("CELL {} ", cell.name))
                }) else {
                    continue;
                };
                index = header_idx + 1;
                map.add(&cell.id, line_span(file, &lines[header_idx]));
                if let CellBody::Code { body, .. } = &cell.body {
                    let name = |idx: usize| format!("{}.stmt.{idx}", cell.id);
                    map_agent_block_spans(file, &lines, &mut index, body, &name, map);
                }
            }
            Item::Struct(decl) => {
                let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_agent_visibility_marker(&line.text)
                        .starts_with(&format!("S {} ", decl.name))
                }) else {
                    continue;
                };
                index = line_idx + 1;
                let span = line_span(file, &lines[line_idx]);
                map.add(&decl.id, span.clone());
                for field in &decl.fields {
                    map.add(format!("{}.field.{}", decl.id, field.name), span.clone());
                }
            }
            Item::Enum(decl) => {
                // The agent view writes an enum as `EN Name { A; B }`, so the
                // header and every variant share one line span.
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_agent_visibility_marker(&line.text)
                        .starts_with(&format!("EN {}", decl.name))
                }) {
                    let span = line_span(file, &lines[line_idx]);
                    map.add(&decl.id, span.clone());
                    for variant in &decl.variants {
                        map.add(
                            format!("{}.variant.{}", decl.id, variant.name),
                            span.clone(),
                        );
                    }
                    index = line_idx + 1;
                }
            }
            Item::Trait(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_agent_visibility_marker(&line.text)
                        .starts_with(&format!("TR {}", decl.name))
                }) {
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                    index = line_idx + 1;
                }
            }
            Item::TraitImpl(decl) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    strip_agent_visibility_marker(&line.text).starts_with(&format!(
                        "IM {} {}",
                        decl.trait_name,
                        decl.for_type.to_agent()
                    ))
                }) {
                    map.add(&decl.id, line_span(file, &lines[line_idx]));
                    index = line_idx + 1;
                }
            }
            Item::Function(function) => {
                let Some(line_idx) = find_line_from(&lines, index, |line| {
                    let text = strip_agent_visibility_marker(&line.text);
                    text.starts_with(&format!("F {}(", function.name))
                        || text.starts_with(&format!("UF {}(", function.name))
                        || text.starts_with(&format!("unsafe F {}(", function.name))
                }) else {
                    continue;
                };
                index = line_idx + 1;
                let span = line_span(file, &lines[line_idx]);
                map.add(&function.id, span.clone());
                if function.unsafe_fn {
                    map.add(format!("{}.unsafe", function.id), span.clone());
                }
                for param in &function.params {
                    map.add(
                        format!("{}.param.{}", function.id, param.name),
                        span.clone(),
                    );
                }
                let name = |idx: usize| format!("{}.stmt.{idx}", function.id);
                map_agent_block_spans(file, &lines, &mut index, &function.body, &name, map);
            }
            Item::Test(test) => {
                let Some(line_idx) = find_line_from(&lines, index, |line| {
                    let text = strip_agent_visibility_marker(&line.text);
                    text == format!("TEST \"{}\" {{", test.name)
                        || text == format!("XTEST \"{}\" {{", test.name)
                }) else {
                    continue;
                };
                index = line_idx + 1;
                let span = line_span(file, &lines[line_idx]);
                map.add(&test.id, span);
                for idx in 0..test.expectations.len() {
                    if let Some(expect_idx) = next_agent_stmt_line(&lines, &mut index) {
                        map.add(
                            format!("{}.expect.{idx}", test.id),
                            line_span(file, &lines[expect_idx]),
                        );
                        index = expect_idx + 1;
                    }
                }
            }
            Item::Capsule(capsule) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("CAP {} ", capsule.name))
                }) {
                    index = line_idx + 1;
                    map.add(&capsule.id, line_span(file, &lines[line_idx]));
                }
            }
            Item::Share(share) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text.starts_with(&format!("SHARE {} ", share.name))
                }) {
                    index = line_idx + 1;
                    map.add(&share.id, line_span(file, &lines[line_idx]));
                }
            }
            Item::Pipeline(pipeline) => {
                if let Some(line_idx) = find_line_from(&lines, index, |line| {
                    line.text == format!("PIPELINE {}", pipeline.name)
                }) {
                    index = line_idx + 1;
                    map.add(&pipeline.id, line_span(file, &lines[line_idx]));
                }
            }
        }
    }
}

/// Give the statements of an agent block their lines, up to and with the `}`
/// that closes it. `name` makes a statement's id from its place in the block.
fn map_agent_block_spans(
    file: &str,
    lines: &[SourceLine],
    index: &mut usize,
    body: &[Stmt],
    name: &dyn Fn(usize) -> String,
    map: &mut SourceMap,
) {
    map_agent_stmts(file, lines, index, body, name, map);
    if next_agent_stmt_line(lines, index).is_none() && *index < lines.len() {
        *index += 1;
    }
}

fn map_agent_stmts(
    file: &str,
    lines: &[SourceLine],
    index: &mut usize,
    body: &[Stmt],
    name: &dyn Fn(usize) -> String,
    map: &mut SourceMap,
) {
    let mut line_idx = *index;
    for (stmt_idx, stmt) in body.iter().enumerate() {
        // A tuple binding's parts are on its line.
        if !stmt.is_tuple_part() {
            let Some(next) = next_agent_stmt_line(lines, index) else {
                return;
            };
            line_idx = next;
            *index = next + 1;
        }
        let id = name(stmt_idx);
        let span = line_span(file, &lines[line_idx.min(lines.len() - 1)]);
        map_stmt_and_expr_spans(stmt, &id, span, map);
        let block = |index: &mut usize, body: &[Stmt], part: &str, map: &mut SourceMap| {
            let name = |idx: usize| format!("{id}.{part}.{idx}");
            map_agent_block_spans(file, lines, index, body, &name, map);
        };
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                block(index, then_body, "then", map);
                if else_body.is_empty() {
                    continue;
                }
                match next_agent_stmt_line(lines, index).map(|line| lines[line].text.as_str()) {
                    Some("EL {") => {
                        *index += 1;
                        block(index, else_body, "else", map);
                    }
                    // `EI cond {` is the `if` that the else holds.
                    _ => {
                        let name = |idx: usize| format!("{id}.else.{idx}");
                        map_agent_stmts(file, lines, index, else_body, &name, map);
                    }
                }
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                block(index, body, "body", map)
            }
            Stmt::Match { arms, if_let, .. } => {
                for (arm_idx, arm) in arms.iter().enumerate() {
                    if *if_let && arm_idx == 1 && arm.body.is_empty() {
                        continue;
                    }
                    // Each arm has a header, `Shape::Circle(r) => {` or the
                    // `EL {` of an `IF LET`, whose own line is its first.
                    if !(*if_let && arm_idx == 0) && next_agent_stmt_line(lines, index).is_some() {
                        *index += 1;
                    }
                    block(index, &arm.body, &format!("arm.{arm_idx}"), map);
                }
                if !*if_let && next_agent_stmt_line(lines, index).is_none() {
                    *index = (*index + 1).min(lines.len());
                }
            }
            Stmt::Asm(_) => {
                while *index < lines.len() && lines[*index].text != "}" {
                    *index += 1;
                }
                *index = (*index + 1).min(lines.len());
            }
            _ => {}
        }
    }
}

fn map_stmt_and_expr_spans(stmt: &Stmt, id: &str, span: SourceSpan, map: &mut SourceMap) {
    map.add(id, span.clone());
    match stmt {
        Stmt::Let { expr, .. } => map_expr_spans(expr, &format!("{id}.expr"), span, map),
        Stmt::Return(Some(expr)) => map_expr_spans(expr, &format!("{id}.expr"), span, map),
        Stmt::Return(None) => {}
        Stmt::Require(expr) => map_expr_spans(expr, &format!("{id}.expr"), span, map),
        Stmt::If { cond, .. } => map_expr_spans(cond, &format!("{id}.cond"), span, map),
        Stmt::For { start, end, .. } => {
            map.add(format!("{id}.loop"), span.clone());
            map_expr_spans(start, &format!("{id}.start"), span.clone(), map);
            map_expr_spans(end, &format!("{id}.end"), span, map);
        }
        Stmt::ForEach { iterable, .. } => {
            map.add(format!("{id}.loop"), span.clone());
            map_expr_spans(iterable, &format!("{id}.iterable"), span, map);
        }
        Stmt::While { cond, .. } => {
            map.add(format!("{id}.loop"), span.clone());
            map_expr_spans(cond, &format!("{id}.cond"), span, map);
        }
        Stmt::Match { scrutinee, .. } => {
            map_expr_spans(scrutinee, &format!("{id}.scrutinee"), span, map);
        }
        Stmt::Assign { target, expr, .. } => {
            map_expr_spans(target, &format!("{id}.target"), span.clone(), map);
            map_expr_spans(expr, &format!("{id}.expr"), span, map);
        }
        Stmt::Break | Stmt::Continue => {}
        Stmt::Expr(expr) => map_expr_spans(expr, &format!("{id}.expr"), span, map),
        Stmt::Asm(_) => map.add(format!("{id}.asm"), span),
    }
}

fn map_expr_spans(expr: &Expr, id: &str, span: SourceSpan, map: &mut SourceMap) {
    map.add(id, span.clone());
    match expr {
        Expr::Lambda { body, .. } => map_expr_spans(body, &format!("{id}.body"), span, map),
        Expr::Unary { expr, .. } | Expr::Try(expr) => {
            map_expr_spans(expr, &format!("{id}.expr"), span, map)
        }
        Expr::Binary { left, right, .. } => {
            map_expr_spans(left, &format!("{id}.left"), span.clone(), map);
            map_expr_spans(right, &format!("{id}.right"), span, map);
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            map_expr_spans(cond, &format!("{id}.cond"), span.clone(), map);
            map_expr_spans(then_value, &format!("{id}.then"), span.clone(), map);
            map_expr_spans(else_value, &format!("{id}.else"), span, map);
        }
        Expr::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                map_expr_spans(item, &format!("{id}.item.{idx}"), span.clone(), map);
            }
        }
        Expr::FormatString { values, .. } => {
            for (idx, value) in values.iter().enumerate() {
                map_expr_spans(value, &format!("{id}.value.{idx}"), span.clone(), map);
            }
        }
        Expr::Call { args, .. } => {
            for (idx, arg) in args.iter().enumerate() {
                map_expr_spans(arg, &format!("{id}.arg.{idx}"), span.clone(), map);
            }
        }
        Expr::Cast { expr, .. } => map_expr_spans(expr, &format!("{id}.expr"), span, map),
        Expr::Field { base, .. } => map_expr_spans(base, &format!("{id}.base"), span, map),
        Expr::Index { base, index } => {
            map_expr_spans(base, &format!("{id}.base"), span.clone(), map);
            map_expr_spans(index, &format!("{id}.index"), span, map);
        }
        Expr::SliceRange { base, start, end } => {
            map_expr_spans(base, &format!("{id}.base"), span.clone(), map);
            map_expr_spans(start, &format!("{id}.start"), span.clone(), map);
            map_expr_spans(end, &format!("{id}.end"), span, map);
        }
        Expr::Int(_)
        | Expr::Float(_)
        | Expr::Bool(_)
        | Expr::String(_)
        | Expr::Var(_)
        | Expr::TraitConst { .. } => {}
    }
}

fn parse_error_to_diagnostic(file: &str, source: &str, message: &str) -> ParseDiagnostic {
    let (code, suggestion) = if message.contains("must end with ':'") {
        ("missing_colon", "insert ':' at the end of the block header")
    } else if message.contains("missing closing '}'") {
        (
            "missing_closing_brace",
            "insert a matching '}' before the next declaration or end of file",
        )
    } else if message.contains("unexpected character") || message.contains("invalid float literal")
    {
        ("invalid_token", "replace the invalid token")
    } else if message.contains("unknown top-level item") || message.contains("unknown agent item") {
        ("unknown_item", "use a supported declaration form")
    } else if message.contains("expected token") {
        (
            "unexpected_token",
            "insert the expected token or rewrite the expression",
        )
    } else {
        ("parse_error", "rewrite this syntax using the v1 grammar")
    };
    let span = approximate_error_span(file, source, message);
    let mut diagnostic = ParseDiagnostic::new(code, message.to_string()).suggest(suggestion);
    if let Some(span) = span {
        diagnostic = diagnostic.with_span(span);
    }
    diagnostic
}

fn approximate_error_span(file: &str, source: &str, message: &str) -> Option<SourceSpan> {
    let fragment = message
        .rsplit_once(':')
        .map(|(_, after)| after.trim())
        .filter(|value| !value.is_empty());
    for (idx, line) in source.lines().enumerate() {
        let trimmed = strip_comment(line).trim();
        if let Some(fragment) = fragment {
            if !fragment.is_empty() && trimmed.contains(fragment) {
                return Some(SourceSpan::new(
                    file,
                    idx + 1,
                    line.find(fragment).unwrap_or(0) + 1,
                    idx + 1,
                    line.len() + 1,
                ));
            }
        }
        if !trimmed.is_empty() {
            return Some(SourceSpan::new(file, idx + 1, 1, idx + 1, line.len() + 1));
        }
    }
    None
}

fn find_line_from(
    lines: &[SourceLine],
    start: usize,
    predicate: impl Fn(&SourceLine) -> bool,
) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, line)| predicate(line))
        .map(|(idx, _)| idx)
}

fn next_stmt_line(lines: &[SourceLine], index: &mut usize, indent: usize) -> Option<usize> {
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent < indent {
            return None;
        }
        if line.indent == indent {
            return Some(*index);
        }
        *index += 1;
    }
    None
}

fn next_agent_stmt_line(lines: &[SourceLine], index: &mut usize) -> Option<usize> {
    while *index < lines.len() {
        if lines[*index].text.is_empty() {
            *index += 1;
            continue;
        }
        if lines[*index].text == "}" {
            return None;
        }
        return Some(*index);
    }
    None
}

fn line_span(file: &str, line: &SourceLine) -> SourceSpan {
    let start_col = line.indent + 1;
    SourceSpan::new(
        file,
        line.line_no,
        start_col,
        line.line_no,
        line.raw.len() + 1,
    )
}

#[derive(Clone, Debug)]
pub(crate) struct SourceLine {
    line_no: usize,
    pub(crate) indent: usize,
    pub(crate) text: String,
    pub(crate) raw: String,
    /// The index of the last line this one goes on to, itself when it ends
    /// where it starts.
    pub(crate) last: usize,
    /// Its `#` comment, with the `#`.
    pub(crate) comment: Option<String>,
    /// It is not Forgentex: foreign code or a section's content.
    pub(crate) carried: bool,
}

/// The lines of a file as they are, each with its comment cut off.
fn physical_lines(source: &str) -> Vec<SourceLine> {
    source
        .lines()
        .enumerate()
        .map(|(idx, line)| {
            let line = line.replace('\t', "    ");
            let indent = line.chars().take_while(|ch| *ch == ' ').count();
            let text = strip_comment(&line);
            SourceLine {
                line_no: idx + 1,
                indent,
                last: idx,
                comment: (text.len() < line.len()).then(|| line[text.len()..].to_string()),
                text: text.trim().to_string(),
                raw: line,
                carried: false,
            }
        })
        .collect()
}

/// The lines of a human-view file, with those that belong together joined.
pub(crate) fn source_lines(source: &str) -> Vec<SourceLine> {
    let mut lines = physical_lines(source);
    // A line with a bracket still open goes on in the lines that close it:
    // a long list, map, or call may be written one entry per line. The lines
    // it takes in are left blank, so every line keeps its number. A region
    // carried verbatim, a capsule's foreign code or a section's content, is
    // not Forgentex and is never joined.
    let mut verbatim = crate::lexer::Verbatim::None;
    let mut index = 0;
    while index < lines.len() {
        let indent = lines[index].raw.len() - lines[index].raw.trim_start().len();
        if verbatim.carries(lines[index].raw.trim(), indent) {
            lines[index].carried = true;
            lines[index].comment = None;
            index += 1;
            continue;
        }
        // A text block, `"""` at the end of a line, becomes a string literal
        // here, so the rest of the parser sees one string.
        let mut next = index + 1;
        if crate::lexer::opens_text_block(lines[index].raw.trim()) {
            verbatim = crate::lexer::Verbatim::None;
            next = take_text_block(&mut lines, index);
        }
        let mut depth = open_brackets(&lines[index].text);
        // A line that goes on is indented deeper than the one it continues,
        // or closes it, `]`; any other ends the join, so a bracket left open
        // is reported on its own line rather than swallowing the next one.
        let opener = lines[index].indent;
        while depth > 0
            && next < lines.len()
            && (lines[next].text.is_empty()
                || lines[next].indent > opener
                || lines[next].text.starts_with([')', ']', '}']))
        {
            // A text block inside the brackets is one string before it joins.
            let after = if crate::lexer::opens_text_block(lines[next].raw.trim()) {
                take_text_block(&mut lines, next)
            } else {
                next + 1
            };
            let piece = std::mem::take(&mut lines[next].text);
            depth += open_brackets(&piece);
            if !piece.is_empty() {
                lines[index].text.push(' ');
                lines[index].text.push_str(&piece);
            }
            next = after;
        }
        lines[index].last = next - 1;
        index = next;
    }
    lines
}

/// Fold the text block opened at the end of `lines[open]` into that line as
/// one string literal, and return the index of the line after the block.
///
/// The text is the lines between the opening `"""` and the line that starts
/// with the closing one, joined by newlines, with as much leading space taken
/// from each as the closing `"""` is indented; so the block may be indented
/// with its code and the text keeps only its own indentation. What follows the
/// closing `"""` on its line goes on after the string, `""")`. The lines the
/// block took are left blank, so every line keeps its number; the line that
/// opened it may then go on in brackets as any line may.
fn take_text_block(lines: &mut [SourceLine], open: usize) -> usize {
    let close =
        (open + 1..lines.len()).find(|&index| lines[index].raw.trim_start().starts_with("\"\"\""));
    let Some(close) = close else {
        // Unclosed: the line keeps its `"""`, which the parser reports.
        return open + 1;
    };
    let margin = lines[close].raw.len() - lines[close].raw.trim_start().len();
    let text = (open + 1..close)
        .map(|index| {
            let raw = &lines[index].raw;
            let leading = raw.len() - raw.trim_start().len();
            raw[leading.min(margin)..].to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut literal = String::from("\"");
    for ch in text.chars() {
        crate::ast::push_escaped_char(&mut literal, ch);
    }
    literal.push('"');
    let rest = &lines[close].raw.trim_start()["\"\"\"".len()..];
    let after = strip_comment(rest);
    let comment = (after.len() < rest.len()).then(|| rest[after.len()..].to_string());
    let after = after.trim().to_string();
    let head = lines[open].text.trim_end_matches("\"\"\"").to_string();
    lines[open].text = format!("{head}{literal}{after}");
    for line in &mut lines[open + 1..=close] {
        line.text.clear();
        line.comment = None;
    }
    lines[close].comment = comment;
    close + 1
}

/// How many brackets a line leaves open, outside its string literals.
pub(crate) fn open_brackets(text: &str) -> i64 {
    let mut depth = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// A line without its `#` comment. A `#` inside a string literal, `"x#y"` or
/// `f"{n:#>6}"`, is text, not a comment.
fn strip_comment(line: &str) -> &str {
    match crate::lexer::comment_start(line) {
        Some(index) => &line[..index],
        None => line,
    }
}

fn parse_quoted_name(value: &str) -> Result<String, String> {
    let value = value.trim();
    if !value.starts_with('"') || !value.ends_with('"') || value.len() < 2 {
        return Err(format!("test name must be quoted: {value}"));
    }
    Ok(value[1..value.len() - 1]
        .replace("\\\"", "\"")
        .replace("\\n", "\n")
        .replace("\\\\", "\\"))
}

/// Keep a `module` or `import` line, in either syntax, on the program.
fn read_module_marker(program: &mut Program, text: &str) {
    let mut words = text.split_whitespace();
    match (words.next(), words.next()) {
        (Some("module" | "M"), Some(name)) => program.header.module = Some(name.to_string()),
        (Some("import" | "I" | "IMPORT"), Some(name))
            if !program.header.imports.iter().any(|known| known == name) =>
        {
            program.header.imports.push(name.to_string());
        }
        _ => {}
    }
}

/// Which items carry `pub` or `export`. The word is on the item's first line
/// and the item is known only once it is read, so each is noted at the next
/// line after it.
#[derive(Default)]
struct Exports {
    waiting: Option<(usize, &'static str)>,
}

impl Exports {
    fn see(&mut self, program: &mut Program, line: &str) {
        self.settle(program);
        self.waiting = ["pub", "export"]
            .into_iter()
            .find(|word| {
                line.split_whitespace()
                    .next()
                    .is_some_and(|first| first == *word || first == word.to_uppercase())
            })
            .map(|word| (program.items.len(), word));
    }

    fn settle(&mut self, program: &mut Program) {
        if let Some((index, word)) = self.waiting.take() {
            if let Some(item) = program.items.get(index) {
                let id = crate::section::item_id(item).to_string();
                program.header.exported.insert(id, word.to_string());
            }
        }
    }
}

fn is_human_module_marker(text: &str) -> bool {
    text.starts_with("module ") || text.starts_with("import ")
}

fn strip_visibility_marker(text: &str) -> &str {
    text.strip_prefix("export ")
        .or_else(|| text.strip_prefix("pub "))
        .unwrap_or(text)
}

fn is_agent_module_marker(text: &str) -> bool {
    text.starts_with("M ") || text.starts_with("I ") || text.starts_with("IMPORT ")
}

/// The header of a struct or enum in the agent view, `S` or `EN`.
fn is_agent_fields_header(line: &str) -> bool {
    let line = strip_agent_visibility_marker(line);
    (line.starts_with("S ") || line.starts_with("EN ")) && line.contains('{')
}

/// Put a struct or enum written with a field per line on one line. The agent
/// view writes it on one; it takes several when a field has a comment.
fn fold_agent_fields<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in lines {
        match out.last_mut() {
            Some(header) if open => {
                let end = line.starts_with('}');
                header.push_str(if header.ends_with('{') || end {
                    " "
                } else {
                    "; "
                });
                header.push_str(line);
                open = !end && open_brackets(header) > 0;
            }
            _ => {
                open = is_agent_fields_header(line) && open_brackets(line) > 0;
                out.push(line.to_string());
            }
        }
    }
    out
}

/// A struct or enum on one line of the agent view, as its header up to the
/// `{` and its fields.
pub(crate) fn split_agent_fields(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if !is_agent_fields_header(line) || !line.ends_with('}') {
        return None;
    }
    let (head, body) = line.strip_suffix('}')?.split_once('{')?;
    let fields = split_top_level(body, ';')
        .into_iter()
        .map(|field| field.trim().to_string())
        .filter(|field| !field.is_empty())
        .collect();
    Some((format!("{}{{", head), fields))
}

fn strip_agent_visibility_marker(text: &str) -> &str {
    text.strip_prefix("EXPORT ")
        .or_else(|| text.strip_prefix("PUB "))
        .unwrap_or(text)
}

fn parse_attribute_line(text: &str) -> Result<Attribute, String> {
    let body = text
        .strip_prefix('@')
        .ok_or_else(|| format!("invalid attribute: {text}"))?;
    parse_attribute_body(body)
}

fn parse_agent_attribute_line(text: &str) -> Result<Attribute, String> {
    let body = text
        .strip_prefix("A ")
        .ok_or_else(|| format!("invalid agent attribute: {text}"))?;
    parse_attribute_body(body.trim())
}

fn parse_attribute_body(body: &str) -> Result<Attribute, String> {
    let body = body.trim();
    if body.is_empty() {
        return Err("empty attribute".to_string());
    }
    if let Some(open) = body.find('(') {
        let close = body
            .rfind(')')
            .ok_or_else(|| format!("attribute missing ')': {body}"))?;
        if close != body.len() - 1 {
            return Err(format!("unexpected text after attribute: {body}"));
        }
        let name = body[..open].trim();
        if name.is_empty() {
            return Err(format!("attribute missing name: {body}"));
        }
        let args = split_top_level(&body[open + 1..close], ',')
            .into_iter()
            .map(str::trim)
            .filter(|arg| !arg.is_empty())
            .map(|arg| arg.trim_matches('"').to_string())
            .collect();
        Ok(Attribute {
            name: name.to_string(),
            args,
        })
    } else {
        Ok(Attribute {
            name: body.to_string(),
            args: Vec::new(),
        })
    }
}

fn parse_inline_attributes(text: &str) -> Result<Vec<Attribute>, String> {
    let mut attrs = Vec::new();
    for token in text.split_whitespace() {
        attrs.push(parse_attribute_line(token)?);
    }
    Ok(attrs)
}

fn split_type_and_inline_attrs(text: &str) -> Result<(&str, Vec<Attribute>), String> {
    if let Some(index) = text.find(" @") {
        let ty = text[..index].trim();
        let attrs = parse_inline_attributes(text[index + 1..].trim())?;
        Ok((ty, attrs))
    } else {
        Ok((text.trim(), Vec::new()))
    }
}

/// A function's declaration from its header alone, `fn name[T: Bound](x: T) ->
/// T effects [alloc]`, with an empty body. This is how a built-in is declared
/// (see `builtins.rs`): in the language's own syntax, so the passes that read
/// a function's signature read a built-in's the same way.
pub(crate) fn parse_function_signature(header: &str) -> Result<FunctionDecl, String> {
    let (name, type_params, type_bounds, unsafe_fn, params, ret, effects) =
        parse_human_function_header(&format!("{}:", header.trim()))?;
    let mut function = FunctionDecl::new(name, unsafe_fn, params, ret, Vec::new());
    function.type_params = type_params;
    function.type_bounds = type_bounds;
    function.effects = effects;
    Ok(function)
}

fn parse_human_function_header(text: &str) -> Result<FunctionHeader, String> {
    let header = text
        .strip_suffix(':')
        .ok_or_else(|| format!("function header must end with ':': {text}"))?;
    let (unsafe_fn, rest) = if let Some(rest) = header.strip_prefix("unsafe fn ") {
        (true, rest)
    } else if let Some(rest) = header.strip_prefix("fn ") {
        (false, rest)
    } else {
        return Err(format!("invalid function header: {text}"));
    };
    let open = rest
        .find('(')
        .ok_or_else(|| format!("function header missing '(': {text}"))?;
    let close =
        closing_paren(rest, open).ok_or_else(|| format!("function header missing ')': {text}"))?;
    let (name, type_params, type_bounds) = split_fn_type_params(&rest[..open])?;
    let params = parse_human_params(&rest[open + 1..close])?;
    let after = rest[close + 1..].trim();
    let (ret, effects) = parse_return_and_effects(after)?;
    Ok((
        name,
        type_params,
        type_bounds,
        unsafe_fn,
        params,
        ret,
        effects,
    ))
}

fn parse_human_trait_method(text: &str) -> Result<TraitMethodDecl, String> {
    let rest = text
        .strip_prefix("requires ")
        .ok_or_else(|| format!("trait method must start with 'requires': {text}"))?;
    let open = rest
        .find('(')
        .ok_or_else(|| format!("trait method missing '(': {text}"))?;
    let close =
        closing_paren(rest, open).ok_or_else(|| format!("trait method missing ')': {text}"))?;
    let name = rest[..open].trim().to_string();
    let params = parse_human_params(&rest[open + 1..close])?;
    let suffix = rest[close + 1..].trim();
    let (signature, default_function) = match suffix.rsplit_once(" default ") {
        Some((signature, function)) if !function.trim().is_empty() => {
            (signature.trim(), Some(function.trim().to_string()))
        }
        _ => (suffix, None),
    };
    let (ret, effects) = parse_return_and_effects(signature)?;
    if !effects.is_empty() {
        return Err("trait method effects are not supported in this slice".to_string());
    }
    Ok(TraitMethodDecl {
        name,
        params,
        ret,
        default_function,
    })
}

fn parse_human_trait_const(text: &str) -> Result<TraitConstDecl, String> {
    let rest = text
        .strip_prefix("requires const ")
        .ok_or_else(|| format!("trait constant must start with 'requires const': {text}"))?;
    let (name, ty) = rest
        .split_once(':')
        .ok_or_else(|| format!("trait constant must use 'requires const name: Type': {text}"))?;
    Ok(TraitConstDecl {
        name: name.trim().to_string(),
        ty: Type::parse(ty),
    })
}

fn parse_agent_trait_method(text: &str) -> Result<TraitMethodDecl, String> {
    let rest = text
        .strip_prefix("REQ ")
        .ok_or_else(|| format!("trait method must start with REQ: {text}"))?;
    let open = rest
        .find('(')
        .ok_or_else(|| format!("trait method missing '(': {text}"))?;
    let close =
        closing_paren(rest, open).ok_or_else(|| format!("trait method missing ')': {text}"))?;
    let name = rest[..open].trim().to_string();
    let params = parse_agent_params(&rest[open + 1..close])?;
    let suffix = rest[close + 1..].trim();
    let (signature, default_function) = match suffix.rsplit_once(" DEFAULT ") {
        Some((signature, function)) if !function.trim().is_empty() => {
            (signature.trim(), Some(function.trim().to_string()))
        }
        _ => (suffix, None),
    };
    let (ret, effects) = parse_return_and_effects(signature)?;
    if !effects.is_empty() {
        return Err("trait method effects are not supported in this slice".to_string());
    }
    Ok(TraitMethodDecl {
        name,
        params,
        ret,
        default_function,
    })
}

fn parse_agent_trait_const(text: &str) -> Result<TraitConstDecl, String> {
    let rest = text
        .strip_prefix("CONST ")
        .ok_or_else(|| format!("trait constant must start with CONST: {text}"))?;
    let (name, ty) = rest
        .split_once(' ')
        .ok_or_else(|| format!("trait constant must use 'CONST name Type': {text}"))?;
    Ok(TraitConstDecl {
        name: name.trim().to_string(),
        ty: Type::parse(ty),
    })
}

/// Where the parenthesis opened at `open` closes. What follows may have its
/// own, as in `(p: i64) -> (i64, str)`.
fn closing_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    text[open..].char_indices().find_map(|(at, ch)| {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(open + at)
    })
}

fn parse_return_and_effects(after: &str) -> Result<(Type, Vec<String>), String> {
    let after = after.trim();
    let (return_text, effect_text) = split_effects_clause(after)?;
    let ret = if let Some(ret) = return_text.trim().strip_prefix("->") {
        Type::parse(ret)
    } else if return_text.trim().is_empty() {
        Type::Void
    } else {
        return Err(format!("invalid function suffix: {after}"));
    };
    Ok((ret, effect_text))
}

fn split_effects_clause(after: &str) -> Result<(&str, Vec<String>), String> {
    let Some(index) = effect_clause_start(after) else {
        return Ok((after, Vec::new()));
    };
    let before = &after[..index];
    let clause = after[index..].trim();
    let rest = clause
        .strip_prefix("effects")
        .ok_or_else(|| format!("invalid effects clause: {clause}"))?
        .trim();
    let inner = rest
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .ok_or_else(|| format!("effects clause must use brackets: {clause}"))?;
    let effects = split_top_level(inner, ',')
        .into_iter()
        .map(str::trim)
        .filter(|effect| !effect.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    Ok((before, effects))
}

fn effect_clause_start(after: &str) -> Option<usize> {
    if after.trim_start().starts_with("effects") {
        return Some(after.len() - after.trim_start().len());
    }
    after
        .find(" effects")
        .map(|index| index + 1)
        .filter(|index| after[*index..].starts_with("effects"))
}

fn parse_human_params(raw: &str) -> Result<Vec<Param>, String> {
    let mut params = Vec::new();
    for part in split_top_level(raw, ',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, ty) = split_once(part, ":")
            .ok_or_else(|| format!("human parameter must be name: Type, got {part}"))?;
        params.push(Param::parse(name.trim(), ty));
    }
    Ok(params)
}

fn parse_human_test_header(text: &str) -> Result<(String, bool), String> {
    let (xfail, rest) = if let Some(rest) = text.strip_prefix("xfail test ") {
        (true, rest)
    } else if let Some(rest) = text.strip_prefix("test ") {
        (false, rest)
    } else {
        return Err(format!("invalid test header: {text}"));
    };
    let name = rest
        .strip_suffix(':')
        .ok_or_else(|| format!("test declaration must end with ':': {text}"))?
        .trim();
    Ok((parse_quoted_name(name)?, xfail))
}

fn parse_human_test_block(
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
) -> Result<Vec<TestExpectation>, String> {
    let mut expectations = Vec::new();
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(format!("unexpected indentation before '{}'", line.text));
        }
        expectations.push(parse_human_test_expectation(&line.text)?);
        *index += 1;
    }
    if expectations.is_empty() {
        return Err("test block must contain at least one expectation".to_string());
    }
    Ok(expectations)
}

fn parse_human_test_expectation(text: &str) -> Result<TestExpectation, String> {
    if let Some(code) = text.strip_prefix("expect_diagnostic ") {
        return Ok(TestExpectation::Diagnostic {
            code: code.trim().to_string(),
        });
    }
    let Some(expr) = text.strip_prefix("expect ") else {
        return Err(format!("invalid test expectation: {text}"));
    };
    Ok(TestExpectation::Expr {
        expr: parse_expr(expr)?,
    })
}

/// After a human `if`/`else if` block, parse a trailing `else:` or chained
/// `else if …:` at the same indent. `else if` desugars to a nested `if` in the
/// `else_body`, so the AST has a single `If` shape regardless of chain length.
fn parse_human_else(
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
) -> Result<Vec<Stmt>, String> {
    if *index >= lines.len() {
        return Ok(Vec::new());
    }
    let line = &lines[*index];
    if line.indent != indent {
        return Ok(Vec::new());
    }
    let text = line.text.as_str();
    if let Some(cond) = text
        .strip_prefix("else if ")
        .and_then(|s| s.strip_suffix(':'))
    {
        *index += 1;
        let then_body = parse_human_block(lines, index, indent + 4)?;
        let else_body = parse_human_else(lines, index, indent)?;
        return Ok(vec![Stmt::If {
            cond: parse_expr(cond)?,
            then_body,
            else_body,
        }]);
    }
    if text == "else:" {
        *index += 1;
        return parse_human_block(lines, index, indent + 4);
    }
    Ok(Vec::new())
}

fn parse_human_block(
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
) -> Result<Vec<Stmt>, String> {
    let mut body = Vec::new();
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(format!("unexpected indentation before '{}'", line.text));
        }
        let text = line.text.as_str();
        if let Some(binding) = text
            .strip_prefix("if let ")
            .and_then(|s| s.strip_suffix(':'))
        {
            *index += 1;
            let then_body = parse_human_block(lines, index, indent + 4)?;
            let else_body = parse_human_else(lines, index, indent)?;
            body.push(if_let(binding, then_body, else_body)?);
            continue;
        }
        if let Some(cond) = text.strip_prefix("if ").and_then(|s| s.strip_suffix(':')) {
            *index += 1;
            let then_body = parse_human_block(lines, index, indent + 4)?;
            let else_body = parse_human_else(lines, index, indent)?;
            body.push(Stmt::If {
                cond: parse_expr(cond)?,
                then_body,
                else_body,
            });
            continue;
        }
        if text.starts_with("if ") {
            return Err(format!("if statement must end with ':': {text}"));
        }
        if text == "else:" || text.starts_with("else if ") || text == "else" {
            return Err(format!("'{text}' has no matching 'if'"));
        }
        if let Some(loop_text) = text.strip_prefix("for ").and_then(|s| s.strip_suffix(':')) {
            let (names, source) =
                split_once(loop_text, " in ").ok_or_else(|| format!("invalid for loop: {text}"))?;
            let (names, var_ty) = loop_counter_type(names)?;
            let (key, var) = loop_names(names)?;
            *index += 1;
            let loop_body = parse_human_block(lines, index, indent + 4)?;
            // A `..` outside brackets makes a range loop; anything else is a
            // collection, so `for x in xs[1 .. 3]:` walks the slice.
            body.push(match split_top_level_range(source) {
                Some((start, end)) => {
                    if let Some(key) = key {
                        return Err(format!(
                            "a range loop binds one name, the count: `for {var} in {} .. {}:`, not `{key}, {var}`",
                            start.trim(),
                            end.trim()
                        ));
                    }
                    if var.starts_with('$') {
                        return Err(format!(
                            "a range loop counts, so it binds one name, not `{}`",
                            crate::ast::spell_binding(&var)
                        ));
                    }
                    Stmt::For {
                        var,
                        var_ty,
                        start: parse_expr(start)?,
                        end: parse_expr(end)?,
                        body: loop_body,
                    }
                }
                None => {
                    if let Some(ty) = var_ty {
                        return Err(format!(
                            "a for-each takes its element's type from what it walks: `for {var} in {}:`, not `{var}: {}`",
                            source.trim(),
                            ty.to_human()
                        ));
                    }
                    let loop_body_with_parts = with_parts(&var, loop_body);
                    Stmt::ForEach {
                        key,
                        var,
                        iterable: parse_expr(source)?,
                        body: loop_body_with_parts,
                    }
                }
            });
            continue;
        }
        if text.starts_with("for ") {
            return Err(format!(
                "for loop must end with ':' and use 'for name in start .. end' or 'for name in items': {text}"
            ));
        }
        if let Some(cond) = text
            .strip_prefix("while ")
            .and_then(|s| s.strip_suffix(':'))
        {
            *index += 1;
            let loop_body = parse_human_block(lines, index, indent + 4)?;
            body.push(Stmt::While {
                cond: parse_expr(cond)?,
                body: loop_body,
            });
            continue;
        }
        if text.starts_with("while ") {
            return Err(format!("while loop must end with ':': {text}"));
        }
        if let Some(scrut) = text
            .strip_prefix("match ")
            .and_then(|s| s.strip_suffix(':'))
        {
            *index += 1;
            let scrutinee = parse_expr(scrut)?;
            let mut arms = Vec::new();
            while *index < lines.len() {
                let arm_line = &lines[*index];
                if arm_line.text.is_empty() {
                    *index += 1;
                    continue;
                }
                if arm_line.indent <= indent {
                    break;
                }
                if arm_line.indent != indent + 4 {
                    return Err(format!(
                        "unexpected indentation in match arm: {}",
                        arm_line.text
                    ));
                }
                let pat = arm_line
                    .text
                    .strip_prefix("case ")
                    .and_then(|s| s.strip_suffix(':'))
                    .ok_or_else(|| {
                        format!("match arm must be 'case <pattern>:': {}", arm_line.text)
                    })?;
                let pattern = parse_pattern(pat.trim())?;
                *index += 1;
                let arm_body = parse_human_block(lines, index, indent + 8)?;
                arms.push(match_arm(pattern, arm_body));
            }
            if arms.is_empty() {
                return Err(format!("match must have at least one case: {text}"));
            }
            body.push(Stmt::Match {
                scrutinee,
                arms,
                if_let: false,
            });
            continue;
        }
        if text.starts_with("match ") {
            return Err(format!("match statement must end with ':': {text}"));
        }
        if text.starts_with("case ") {
            return Err(format!("'{text}' has no matching 'match'"));
        }
        if text == "break" {
            *index += 1;
            body.push(Stmt::Break);
            continue;
        }
        if text == "continue" {
            *index += 1;
            body.push(Stmt::Continue);
            continue;
        }
        if let Some(target) = text.strip_prefix("asm ").and_then(|s| s.strip_suffix(':')) {
            *index += 1;
            let asm = parse_human_asm(target.trim(), lines, index, indent + 4);
            body.push(Stmt::Asm(asm));
            continue;
        }
        if text.starts_with("asm ") {
            return Err(format!("asm block must end with ':': {text}"));
        }
        push_stmt(&mut body, parse_human_simple_stmt(text)?);
        *index += 1;
    }
    Ok(body)
}

fn parse_human_asm(
    target: &str,
    lines: &[SourceLine],
    index: &mut usize,
    indent: usize,
) -> AsmBlock {
    let mut asm = AsmBlock {
        target: target.to_string(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        clobbers: Vec::new(),
        ops: Vec::new(),
    };
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        if line.indent < indent {
            break;
        }
        let text = line.text.as_str();
        if let Some(rest) = text.strip_prefix("in ") {
            if let Some((register, value)) = split_once(rest, ":") {
                asm.inputs.push(AsmBinding {
                    register: register.trim().to_string(),
                    value: value.trim().to_string(),
                });
            }
        } else if let Some(rest) = text.strip_prefix("out ") {
            if let Some((register, value)) = split_once(rest, ":") {
                asm.outputs.push(AsmBinding {
                    register: register.trim().to_string(),
                    value: value.trim().to_string(),
                });
            }
        } else if let Some(rest) = text.strip_prefix("clobber ") {
            asm.clobbers.push(rest.trim().to_string());
        } else if let Some(rest) = text.strip_prefix("op ") {
            asm.ops.push(
                rest.split_whitespace()
                    .map(|part| part.to_string())
                    .collect(),
            );
        }
        *index += 1;
    }
    asm
}

fn parse_human_simple_stmt(text: &str) -> Result<Stmt, String> {
    if let Some(expr) = text.strip_prefix("return ") {
        return Ok(Stmt::Return(Some(parse_expr(expr)?)));
    }
    if text == "return" {
        return Ok(Stmt::Return(None));
    }
    if let Some(expr) = text.strip_prefix("require ") {
        return Ok(Stmt::Require(parse_expr(expr)?));
    }
    if let Some(rest) = text.strip_prefix("let ") {
        let (left, expr) =
            split_assignment(rest).ok_or_else(|| format!("invalid let statement: {text}"))?;
        let (name, ty) = if let Some((name, ty)) = split_once(left, ":") {
            (binding_name(name)?, Some(Type::parse(ty)))
        } else {
            (binding_name(left)?, None)
        };
        return Ok(Stmt::Let {
            name,
            ty,
            expr: parse_expr(expr)?,
        });
    }
    if let Some((target, op, expr)) = split_assignment_op(text) {
        return assignment(target, op, expr);
    }
    Ok(Stmt::Expr(parse_expr(text)?))
}

fn parse_agent_struct(line: &str) -> Result<StructDecl, String> {
    let rest = line
        .strip_prefix("S ")
        .ok_or_else(|| format!("invalid struct line: {line}"))?;
    let open = rest
        .find('{')
        .ok_or_else(|| format!("agent struct missing '{{': {line}"))?;
    let close = rest
        .rfind('}')
        .ok_or_else(|| format!("agent struct missing '}}': {line}"))?;
    let name = rest[..open].trim().to_string();
    let mut fields = Vec::new();
    for field in split_top_level(&rest[open + 1..close], ';') {
        let field = field.trim();
        if field.is_empty() {
            continue;
        }
        let mut parts = field.split_whitespace();
        let name = parts
            .next()
            .ok_or_else(|| format!("invalid field in {line}"))?
            .to_string();
        let rest = parts.collect::<Vec<_>>().join(" ");
        let (ty, attrs) = split_type_and_inline_attrs(&rest)?;
        fields.push(Field {
            name,
            ty: Type::parse(ty),
            attrs,
        });
    }
    struct_decl(&name, Vec::new(), fields)
}

/// A struct from its header's name, `Pair[A, B]`, and its fields.
fn struct_decl(
    header: &str,
    attrs: Vec<Attribute>,
    fields: Vec<Field>,
) -> Result<StructDecl, String> {
    let (name, type_params, bounds) = split_fn_type_params(header)?;
    if let Some(bound) = bounds.first() {
        return Err(format!(
            "struct {name} asks `{0}` of its type parameter; a struct takes any type, and the functions that need `{0}` ask for it, `fn f[{1}: {0}](...)`",
            bound.traits.join(" + "),
            bound.type_param
        ));
    }
    let mut decl = StructDecl::with_attrs(name, attrs, fields);
    decl.type_params = type_params;
    Ok(decl)
}

fn parse_agent_function_header(line: &str) -> Result<FunctionHeader, String> {
    let header = line.trim_end_matches('{').trim();
    let (unsafe_fn, rest) = if let Some(rest) = header.strip_prefix("UF ") {
        (true, rest)
    } else if let Some(rest) = header.strip_prefix("unsafe F ") {
        (true, rest)
    } else if let Some(rest) = header.strip_prefix("F ") {
        (false, rest)
    } else {
        return Err(format!("invalid agent function header: {line}"));
    };
    let open = rest
        .find('(')
        .ok_or_else(|| format!("agent function missing '(': {line}"))?;
    let close =
        closing_paren(rest, open).ok_or_else(|| format!("agent function missing ')': {line}"))?;
    let (name, type_params, type_bounds) = split_fn_type_params(&rest[..open])?;
    let params = parse_agent_params(&rest[open + 1..close])?;
    let after = rest[close + 1..].trim();
    let (ret, effects) = parse_return_and_effects(after)?;
    Ok((
        name,
        type_params,
        type_bounds,
        unsafe_fn,
        params,
        ret,
        effects,
    ))
}

fn parse_agent_params(raw: &str) -> Result<Vec<Param>, String> {
    let mut params = Vec::new();
    for part in split_top_level(raw, ',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut pieces = part.split_whitespace();
        let name = pieces
            .next()
            .ok_or_else(|| format!("invalid agent parameter: {part}"))?;
        let ty = pieces.collect::<Vec<_>>().join(" ");
        if ty.is_empty() {
            return Err(format!("agent parameter missing type: {part}"));
        }
        params.push(Param::parse(name, &ty));
    }
    Ok(params)
}

fn parse_agent_test_header(line: &str) -> Result<(String, bool), String> {
    let header = line.trim_end_matches('{').trim();
    let (xfail, rest) = if let Some(rest) = header.strip_prefix("XTEST ") {
        (true, rest)
    } else if let Some(rest) = header.strip_prefix("TEST ") {
        (false, rest)
    } else {
        return Err(format!("invalid agent test header: {line}"));
    };
    Ok((parse_quoted_name(rest.trim())?, xfail))
}

fn parse_agent_test_block(
    lines: &[String],
    index: &mut usize,
) -> Result<Vec<TestExpectation>, String> {
    let mut expectations = Vec::new();
    let mut closed = false;
    while *index < lines.len() {
        let line = lines[*index].trim();
        if line == "}" {
            *index += 1;
            closed = true;
            break;
        }
        expectations.push(parse_agent_test_expectation(line)?);
        *index += 1;
    }
    if !closed {
        return Err("agent test block is missing closing '}' before end of file".to_string());
    }
    if expectations.is_empty() {
        return Err("agent test block must contain at least one expectation".to_string());
    }
    Ok(expectations)
}

fn parse_agent_test_expectation(line: &str) -> Result<TestExpectation, String> {
    if let Some(code) = line.strip_prefix("EXPECT_DIAGNOSTIC ") {
        return Ok(TestExpectation::Diagnostic {
            code: code.trim().to_string(),
        });
    }
    if let Some(rest) = line.strip_prefix("EXPECT EQ ") {
        let (left, right) = split_expect_eq(rest)?;
        return Ok(TestExpectation::Expr {
            expr: Expr::Binary {
                op: "==".to_string(),
                left: Box::new(parse_expr(left)?),
                right: Box::new(parse_expr(right)?),
            },
        });
    }
    let Some(expr) = line.strip_prefix("EXPECT ") else {
        return Err(format!("invalid agent test expectation: {line}"));
    };
    Ok(TestExpectation::Expr {
        expr: parse_expr(expr)?,
    })
}

/// After an agent `IF`/`EI` block, parse a trailing dense `EL { … }` or chained
/// `EI <cond> { … }`. `EI` desugars to a nested `IF` in the `else_body`.
fn parse_agent_else(lines: &[String], index: &mut usize) -> Result<Vec<Stmt>, String> {
    if *index >= lines.len() {
        return Ok(Vec::new());
    }
    let line = lines[*index].trim();
    if let Some(cond) = line
        .strip_prefix("EI ")
        .and_then(|rest| rest.strip_suffix('{'))
    {
        let cond = cond.trim();
        *index += 1;
        let then_body = parse_agent_block(lines, index)?;
        let else_body = parse_agent_else(lines, index)?;
        return Ok(vec![Stmt::If {
            cond: parse_expr(cond)?,
            then_body,
            else_body,
        }]);
    }
    if line == "EL {" {
        *index += 1;
        return parse_agent_block(lines, index);
    }
    Ok(Vec::new())
}

/// An enum variant declaration: `Name` (data-less) or `Name(Type)` (one payload).
fn parse_enum_variant(text: &str) -> Result<EnumVariant, String> {
    let text = text.trim();
    if let Some(open) = text.find('(') {
        let name = text[..open].trim().to_string();
        let payload = text[open + 1..]
            .strip_suffix(')')
            .ok_or_else(|| format!("enum variant payload must close with ')': {text}"))?;
        // Several values are held as a tuple of them.
        let several = split_top_level(payload, ',').len() > 1;
        let payload = if several {
            Type::parse(&format!("({payload})"))
        } else {
            Type::parse(payload.trim())
        };
        Ok(EnumVariant {
            name,
            payload: Some(payload),
        })
    } else {
        Ok(EnumVariant {
            name: text.to_string(),
            payload: None,
        })
    }
}

/// The variants of `Option` and `Result`, written bare in a pattern.
pub(crate) const BUILTIN_VARIANTS: [(&str, &str); 4] = [
    ("Some", "Option"),
    ("None", "Option"),
    ("Ok", "Result"),
    ("Err", "Result"),
];

/// A match pattern: `_`; a literal (`0`, `-1`, `"add"`, `true`); `Some(x)`,
/// `None`, `Ok(v)`, or `Err(e)`; or an enum variant, `Color::Red` or
/// `Shape::Circle(r)`. A binding of `_` binds nothing.
pub(crate) fn parse_pattern(text: &str) -> Result<Pattern, String> {
    let text = text.trim();
    if text == "_" {
        return Ok(Pattern::Wildcard);
    }
    let literal_start = text.starts_with(|ch: char| ch.is_ascii_digit() || ch == '"' || ch == '-')
        || text == "true"
        || text == "false";
    if literal_start {
        let literal = match parse_expr(text)? {
            Expr::Unary { op, expr } if op == "-" => match *expr {
                Expr::Int(value) => Expr::Int(-value),
                Expr::Float(_) => return Err(float_pattern(text)),
                _ => return Err(pattern_shape(text)),
            },
            Expr::Float(_) => return Err(float_pattern(text)),
            literal @ (Expr::Int(_) | Expr::String(_) | Expr::Bool(_)) => literal,
            _ => return Err(pattern_shape(text)),
        };
        return Ok(Pattern::Literal(literal));
    }
    let (path, binding) = if let Some(open) = text.find('(') {
        let path = text[..open].trim().to_string();
        let name = text[open + 1..]
            .strip_suffix(')')
            .ok_or_else(|| format!("pattern binding must close with ')': {text}"))?
            .trim();
        // `Shape::Rect(w, h)` binds the parts of what the variant holds; what
        // an `Option` or a `Result` holds is one value, `Some((a, b))`.
        let several = path.contains("::") && split_top_level(name, ',').len() > 1;
        let name = if several {
            binding_name(&format!("({name})"))?
        } else {
            binding_name(name)
                .map_err(|_| format!("a pattern binds what the variant holds to a name, as in `Some(x)`, or to a name for each part, as in `Some((a, b))`: {text}"))?
        };
        (path, (name != "_").then_some(name))
    } else {
        (text.to_string(), None)
    };
    let builtin = BUILTIN_VARIANTS.iter().any(|(name, _)| *name == path);
    if !builtin && !path.contains("::") {
        return Err(pattern_shape(text));
    }
    Ok(Pattern::Variant { path, binding })
}

fn pattern_shape(text: &str) -> String {
    format!(
        "a pattern is `_`, a literal (`0`, `\"add\"`, `true`), `Some(x)`, `None`, `Ok(v)`, `Err(e)`, or an enum variant (`Color::Red`, `Shape::Circle(r)`), not: {text}"
    )
}

fn float_pattern(text: &str) -> String {
    format!(
        "a float is not matched exactly, since arithmetic rounds; compare it with `<` or `>` in an `if`: {text}"
    )
}

/// Parse the arms of an agent `MT … { … }` block: each arm is `<pat> => { … }`,
/// ending at the closing `}` of the match.
fn parse_agent_match_arms(lines: &[String], index: &mut usize) -> Result<Vec<MatchArm>, String> {
    let mut arms = Vec::new();
    while *index < lines.len() {
        let line = lines[*index].trim();
        if line == "}" {
            *index += 1;
            return Ok(arms);
        }
        let head = line
            .strip_suffix('{')
            .map(str::trim)
            .and_then(|h| h.strip_suffix("=>"))
            .ok_or_else(|| format!("match arm must be '<pattern> => {{': {line}"))?;
        let pattern = parse_pattern(head.trim())?;
        *index += 1;
        let body = parse_agent_block(lines, index)?;
        arms.push(match_arm(pattern, body));
    }
    Err("agent match is missing closing '}'".to_string())
}

fn parse_agent_block(lines: &[String], index: &mut usize) -> Result<Vec<Stmt>, String> {
    let mut body = Vec::new();
    let mut closed = false;
    while *index < lines.len() {
        let line = lines[*index].trim();
        if line == "}" {
            *index += 1;
            closed = true;
            break;
        }
        if line.starts_with("S ")
            || line.starts_with("F ")
            || line.starts_with("UF ")
            || line.starts_with("unsafe F ")
            || line.starts_with("TEST ")
            || line.starts_with("XTEST ")
        {
            return Err(format!(
                "agent block is missing closing '}}' before: {line}"
            ));
        }
        if let Some(binding) = line
            .strip_prefix("IF LET ")
            .and_then(|rest| rest.strip_suffix('{'))
        {
            *index += 1;
            let then_body = parse_agent_block(lines, index)?;
            let else_body = parse_agent_else(lines, index)?;
            body.push(if_let(binding, then_body, else_body)?);
            continue;
        }
        if line.starts_with("IF ") && line.ends_with('{') {
            let cond = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("IF ")
                .unwrap()
                .trim();
            *index += 1;
            let then_body = parse_agent_block(lines, index)?;
            let else_body = parse_agent_else(lines, index)?;
            body.push(Stmt::If {
                cond: parse_expr(cond)?,
                then_body,
                else_body,
            });
            continue;
        }
        if line.starts_with("FOR ") && line.ends_with('{') {
            let rest = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("FOR ")
                .unwrap()
                .trim();
            // `FOR i 0 n {`; a start with a space in it is parenthesized,
            // `FOR i (a + 1) n {`, so the words are split outside brackets.
            let parts = agent_words(rest);
            if parts.len() < 3 {
                return Err(format!("invalid agent for loop: {line}"));
            }
            let (var, var_ty) = loop_counter_type(parts[0])?;
            let var = var.to_string();
            let start = parts[1];
            let end = parts[2..].join(" ");
            *index += 1;
            body.push(Stmt::For {
                var,
                var_ty,
                start: parse_expr(start)?,
                end: parse_expr(&end)?,
                body: parse_agent_block(lines, index)?,
            });
            continue;
        }
        if line.starts_with("FE ") && line.ends_with('{') {
            let rest = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("FE ")
                .unwrap()
                .trim();
            let Some((names, iterable)) = rest.split_once(char::is_whitespace) else {
                return Err(format!("invalid agent for-each loop: {line}"));
            };
            let (key, var) = loop_names(names)?;
            *index += 1;
            let iterable = parse_expr(iterable.trim())?;
            let inner = with_parts(&var, parse_agent_block(lines, index)?);
            body.push(Stmt::ForEach {
                key,
                var,
                iterable,
                body: inner,
            });
            continue;
        }
        if line.starts_with("WH ") && line.ends_with('{') {
            let cond = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("WH ")
                .unwrap()
                .trim();
            *index += 1;
            body.push(Stmt::While {
                cond: parse_expr(cond)?,
                body: parse_agent_block(lines, index)?,
            });
            continue;
        }
        if line.starts_with("MT ") && line.ends_with('{') {
            let scrut = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("MT ")
                .unwrap()
                .trim();
            *index += 1;
            let arms = parse_agent_match_arms(lines, index)?;
            body.push(Stmt::Match {
                scrutinee: parse_expr(scrut)?,
                arms,
                if_let: false,
            });
            continue;
        }
        if line.starts_with("ASM ") && line.ends_with('{') {
            let target = line
                .trim_end_matches('{')
                .trim()
                .strip_prefix("ASM ")
                .unwrap()
                .trim()
                .to_string();
            *index += 1;
            body.push(Stmt::Asm(parse_agent_asm(target, lines, index)));
            continue;
        }
        push_stmt(&mut body, parse_agent_simple_stmt(line)?);
        *index += 1;
    }
    if !closed {
        return Err("agent block is missing closing '}' before end of file".to_string());
    }
    Ok(body)
}

fn parse_agent_asm(target: String, lines: &[String], index: &mut usize) -> AsmBlock {
    let mut asm = AsmBlock {
        target,
        inputs: Vec::new(),
        outputs: Vec::new(),
        clobbers: Vec::new(),
        ops: Vec::new(),
    };
    while *index < lines.len() {
        let line = lines[*index].trim();
        if line == "}" {
            *index += 1;
            break;
        }
        if let Some(rest) = line.strip_prefix("IN ") {
            let mut parts = rest.split_whitespace();
            if let (Some(register), Some(value)) = (parts.next(), parts.next()) {
                asm.inputs.push(AsmBinding {
                    register: register.to_string(),
                    value: value.to_string(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("OUT ") {
            let mut parts = rest.split_whitespace();
            if let (Some(register), Some(value)) = (parts.next(), parts.next()) {
                asm.outputs.push(AsmBinding {
                    register: register.to_string(),
                    value: value.to_string(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("CLOBBER ") {
            asm.clobbers.push(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("OP ") {
            asm.ops.push(
                rest.split_whitespace()
                    .map(|part| part.to_string())
                    .collect(),
            );
        }
        *index += 1;
    }
    asm
}

fn parse_agent_simple_stmt(line: &str) -> Result<Stmt, String> {
    if let Some(expr) = line.strip_prefix("R ") {
        return Ok(Stmt::Return(Some(parse_expr(expr)?)));
    }
    if line == "R" {
        return Ok(Stmt::Return(None));
    }
    if line == "BR" {
        return Ok(Stmt::Break);
    }
    if line == "CN" {
        return Ok(Stmt::Continue);
    }
    if let Some(expr) = line.strip_prefix("REQ ") {
        return Ok(Stmt::Require(parse_expr(expr)?));
    }
    if let Some(rest) = line.strip_prefix("LET ") {
        let (left, expr) =
            split_assignment(rest).ok_or_else(|| format!("invalid agent let: {line}"))?;
        let (name, ty) = if let Some((name, ty)) = split_once(left, ":") {
            (binding_name(name)?, Some(Type::parse(ty)))
        } else {
            (binding_name(left)?, None)
        };
        return Ok(Stmt::Let {
            name,
            ty,
            expr: parse_expr(expr)?,
        });
    }
    if let Some(rest) = line.strip_prefix("SET ") {
        let (target, op, expr) =
            split_assignment_op(rest).ok_or_else(|| format!("invalid agent set: {line}"))?;
        return assignment(target, op, expr);
    }
    if let Some((target, op, expr)) = split_assignment_op(line) {
        return assignment(target, op, expr);
    }
    Ok(Stmt::Expr(parse_expr(line)?))
}

fn tokenize_expr(source: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch == 'f' && chars.get(index + 1) == Some(&'"') {
            // A format string is one token, `f"..."`.
            let start = index;
            index = match crate::lexer::format_string_end(&chars, start) {
                Ok(end) => end,
                Err(what) => {
                    return Err(format!(
                        "{what}: {}",
                        chars[start..].iter().collect::<String>()
                    ))
                }
            };
            tokens.push(chars[start..index].iter().collect());
            continue;
        }
        // `$a$b` is a tuple binding's own variable, `ast::tuple_binding`, as
        // the intermediate form writes it.
        if ch == '$' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric() || matches!(chars[index], '_' | '$'))
            {
                index += 1;
            }
            tokens.push(chars[start..index].iter().collect());
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = index;
            index += 1;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric() || chars[index] == '_')
            {
                index += 1;
            }
            // Enum variant paths: `Name::Variant` (and `A::B::C`) are one token.
            while index + 2 < chars.len()
                && chars[index] == ':'
                && chars[index + 1] == ':'
                && (chars[index + 2].is_ascii_alphabetic() || chars[index + 2] == '_')
            {
                index += 2;
                while index < chars.len()
                    && (chars[index].is_ascii_alphanumeric() || chars[index] == '_')
                {
                    index += 1;
                }
            }
            tokens.push(chars[start..index].iter().collect());
            continue;
        }
        if ch.is_ascii_digit() {
            let start = index;
            index = crate::lexer::number_end(&chars, index);
            tokens.push(chars[start..index].iter().collect());
            continue;
        }
        if ch == '"' && chars[index..].starts_with(&['"', '"', '"']) {
            return Err(
                "a text block opens with a `\"\"\"` that ends its line, and closes at a line that starts with `\"\"\"`".to_string(),
            );
        }
        if ch == '"' {
            let start = index;
            index += 1;
            let mut escaped = false;
            while index < chars.len() {
                let current = chars[index];
                index += 1;
                if escaped {
                    escaped = false;
                    continue;
                }
                if current == '\\' {
                    escaped = true;
                    continue;
                }
                if current == '"' {
                    break;
                }
            }
            if chars.get(index.saturating_sub(1)) != Some(&'"') {
                return Err(format!(
                    "unterminated string literal in expression '{source}'"
                ));
            }
            tokens.push(chars[start..index].iter().collect());
            continue;
        }
        if index + 1 < chars.len() {
            let two: String = chars[index..=index + 1].iter().collect();
            if matches!(
                two.as_str(),
                "==" | "!=" | "<=" | ">=" | "&&" | "||" | ">>" | "<<" | ".."
            ) {
                tokens.push(two);
                index += 2;
                continue;
            }
        }
        // ':' appears only in closure parameter annotations, `|x: i32| …`,
        // argument labels, `Size(width: 4)`, and map literals, `{k: v}`; '?'
        // only as the postfix `x?`; braces only around a map literal.
        if "()[]{},.+-*/%<>&|^!=:?".contains(ch) {
            tokens.push(ch.to_string());
            index += 1;
            continue;
        }
        return Err(format!(
            "unexpected character '{ch}' in expression '{source}'"
        ));
    }
    Ok(tokens)
}

struct ExprParser {
    tokens: Vec<String>,
    pos: usize,
}

impl ExprParser {
    fn parse_min_prec(&mut self, min_prec: u8) -> Result<Expr, String> {
        let mut left = self.parse_prefix()?;
        while let Some(op) = self.peek().map(|value| value.to_string()) {
            let Some(prec) = binary_precedence(&op) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            self.pos += 1;
            let right = self.parse_min_prec(prec + 1)?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        // `a if cond else b` binds loosest of all, so only a whole expression
        // starts one. Its condition holds any binary expression but no bare
        // conditional; its else side may be another, nesting to the right.
        if min_prec == 0 && self.consume("if") {
            let cond = self.parse_min_prec(1)?;
            if !self.consume("else") {
                return Err(
                    "an `if` expression needs an `else`: `value if condition else other`"
                        .to_string(),
                );
            }
            let else_value = self.parse_min_prec(0)?;
            return Ok(Expr::Conditional {
                cond: Box::new(cond),
                then_value: Box::new(left),
                else_value: Box::new(else_value),
            });
        }
        Ok(left)
    }

    fn parse_prefix(&mut self) -> Result<Expr, String> {
        let token = self
            .next()
            .ok_or_else(|| "expected expression, found end of input".to_string())?
            .to_string();
        let mut expr = if token == "|" || token == "||" {
            // A closure (lang.4): `|x: i32, y: f64| body`, or `|| body` for no
            // parameters (the `||` token is the empty parameter list here).
            // Unambiguous: in prefix position `|` can never be bitwise-or.
            let params = if token == "||" {
                Vec::new()
            } else {
                self.parse_lambda_params()?
            };
            let body = self.parse_min_prec(0)?;
            return Ok(Expr::Lambda {
                params,
                body: Box::new(body),
            });
        } else if token == "-" || token == "!" {
            Expr::Unary {
                op: token,
                expr: Box::new(self.parse_min_prec(PREFIX_OPERAND_PRECEDENCE)?),
            }
        } else if token == "(" {
            let first = self.parse_min_prec(0)?;
            if self.consume(")") {
                first
            } else {
                // A tuple, `(a, b)`: the call that makes one, by its name.
                let mut args = vec![first];
                while !self.consume(")") {
                    self.expect(",")?;
                    if self.peek() != Some(")") {
                        args.push(self.parse_min_prec(0)?);
                    }
                }
                if args.len() == 1 {
                    return Err("a tuple has two parts or more; `(x)` is `x`".to_string());
                }
                Expr::Call {
                    name: crate::ast::TUPLE.to_string(),
                    args,
                    method: false,
                    labels: Vec::new(),
                }
            }
        } else if token == "[" {
            // A list literal. In prefix position `[` cannot be indexing, which
            // only follows an expression. A trailing comma is accepted.
            let mut items = Vec::new();
            while !self.consume("]") {
                items.push(self.parse_min_prec(0)?);
                if !self.consume(",") {
                    self.expect("]")?;
                    break;
                }
            }
            Expr::Array(items)
        } else if token == "{" {
            // A map literal, `{"ada": 36, "bob": 41}`: shorthand for the call
            // `map_of(["ada", "bob"], [36, 41])`, which is its canonical form;
            // the formatter writes the shorthand back. A trailing comma is
            // accepted.
            let mut keys = Vec::new();
            let mut values = Vec::new();
            while !self.consume("}") {
                keys.push(self.parse_min_prec(0)?);
                if !self.consume(":") {
                    return Err(
                        "a map literal pairs each key with its value, `{key: value, ...}`"
                            .to_string(),
                    );
                }
                values.push(self.parse_min_prec(0)?);
                if !self.consume(",") {
                    self.expect("}")?;
                    break;
                }
            }
            Expr::Call {
                name: "map_of".to_string(),
                args: vec![Expr::Array(keys), Expr::Array(values)],
                method: false,
                labels: Vec::new(),
            }
        } else if token == "true" || token == "false" {
            Expr::Bool(token == "true")
        } else if token.starts_with('"') {
            Expr::String(parse_string_token(&token)?)
        } else if token.starts_with("f\"") {
            parse_format_string(&token)?
        } else if token.starts_with(|ch: char| ch.is_ascii_digit()) {
            parse_number(&token)?
        } else if token.starts_with('$') && self.peek() != Some("(") {
            Expr::Var(token)
        } else if is_identifier(&token) || token.starts_with('$') {
            if token.contains("::") && self.consume("[") {
                let (trait_name, name) = token.split_once("::").unwrap();
                Expr::TraitConst {
                    trait_name: trait_name.to_string(),
                    name: name.to_string(),
                    for_type: self.parse_trait_const_type()?,
                }
            } else if token == "None" && self.peek() != Some("(") {
                // A bare `None` is the constructor with nothing to hold; it is
                // the same node as `None()`, so every pass reads it as one.
                Expr::Call {
                    name: token,
                    args: Vec::new(),
                    method: false,
                    labels: Vec::new(),
                }
            } else if self.consume("(") {
                let (args, labels) = self.parse_args()?;
                if is_primitive_name(&token) && args.len() == 1 {
                    if !labels.is_empty() {
                        return Err(format!("a cast takes no argument label: {token}(...)"));
                    }
                    Expr::Cast {
                        ty: Type::parse(&token),
                        expr: Box::new(args.into_iter().next().unwrap()),
                    }
                } else {
                    // Expand a two-letter prelude alias to its canonical
                    // builtin name; the AST always stores the canonical.
                    let name = crate::prelude::alias_to_canonical(&token)
                        .map(str::to_string)
                        .unwrap_or(token);
                    Expr::Call {
                        name,
                        args,
                        method: false,
                        labels,
                    }
                }
            } else {
                Expr::Var(token)
            }
        } else {
            return Err(format!("unexpected token in expression: {token}"));
        };

        loop {
            if self.consume(".") {
                let field = self
                    .next()
                    .ok_or_else(|| "expected field after '.'".to_string())?
                    .to_string();
                if self.consume("(") {
                    // Method form: `xs.push(x)` is the call `push(xs, x)`.
                    if !is_identifier(&field) || field.contains("::") {
                        return Err(format!("invalid method name after '.': {field}"));
                    }
                    let (rest, rest_labels) = self.parse_args()?;
                    // The receiver is never labelled.
                    let labels = if rest_labels.is_empty() {
                        Vec::new()
                    } else {
                        std::iter::once(None).chain(rest_labels).collect()
                    };
                    let mut args = vec![expr];
                    args.extend(rest);
                    let name = crate::prelude::alias_to_canonical(&field)
                        .map(str::to_string)
                        .unwrap_or(field);
                    expr = Expr::Call {
                        name,
                        args,
                        method: true,
                        labels,
                    };
                    continue;
                }
                // `pair.0.1` is read as a number after the first dot.
                for field in field.split('.') {
                    expr = Expr::Field {
                        base: Box::new(expr),
                        field: field.to_string(),
                    };
                }
                continue;
            }
            if self.consume("?") {
                expr = Expr::Try(Box::new(expr));
                continue;
            }
            if self.consume("[") {
                // `from_json[User](text)`: the type is part of which function
                // is called, so it is kept in the call's name.
                if let Expr::Var(name) = &expr {
                    if crate::builtins::TYPED_CALLS.contains(&name.as_str())
                        && self.brackets_then_call()
                    {
                        let ty = self.parse_trait_const_type()?;
                        self.expect("(")?;
                        let (args, labels) = self.parse_args()?;
                        expr = Expr::Call {
                            name: format!("{name}[{}]", ty.to_human()),
                            args,
                            method: false,
                            labels,
                        };
                        continue;
                    }
                }
                // `xs[.. n]` starts at 0 and `xs[n ..]` runs to `xs.len`. The
                // bounds are written out in the program, so the formatter
                // shows them; an open end reads the base twice, so it is only
                // for a base that is a place.
                let first = if self.peek() == Some("..") {
                    Expr::Int(0)
                } else {
                    self.parse_min_prec(0)?
                };
                if self.consume("..") {
                    let end = if self.peek() == Some("]") {
                        if !names_a_place(&expr) {
                            let base = crate::format::format_expr(&expr);
                            return Err(format!(
                                "an open range end is `{base}.len`, which would evaluate `{base}` again; bind it with `let` first, or write the end"
                            ));
                        }
                        Expr::Field {
                            base: Box::new(expr.clone()),
                            field: "len".to_string(),
                        }
                    } else {
                        self.parse_min_prec(0)?
                    };
                    self.expect("]")?;
                    expr = Expr::SliceRange {
                        base: Box::new(expr),
                        start: Box::new(first),
                        end: Box::new(end),
                    };
                    continue;
                }
                self.expect("]")?;
                expr = Expr::Index {
                    base: Box::new(expr),
                    index: Box::new(first),
                };
                continue;
            }
            break;
        }
        Ok(expr)
    }

    fn parse_trait_const_type(&mut self) -> Result<Type, String> {
        let mut tokens = Vec::new();
        let mut depth = 0usize;
        loop {
            let token = self
                .next()
                .ok_or_else(|| "trait constant type selector must close with ']'".to_string())?;
            match token.as_str() {
                "[" => {
                    depth += 1;
                    tokens.push(token);
                }
                "]" if depth == 0 => break,
                "]" => {
                    depth -= 1;
                    tokens.push(token);
                }
                _ => tokens.push(token),
            }
        }
        if tokens.is_empty() {
            return Err("trait constant type selector cannot be empty".to_string());
        }
        Ok(Type::parse(&tokens.join("")))
    }

    /// Parse `name: type, …|` — the parameter list of a closure whose opening
    /// `|` was already consumed. Types may contain commas inside brackets
    /// (e.g. `Fn[i32, i32]`), so the type is read token-wise at bracket depth.
    fn parse_lambda_params(&mut self) -> Result<Vec<Param>, String> {
        let mut params = Vec::new();
        loop {
            let name = self
                .next()
                .ok_or_else(|| "expected closure parameter name".to_string())?
                .to_string();
            if !is_identifier(&name) {
                return Err(format!("invalid closure parameter name: {name}"));
            }
            self.expect(":")?;
            let mut ty_tokens: Vec<String> = Vec::new();
            let mut depth = 0usize;
            loop {
                let Some(token) = self.peek() else {
                    return Err("closure parameter list must close with '|'".to_string());
                };
                match token {
                    "[" | "(" => depth += 1,
                    "]" | ")" => depth = depth.saturating_sub(1),
                    "," | "|" if depth == 0 => break,
                    _ => {}
                }
                ty_tokens.push(token.to_string());
                self.pos += 1;
            }
            if ty_tokens.is_empty() {
                return Err("closure parameter needs a type annotation".to_string());
            }
            params.push(Param::new(name, Type::parse(&ty_tokens.join(" "))));
            if self.consume(",") {
                continue;
            }
            self.expect("|")?;
            break;
        }
        Ok(params)
    }

    /// Whether the `[` just taken closes right before a `(`, as in
    /// `ask[Invoice](...)`. In `ask[i]` the name is a list's.
    fn brackets_then_call(&self) -> bool {
        let mut depth = 1;
        for (at, token) in self.tokens.iter().enumerate().skip(self.pos) {
            match token.as_str() {
                "[" => depth += 1,
                "]" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return self.tokens.get(at + 1).is_some_and(|next| next == "(");
            }
        }
        false
    }

    /// Parse call arguments up to `)`, each optionally labelled `name: value`.
    /// A lone `:` is no operator, so an identifier followed by one can only be
    /// a label. The labels come back empty when none is written.
    fn parse_args(&mut self) -> Result<(Vec<Expr>, Vec<Option<String>>), String> {
        let mut args = Vec::new();
        let mut labels = Vec::new();
        if self.consume(")") {
            return Ok((args, labels));
        }
        loop {
            let label = match (self.peek(), self.tokens.get(self.pos + 1)) {
                (Some(name), Some(colon))
                    if colon == ":" && is_identifier(name) && !name.contains("::") =>
                {
                    let name = name.to_string();
                    self.pos += 2;
                    Some(name)
                }
                _ => None,
            };
            labels.push(label);
            args.push(self.parse_min_prec(0)?);
            if self.consume(")") {
                break;
            }
            self.expect(",")?;
            // A trailing comma, as an argument list written one per line has.
            if self.consume(")") {
                break;
            }
        }
        if labels.iter().all(Option::is_none) {
            labels.clear();
        }
        Ok((args, labels))
    }

    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.pos).map(|token| token.as_str())
    }

    fn next(&mut self) -> Option<String> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn consume(&mut self, expected: &str) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &str) -> Result<(), String> {
        if self.consume(expected) {
            Ok(())
        } else {
            Err(format!(
                "expected token '{expected}', found {:?}",
                self.peek()
            ))
        }
    }
}

fn binary_precedence(op: &str) -> Option<u8> {
    Some(match op {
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
        _ => return None,
    })
}

/// The precedence a prefix operator's operand is parsed at: tighter than
/// every binary operator.
const PREFIX_OPERAND_PRECEDENCE: u8 = 11;

/// A number literal: decimal, or `0x`, `0b`, `0o` with digits in that base;
/// a fraction or an exponent makes it a float; `_` may separate digits.
fn parse_number(token: &str) -> Result<Expr, String> {
    let digits = token.replace('_', "");
    let based = |prefix: &str, radix: u32| {
        digits
            .strip_prefix(prefix)
            .or_else(|| digits.strip_prefix(&prefix.to_ascii_uppercase()))
            .map(|rest| {
                i64::from_str_radix(rest, radix).map_err(|_| {
                    format!("invalid integer literal: {token} (digits of base {radix}, up to i64's range)")
                })
            })
    };
    if let Some(value) = based("0x", 16)
        .or_else(|| based("0b", 2))
        .or_else(|| based("0o", 8))
    {
        return value.map(Expr::Int);
    }
    if digits.contains(['.', 'e', 'E']) {
        return digits
            .parse::<f64>()
            .map(Expr::Float)
            .map_err(|_| format!("invalid float literal: {token}"));
    }
    digits.parse::<i64>().map(Expr::Int).map_err(|_| {
        format!("invalid integer literal: {token} (an integer literal is at most i64's range)")
    })
}

/// Whether reading `expr` twice reads the same thing and does nothing else: a
/// variable, a field, or an element at a literal or a place.
fn names_a_place(expr: &Expr) -> bool {
    match expr {
        Expr::Var(_) => true,
        Expr::Field { base, .. } => names_a_place(base),
        Expr::Index { base, index } => {
            names_a_place(base) && (matches!(**index, Expr::Int(_)) || names_a_place(index))
        }
        _ => false,
    }
}

/// `if let Some(x) = opt:` as the match it is: the pattern's arm, then `_`'s
/// for the `else`, which may be empty. `binding` is `Some(x) = opt`.
fn if_let(binding: &str, then_body: Vec<Stmt>, else_body: Vec<Stmt>) -> Result<Stmt, String> {
    let (pattern, scrutinee) = binding.split_once(" = ").ok_or_else(|| {
        format!("`if let` takes a pattern and a value, `if let Some(x) = value:`, not `{binding}`")
    })?;
    Ok(Stmt::Match {
        scrutinee: parse_expr(scrutinee.trim())?,
        arms: vec![
            match_arm(parse_pattern(pattern.trim())?, then_body),
            MatchArm {
                pattern: Pattern::Wildcard,
                body: else_body,
            },
        ],
        if_let: true,
    })
}

/// The words of an agent line, split at whitespace outside brackets and string
/// literals: `i (a + 1) n` is `i`, `(a + 1)`, and `n`.
fn agent_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = None;
    for (index, ch) in text.char_indices() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if ch.is_whitespace() && depth == 0 {
            if let Some(begin) = start.take() {
                words.push(&text[begin..index]);
            }
            continue;
        }
        start.get_or_insert(index);
        match ch {
            '"' => in_string = true,
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    if let Some(begin) = start {
        words.push(&text[begin..]);
    }
    words
}

/// A range loop's counter type, written after its name: `i: i64` in `.fgx`,
/// `i:i64` in `.fgai`. Only an integer type counts.
fn loop_counter_type(text: &str) -> Result<(&str, Option<Type>), String> {
    let Some((names, ty)) = split_once(text, ":") else {
        return Ok((text, None));
    };
    let ty = Type::parse(ty.trim());
    if !ty.is_integer() {
        return Err(format!(
            "a range loop counts in an integer type, as `for i: i64 in 0 .. n:`, not {}",
            ty.to_human()
        ));
    }
    Ok((names, Some(ty)))
}

/// The names a `for` loop binds: `x`, or `i, x` for a position (or a map's
/// key) and the element. Written `i, x` in `.fgx` and `i,x` in `.fgai`.
fn loop_names(text: &str) -> Result<(Option<String>, String), String> {
    let name = |part: &str| {
        let part = part.trim();
        if part.starts_with('(') {
            return binding_name(part);
        }
        let mut chars = part.chars();
        let starts = chars
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
        if starts && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            Ok(part.to_string())
        } else {
            Err(format!(
                "a for loop binds a name, or two as `for i, x in xs:` or `for key, value in map:`; `{part}` is not a name"
            ))
        }
    };
    match split_top_level(text, ',').as_slice() {
        [_, _, _, ..] => Err(format!(
            "a for loop binds a name, or two as `for i, x in xs:`; to bind the parts of a tuple, `for (a, b) in pairs:`, not `{}`",
            text.trim()
        )),
        [key, var] => {
            let (key, var) = (name(key)?, name(var)?);
            if key.starts_with('$') {
                return Err(format!(
                    "a position or a key is one name, not `{}`",
                    crate::ast::spell_binding(&key)
                ));
            }
            if key == var {
                return Err(format!(
                    "a for loop's two names must differ: `{key}, {var}`"
                ));
            }
            Ok((Some(key), var))
        }
        _ => Ok((None, name(text)?)),
    }
}

/// What a `let`, a loop, or a pattern binds: a name, or a tuple's parts,
/// `(a, b)`, as `ast::tuple_names` describes.
fn binding_name(text: &str) -> Result<String, String> {
    let text = text.trim();
    let named = |name: &str| {
        is_identifier(name)
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    };
    let Some(inner) = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return if named(text) {
            Ok(text.to_string())
        } else {
            Err(format!(
                "`{text}` is not a name, or names in parentheses, `(a, b)`"
            ))
        };
    };
    let names = inner.split(',').map(str::trim).collect::<Vec<_>>();
    if names.len() < 2 || !names.iter().all(|name| named(name)) {
        return Err(format!(
            "a tuple is bound to two names or more, `(a, b)`, with `_` for a part that is not used, not `{text}`"
        ));
    }
    let used = names.iter().filter(|name| **name != "_");
    if let Some(name) = used
        .clone()
        .find(|name| used.clone().filter(|other| other == name).count() > 1)
    {
        return Err(format!("`{text}` binds `{name}` twice"));
    }
    Ok(crate::ast::tuple_binding(&names))
}

/// A statement, and after a `let` that binds a tuple's parts, the parts.
fn push_stmt(body: &mut Vec<Stmt>, stmt: Stmt) {
    let parts = match &stmt {
        Stmt::Let { name, .. } => crate::ast::tuple_part_lets(name),
        _ => Vec::new(),
    };
    body.push(stmt);
    body.extend(parts);
}

/// A block that starts by binding the parts of `binding`, if it has any.
fn with_parts(binding: &str, body: Vec<Stmt>) -> Vec<Stmt> {
    let mut out = crate::ast::tuple_part_lets(binding);
    out.extend(body);
    out
}

fn match_arm(pattern: Pattern, body: Vec<Stmt>) -> MatchArm {
    let body = match &pattern {
        Pattern::Variant {
            binding: Some(name),
            ..
        } => with_parts(name, body),
        _ => body,
    };
    MatchArm { pattern, body }
}

fn is_identifier(token: &str) -> bool {
    token
        .chars()
        .next()
        .map(|ch| ch.is_ascii_alphabetic() || ch == '_')
        .unwrap_or(false)
}

/// Split `f"text {expr} text"` into its texts and values. `{{` and `}}` are
/// literal braces, the escapes of a plain string apply to the text, and each
/// hole holds one expression.
fn parse_format_string(token: &str) -> Result<Expr, String> {
    let inner = token
        .strip_prefix("f\"")
        .and_then(|value| value.strip_suffix('"'))
        .ok_or_else(|| format!("invalid format string: {token}"))?;
    let chars: Vec<char> = inner.chars().collect();
    let mut texts = Vec::new();
    let mut values = Vec::new();
    let mut specs = Vec::new();
    let mut text = String::new();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '\\' => {
                let (ch, next) = read_escape(&chars, index, token)?;
                text.push(ch);
                index = next;
            }
            '{' if chars.get(index + 1) == Some(&'{') => {
                text.push('{');
                index += 2;
            }
            '}' if chars.get(index + 1) == Some(&'}') => {
                text.push('}');
                index += 2;
            }
            '{' => {
                // The hole runs to the `}` that closes it, past any string
                // inside it.
                let start = index + 1;
                let mut end = start;
                let mut in_string = false;
                let mut escaped = false;
                while end < chars.len() {
                    let current = chars[end];
                    if escaped {
                        escaped = false;
                    } else if current == '\\' {
                        escaped = true;
                    } else if in_string {
                        in_string = current != '"';
                    } else if current == '"' {
                        in_string = true;
                    } else if current == '}' {
                        break;
                    }
                    end += 1;
                }
                if end == chars.len() {
                    return Err(format!("unclosed '{{' in format string: {token}"));
                }
                let source = chars[start..end].iter().collect::<String>();
                if source.trim().is_empty() {
                    return Err(format!(
                        "empty '{{}}' in format string; write '{{{{' for a brace: {token}"
                    ));
                }
                // `{price:.2}`: the expression, then its layout after a `:`.
                let (expr, spec) = match crate::format_spec::split_hole(&source) {
                    (expr, Some(spec)) => match crate::format_spec::FormatSpec::parse(spec) {
                        Ok(_) => (expr, spec.to_string()),
                        Err(error) => return Err(format!("in format string {token}: {error}")),
                    },
                    (expr, None) => (expr, String::new()),
                };
                let value = parse_expr(expr)
                    .map_err(|error| format!("in format string {token}: {error}"))?;
                values.push(value);
                specs.push(spec);
                texts.push(std::mem::take(&mut text));
                index = end + 1;
            }
            '}' => {
                return Err(format!(
                    "unmatched '}}' in format string; write '}}}}' for a brace: {token}"
                ))
            }
            other => {
                text.push(other);
                index += 1;
            }
        }
    }
    texts.push(text);
    // A format string without a spec carries no list of empty ones.
    if specs.iter().all(String::is_empty) {
        specs.clear();
    }
    Ok(Expr::FormatString {
        texts,
        values,
        specs,
    })
}

fn parse_string_token(token: &str) -> Result<String, String> {
    let inner = token
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .ok_or_else(|| format!("invalid string literal: {token}"))?;
    let mut out = String::new();
    let chars = inner.chars().collect::<Vec<_>>();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '\\' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        let (ch, next) = read_escape(&chars, index, token)?;
        out.push(ch);
        index = next;
    }
    Ok(out)
}

/// The character an escape at `chars[at]` (a backslash) stands for, and where
/// the text goes on. The escapes are `\"`, `\\`, `\n`, `\r`, `\t`, `\0`, and
/// `\u{…}` with one to six hex digits naming a Unicode scalar value.
fn read_escape(chars: &[char], at: usize, token: &str) -> Result<(char, usize), String> {
    let escaped = chars
        .get(at + 1)
        .ok_or_else(|| format!("invalid string escape in literal: {token}"))?;
    let simple = match escaped {
        '"' => Some('"'),
        '\\' => Some('\\'),
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        '0' => Some('\0'),
        _ => None,
    };
    if let Some(ch) = simple {
        return Ok((ch, at + 2));
    }
    if *escaped == 'u' && chars.get(at + 2) == Some(&'{') {
        let close = (at + 3..chars.len()).find(|index| chars[*index] == '}');
        let hex = close.map(|close| chars[at + 3..close].iter().collect::<String>());
        let value = hex
            .as_deref()
            .filter(|hex| (1..=6).contains(&hex.len()))
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .and_then(char::from_u32);
        return match (value, close) {
            (Some(ch), Some(close)) => Ok((ch, close + 1)),
            _ => Err(format!(
                "invalid unicode escape in {token}: write \\u{{…}} with one to six hex digits naming a Unicode scalar value"
            )),
        };
    }
    Err(format!(
        "unsupported string escape '\\{escaped}' in {token}; the escapes are \\\" \\\\ \\n \\r \\t \\0 and \\u{{…}}"
    ))
}

/// Split a loop source at a `..` outside brackets, parentheses, and strings:
/// `0 .. n` is a range, while `xs[1 .. 3]` and `["a..b"]` are collections.
fn split_top_level_range(value: &str) -> Option<(&str, &str)> {
    let bytes = value.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'.' if depth == 0 && bytes.get(index + 1) == Some(&b'.') => {
                return Some((&value[..index], &value[index + 2..]));
            }
            _ => {}
        }
    }
    None
}

fn split_once<'a>(value: &'a str, needle: &str) -> Option<(&'a str, &'a str)> {
    let index = value.find(needle)?;
    Some((&value[..index], &value[index + needle.len()..]))
}

fn split_expect_eq(value: &str) -> Result<(&str, &str), String> {
    let mut bracket = 0i32;
    let mut paren = 0i32;
    let mut last_space = None;
    for (idx, ch) in value.char_indices() {
        match ch {
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '(' => paren += 1,
            ')' => paren -= 1,
            ' ' if bracket == 0 && paren == 0 => last_space = Some(idx),
            _ => {}
        }
    }
    let Some(idx) = last_space else {
        return Err(format!(
            "EXPECT EQ needs left and right expressions: {value}"
        ));
    };
    let left = value[..idx].trim();
    let right = value[idx + 1..].trim();
    if left.is_empty() || right.is_empty() {
        return Err(format!(
            "EXPECT EQ needs left and right expressions: {value}"
        ));
    }
    Ok((left, right))
}

/// The operators a compound assignment may use, longest first: `x += 1`.
const COMPOUND_OPERATORS: [&str; 10] = ["<<", ">>", "+", "-", "*", "/", "%", "&", "|", "^"];

/// Split a statement at its assignment: the target, the operator of a
/// compound assignment (`+` in `x += 1`), and the value. The `=` is the first
/// one outside parentheses, brackets, and strings that is not part of `==`,
/// `!=`, `<=`, or `>=`.
fn split_assignment_op(value: &str) -> Option<(&str, Option<&'static str>, &str)> {
    let bytes = value.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'=' if depth == 0 => {
                if bytes.get(index + 1) == Some(&b'=') {
                    continue;
                }
                let before = &value[..index];
                if before.ends_with('=') || before.ends_with('!') {
                    continue;
                }
                let rest = value[index + 1..].trim();
                if let Some(op) = COMPOUND_OPERATORS.iter().find(|op| before.ends_with(**op)) {
                    return Some((before[..before.len() - op.len()].trim(), Some(op), rest));
                }
                // `<=` and `>=` compare; `<<=` and `>>=` were taken above.
                if before.ends_with('<') || before.ends_with('>') {
                    continue;
                }
                return Some((before.trim(), None, rest));
            }
            _ => {}
        }
    }
    None
}

/// Split `left = right` at a plain assignment, as a `let` has.
fn split_assignment(value: &str) -> Option<(&str, &str)> {
    match split_assignment_op(value)? {
        (target, None, expr) => Some((target, expr)),
        (_, Some(_), _) => None,
    }
}

/// An assignment statement from its parts. A compound assignment's value is
/// the whole `target op value`, so every pass reads it as that; see
/// `Stmt::Assign`.
fn assignment(target: &str, op: Option<&str>, expr: &str) -> Result<Stmt, String> {
    let target = parse_expr(target)?;
    let expr = parse_expr(expr)?;
    Ok(match op {
        None => Stmt::Assign {
            target,
            expr,
            compound: false,
        },
        Some(op) => Stmt::Assign {
            target: target.clone(),
            expr: Expr::Binary {
                op: op.to_string(),
                left: Box::new(target),
                right: Box::new(expr),
            },
            compound: true,
        },
    })
}

pub fn split_top_level(value: &str, delimiter: char) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for (index, ch) in value.char_indices() {
        match ch {
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            _ if ch == delimiter && paren == 0 && bracket == 0 => {
                result.push(&value[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    result.push(&value[start..]);
    result
}
