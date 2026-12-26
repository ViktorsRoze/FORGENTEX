//! `ask[T](prompt)`: an AI's answer as one of the program's own types.
//!
//! The type says what is wanted, so the prompt need not: it is spelled out
//! for the AI from the program's declarations, and the answer is read by the
//! rules of `from_json`. An answer that does not fit goes back once with why.
//! See `ai.rs` for who is asked and what a run may spend.

use super::decode::{read_json, Decoder};
use super::*;

impl Interpreter<'_> {
    /// `ask[T](prompt)`, and `ask_all[T](prompts)` which asks several things
    /// at once and gives their answers in order.
    pub(in crate::interp) fn ask(
        &self,
        ty: &Type,
        prompts: &[String],
    ) -> Result<Vec<Value>, String> {
        let refused = |why: crate::ai::Refused| trap(why.code, why.message);
        let session = crate::ai::session().ok_or_else(|| refused(crate::ai::not_allowed()))?;
        let answers = session
            .ask_all(
                &ty.to_human(),
                prompts,
                &expected(self.program, ty),
                &|answer| read_answer(self.program, ty, answer).map(|_| ()),
            )
            .map_err(refused)?;
        Ok(answers
            .into_iter()
            .map(|answer| {
                world_result(answer.and_then(|text| read_answer(self.program, ty, &text)))
            })
            .collect())
    }
}

fn is_text(ty: &Type) -> bool {
    matches!(ty, Type::Primitive(name) if name == "str")
}

/// The value an answer holds. Text is taken as it is; anything else is JSON.
fn read_answer(program: &Program, ty: &Type, answer: &str) -> Result<Value, String> {
    if is_text(ty) {
        return Ok(Value::String(answer.trim().into()));
    }
    let value = read_json(crate::ai::json_in(answer))?;
    Decoder { program }.decode(&value, ty, "")
}

/// What is added to a prompt to say which JSON to answer with.
fn expected(program: &Program, ty: &Type) -> String {
    if is_text(ty) {
        return String::new();
    }
    format!(
        "\n\nAnswer with one JSON value and nothing else: no words around it and no code fence. Its form:\n\n{}",
        outline(program, ty, 0, &mut Vec::new())
    )
}

/// A type's JSON, spelled out: `{"name": text, "age": whole number}`.
fn outline(program: &Program, ty: &Type, level: usize, inside: &mut Vec<String>) -> String {
    let mut part = |ty: &Type, level: usize| outline(program, ty, level, inside);
    match ty {
        Type::Bool => "true or false".to_string(),
        Type::Void => "null".to_string(),
        Type::Primitive(name) if name == "str" => "text".to_string(),
        Type::Primitive(name) if matches!(name.as_str(), "f32" | "f64") => "number".to_string(),
        Type::Primitive(name) => match integer_range(name) {
            Some((low, high)) if high < i128::from(i32::MAX) => {
                format!("whole number from {low} to {high}")
            }
            Some((0, _)) => "whole number from 0".to_string(),
            _ => "whole number".to_string(),
        },
        Type::Array { elem, len } => format!("[{}, ...] with {len} items", part(elem, level)),
        Type::Generic { name, args } => match (name.as_str(), args.as_slice()) {
            ("Vec", [item]) => format!("[{}, ...]", part(item, level)),
            ("Option", [item]) => format!("{} or null", part(item, level)),
            ("Map", [_, item]) => format!("{{\"any key\": {}, ...}}", part(item, level)),
            ("Result", [good, bad]) => {
                let (good, bad) = (part(good, level), part(bad, level));
                format!("{{\"ok\": {good}}} or {{\"err\": {bad}}}")
            }
            (crate::ast::TUPLE, parts) => {
                let parts = parts.iter().map(|ty| part(ty, level)).collect::<Vec<_>>();
                format!("[{}]", parts.join(", "))
            }
            _ => declared(program, ty, level, inside),
        },
        _ => declared(program, ty, level, inside),
    }
}

/// A struct or an enum, by its declaration.
fn declared(program: &Program, ty: &Type, level: usize, inside: &mut Vec<String>) -> String {
    let name = ty.to_human();
    if inside.contains(&name) {
        return format!("another {name}, of the form above");
    }
    inside.push(name.clone());
    let said = if let Some(decl) = program.struct_of(ty) {
        let pad = "  ".repeat(level + 1);
        let fields = decl.fields.iter().map(|field| {
            let form = outline(program, &field.ty, level + 1, inside);
            format!("{pad}\"{}\": {form}", field.name)
        });
        let fields = fields.collect::<Vec<_>>().join(",\n");
        format!("{{\n{fields}\n{}}}", "  ".repeat(level))
    } else if let Some(decl) = program.enums().find(|decl| decl.name == name) {
        let choices = decl.variants.iter().map(|variant| match &variant.payload {
            None => format!("\"{}\"", variant.name),
            Some(ty) => {
                let held = outline(program, ty, level, inside);
                format!("{{\"{}\": {held}}}", variant.name)
            }
        });
        choices.collect::<Vec<_>>().join(" or ")
    } else {
        name
    };
    inside.pop();
    said
}
