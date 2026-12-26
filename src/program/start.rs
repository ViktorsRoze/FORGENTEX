//! `main` of the C program: the command line read into `main`'s parameters,
//! and what `main` gives as the exit status, by `fgx run`'s rules.

use super::*;

impl<'p> Builder<'p> {
    pub(super) fn start(&mut self, main: &'p FunctionDecl) -> Made<String> {
        if !main.type_params.is_empty() {
            return Err("a `main` with type parameters".to_string());
        }
        let called = self.instance(main, Vec::new())?;
        let mut out = String::from(
            "int main(int argc, char **argv) {\n    size_t count;\n    fgx_begin();\n    FGX_UNUSED fgx_str *given = fgx_arguments(argc, argv, &count);\n",
        );
        let words = list_of(text());
        let mut passed = Vec::new();
        if matches!(main.params.as_slice(), [param] if param.ty == words) {
            let tag = self.shapes.tag(&words)?;
            out.push_str(&format!("    {tag} words = NULL;\n    for (size_t at = 0; at < count; at++) push_{tag}(&words, given[at]);\n    fgx_free(given);\n"));
            passed.push("words".to_string());
        } else {
            let expected = match main.params.as_slice() {
                [] => "no arguments".to_string(),
                params => {
                    let named = params
                        .iter()
                        .map(|param| format!("{}: {}", param.name, param.human_type()));
                    let named = named.collect::<Vec<_>>().join(", ");
                    format!("{} argument(s) ({named})", params.len())
                }
            };
            out.push_str(&format!(
                "    if (count != {}) {{ fprintf(stderr, \"main takes %s, but %zu were given\\n\", {}, count); return 1; }}\n",
                main.params.len(),
                c_string(&expected)
            ));
            for (index, param) in main.params.iter().enumerate() {
                let ty = plain(&param.ty);
                let c = match &ty {
                    Type::Bool | Type::Primitive(_) => self.shapes.c(&ty)?,
                    ty => return Err(format!("a `main` that takes a {}", ty.to_human())),
                };
                let reader = match &ty {
                    Type::Bool => "fgx_argument_bool",
                    ty if is_text(ty) => "",
                    ty if ty.is_float() => "fgx_argument_float",
                    _ => "fgx_argument_int",
                };
                // The start of both messages about it.
                let about = c_string(&format!(
                    "argument {} '{}' expected {}",
                    index + 1,
                    param.name,
                    param.human_type()
                ));
                let value = match reader {
                    "" => format!("given[{index}]"),
                    "fgx_argument_int" => {
                        let (low, high) = range_of(&ty);
                        format!("({c}){reader}(given[{index}], {about}, {low}, {high})")
                    }
                    _ => format!("{reader}(given[{index}], {about})"),
                };
                // Read into its own variable, so that they are checked in order.
                out.push_str(&format!("    {c} a{index} = {value};\n"));
                passed.push(format!("a{index}"));
            }
            for (index, param) in main.params.iter().enumerate() {
                if !is_text(&plain(&param.ty)) {
                    out.push_str(&format!("    drop_str(given[{index}]);\n"));
                }
            }
            out.push_str("    fgx_free(given);\n");
        }
        let call = format!("{called}({})", passed.join(", "));
        let ret = plain(&main.ret);
        let status = |ty: &Type| *ty == Type::Void || ty.is_integer();
        match &ret {
            Type::Void => out.push_str(&format!("    {call};\n    return 0;\n")),
            ty if ty.is_integer() => {
                out.push_str(&format!("    return fgx_exit_status({call});\n"));
            }
            Type::Generic { name, args } if name == "Result" && args.first().is_some_and(status) => {
                let c = self.shapes.c(&ret)?;
                let say = self.shapes.op(Op::Say, &args[1])?;
                out.push_str(&format!("    {c} result = {call};\n"));
                out.push_str("    if (result.tag) {\n        fgx_buffer why = {0};\n");
                out.push_str(&match is_text(&args[1]) {
                    true => "        fgx_put_text(&why, result.u.at1);\n".to_string(),
                    false => format!("        {say}(&why, result.u.at1);\n"),
                });
                let drop = match self.shapes.is_counted(&ret)? {
                    true => format!("        drop_{}(result);\n", self.shapes.tag(&ret)?),
                    false => String::new(),
                };
                out.push_str("        fgx_str said = fgx_finish(&why);\n        fgx_say(FGX_TEXT(\"error: \"), false, true);\n        fgx_say(said, true, true);\n        drop_str(said);\n");
                out.push_str(&drop);
                out.push_str("        return 1;\n    }\n");
                out.push_str(match args[0] {
                    Type::Void => "    return 0;\n",
                    _ => "    return fgx_exit_status(result.u.at0);\n",
                });
            }
            ty => {
                return Err(format!(
                    "a `main` that returns {}; a program's result is nothing, an exit status, or a Result of either",
                    ty.to_human()
                ))
            }
        }
        out.push_str("}\n");
        Ok(out)
    }
}

/// The numbers an argument of this type may be, which for `u64` end where the
/// interpreter's do.
fn range_of(ty: &Type) -> (String, String) {
    let name = match ty {
        Type::Primitive(name) => name.as_str(),
        _ => "i64",
    };
    let (low, high) = crate::interp::integer_range(name).unwrap_or((0, 0));
    let high = high.min(i128::from(i64::MAX));
    (c_integer(low as i64), c_integer(high as i64))
}
