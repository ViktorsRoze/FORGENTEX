//! The C types of a program: one for each type its values have, and what is
//! done with any value of it.
//!
//! Text, lists, maps, and closures are counted: a copy adds an owner, the last
//! owner frees, and a change first makes sure there is no other. Structs,
//! tuples, enums, `Option`, and `Result` are plain C values that hold those. A
//! type that would hold itself, a tree's node, is held behind a counted
//! pointer where it does.
//!
//! Each counted type `X` has `keep_X`, which adds an owner and gives the value
//! back, and `drop_X`, which takes one away. The rest, `eq_X`, `json_X`, and so
//! on, is made for the types a program uses it on.

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{struct_of, Program, Type, TUPLE};

/// What can be done with a type's values, made when a program needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Op {
    /// `eq_X(a, b)`: whether they are equal.
    Eq,
    /// `order_X(a, b)`: -1, 0, or 1.
    Order,
    /// `hash_X(v)`, the same for equal values.
    Hash,
    /// `json_X(out, v)`: the value as JSON.
    Json,
    /// `say_X(out, v)`: the value as an error message shows it.
    Say,
    /// `read_X(json, &v, way, &why)`: the value a JSON one is, into zeroed
    /// memory, or false and why it is none.
    Read,
    /// `sort_X(&list)`: a list from smallest to largest.
    Sort,
    /// `sort_by_X(&list, before)`.
    SortBy,
}

#[derive(Clone, Debug)]
pub enum Kind {
    List(Type),
    Map(Type, Type),
    /// A struct or a tuple: each field's C name, its own name, and its type.
    Record(Vec<(String, String, Type)>),
    /// An enum, an `Option`, or a `Result`.
    Union(Vec<Variant>),
    Function(Vec<Type>, Type),
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub name: String,
    pub held: Option<Type>,
    /// It holds a value of the type it is in, by a counted pointer.
    pub boxed: bool,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub ty: Type,
    pub name: String,
    pub kind: Kind,
}

pub struct Shapes<'p> {
    program: &'p Program,
    by_type: BTreeMap<String, usize>,
    all: Vec<Shape>,
    names: BTreeSet<String>,
    ops: BTreeSet<(Op, String)>,
    made: BTreeSet<(Op, String)>,
}

fn generic(name: &str, args: Vec<Type>) -> Type {
    Type::Generic {
        name: name.to_string(),
        args,
    }
}

pub fn list_of(item: Type) -> Type {
    generic("Vec", vec![item])
}

pub fn option_of(item: Type) -> Type {
    generic("Option", vec![item])
}

pub fn number(name: &str) -> Type {
    Type::Primitive(name.to_string())
}

pub fn text() -> Type {
    number("str")
}

pub fn is_text(ty: &Type) -> bool {
    matches!(ty, Type::Primitive(name) if name == "str")
}

/// A type as a built program has it: every list is one kind of list, and every
/// float is a double, which is what the interpreter computes with.
pub fn plain(ty: &Type) -> Type {
    match ty {
        Type::Primitive(name) if name == "f32" => number("f64"),
        Type::Array { elem, .. } | Type::Slice { elem, .. } => list_of(plain(elem)),
        // What a function may do is checked before anything is built.
        Type::Generic { .. } if ty.function_parts().is_some() => {
            let (params, ret, _) = ty.function_parts().expect("just seen");
            Type::function_type(params.iter().map(plain).collect(), plain(ret), &[])
        }
        Type::Generic { name, args } => generic(name, args.iter().map(plain).collect()),
        _ => ty.clone(),
    }
}

/// The C type of a number, a bool, or nothing.
fn scalar(ty: &Type) -> Option<&'static str> {
    Some(match ty {
        Type::Bool => "bool",
        Type::Void => "fgx_void",
        Type::Primitive(name) => match name.as_str() {
            "i8" => "int8_t",
            "i16" => "int16_t",
            "i32" => "int32_t",
            "i64" | "isize" => "int64_t",
            "u8" => "uint8_t",
            "u16" => "uint16_t",
            "u32" => "uint32_t",
            "u64" | "usize" => "uint64_t",
            "f64" => "double",
            _ => return None,
        },
        _ => return None,
    })
}

/// Fill in a template's `@NAME@`s.
fn fill(template: &str, with: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (name, value) in with {
        out = out.replace(&format!("@{name}@"), value);
    }
    out
}

const LIST: &str = r#"
FGX void drop_@L@(@L@ list) {
    if (!list || --list->owners) return;
    for (size_t at = 0; at < list->len; at++) { @DROP@(list->at[at]); }
    fgx_free(list);
}
FGX @L@ new_@L@(size_t room) {
    if (!room) return NULL;
    @L@ list = fgx_take(sizeof *list + room * sizeof(@T@));
    list->owners = 1;
    list->len = 0;
    list->room = room;
    return list;
}
/* This list with no other owner, and room for `room`. */
FGX void own_@L@(@L@ *list, size_t room) {
    @L@ old = *list, fresh;
    if (old && old->owners == 1) {
        if (old->room >= room) return;
        size_t more = old->room * 2 > room ? old->room * 2 : room;
        *list = old = fgx_grow(old, sizeof *old + more * sizeof(@T@));
        old->room = more;
        return;
    }
    size_t len = old ? old->len : 0;
    fresh = new_@L@(room > len ? (room < 4 ? 4 : room) : len);
    if (!fresh) return;
    for (size_t at = 0; at < len; at++) fresh->at[at] = @KEEP@(old->at[at]);
    fresh->len = len;
    if (old) old->owners--;
    *list = fresh;
}
FGX_FAST void push_@L@(@L@ *list, @T@ item) {
    size_t len = *list ? (*list)->len : 0;
    if (!*list || (*list)->owners != 1 || (*list)->room == len) own_@L@(list, len + 1);
    (*list)->at[len] = item;
    (*list)->len = len + 1;
}
/* The last element, of a list that has one. */
FGX @T@ pop_@L@(@L@ *list) {
    own_@L@(list, (*list)->len);
    return (*list)->at[--(*list)->len];
}
FGX_FAST uint64_t len_@L@(@L@ list) { return list ? list->len : 0; }
FGX_FAST @T@ *at_@L@(@L@ list, uint64_t index) {
    if (FGX_RARE(!list || index >= list->len))
        fgx_trap("index_out_of_bounds", "index %" PRIu64 " out of bounds for length %" PRIu64, index, len_@L@(list));
    return &list->at[index];
}
/* An element, to be changed where it is. */
FGX_FAST @T@ *change_@L@(@L@ *list, uint64_t index, const char *place) {
    if (FGX_RARE(!*list || index >= (*list)->len))
        fgx_trap("index_out_of_bounds", "index %" PRIu64 " out of bounds for '%s' length %" PRIu64, index, place, len_@L@(*list));
    if (FGX_RARE((*list)->owners != 1)) own_@L@(list, (*list)->len);
    return &(*list)->at[index];
}
FGX @L@ part_@L@(@L@ list, uint64_t start, uint64_t end) {
    if (start > end || end > len_@L@(list))
        fgx_trap("slice_range_out_of_bounds", "slice range %" PRIu64 "..%" PRIu64 " is invalid for length %" PRIu64, start, end, len_@L@(list));
    @L@ part = new_@L@(end - start);
    for (uint64_t at = start; at < end; at++) part->at[part->len++] = @KEEP@(list->at[at]);
    return part;
}
FGX void extend_@L@(@L@ *list, @L@ more) {
    size_t len = len_@L@(*list), extra = len_@L@(more);
    if (!extra) return;
    /* `more` may be this very list. */
    keep_@L@(more);
    own_@L@(list, len + extra);
    for (size_t at = 0; at < extra; at++) (*list)->at[len + at] = @KEEP@(more->at[at]);
    (*list)->len = len + extra;
    drop_@L@(more);
}
FGX void reverse_@L@(@L@ *list) {
    size_t len = len_@L@(*list);
    if (len < 2) return;
    own_@L@(list, len);
    for (size_t low = 0, high = len - 1; low < high; low++, high--) {
        @T@ held = (*list)->at[low];
        (*list)->at[low] = (*list)->at[high];
        (*list)->at[high] = held;
    }
}
FGX void swap_@L@(@L@ *list, uint64_t a, uint64_t b, const char *place) {
    uint64_t len = len_@L@(*list);
    if (a >= len || b >= len)
        fgx_trap("index_out_of_bounds", "index %" PRIu64 " out of bounds for '%s' length %" PRIu64, a > b ? a : b, place, len);
    own_@L@(list, len);
    @T@ held = (*list)->at[a];
    (*list)->at[a] = (*list)->at[b];
    (*list)->at[b] = held;
}
FGX void insert_@L@(@L@ *list, uint64_t index, @T@ item, const char *place) {
    size_t len = len_@L@(*list);
    if (index > len) fgx_trap("index_out_of_bounds", "index %" PRIu64 " out of bounds for '%s' length %zu", index, place, len);
    own_@L@(list, len + 1);
    memmove(&(*list)->at[index + 1], &(*list)->at[index], (len - index) * sizeof(@T@));
    (*list)->at[index] = item;
    (*list)->len = len + 1;
}
FGX @T@ remove_@L@(@L@ *list, uint64_t index, const char *place) {
    @T@ item = *change_@L@(list, index, place);
    memmove(&(*list)->at[index], &(*list)->at[index + 1], ((*list)->len - index - 1) * sizeof(@T@));
    (*list)->len--;
    return item;
}
"#;

/// A stable merge sort. It splits and compares in the interpreter's order, so
/// a comparison that prints or stops does so at the same point.
const SORT: &str = r#"
FGX void merge_@N@(@T@ *items, @T@ *spare, size_t len@MORE@) {
    if (len < 2) return;
    size_t middle = len / 2, left = 0, right = middle, out = 0;
    merge_@N@(items, spare, middle@PASS@);
    merge_@N@(items + middle, spare, len - middle@PASS@);
    while (left < middle && right < len) spare[out++] = @BEFORE@ ? items[right++] : items[left++];
    while (left < middle) spare[out++] = items[left++];
    while (right < len) spare[out++] = items[right++];
    memcpy(items, spare, len * sizeof(@T@));
}
FGX void @N@(@L@ *list@MORE@) {
    size_t len = len_@L@(*list);
    if (len < 2) return;
    own_@L@(list, len);
    @T@ *spare = fgx_take(len * sizeof(@T@));
    merge_@N@((*list)->at, spare, len@PASS@);
    fgx_free(spare);
}
"#;

const MAP: &str = r#"
FGX void drop_@M@(@M@ map) {
    if (!map || --map->owners) return;
    for (size_t at = 0; at < map->len; at++) { @DROPK@(map->at[at].key); @DROPV@(map->at[at].value); }
    fgx_free(map->at);
    fgx_free(map->index);
    fgx_free(map);
}
FGX_FAST uint64_t len_@M@(@M@ map) { return map ? map->len : 0; }
FGX size_t find_@M@(@M@ map, @K@ key, uint64_t hash) {
    if (!map) return SIZE_MAX;
    if (!map->slots) {
        for (size_t at = 0; at < map->len; at++)
            if (map->at[at].hash == hash && @EQK@(map->at[at].key, key)) return at;
        return SIZE_MAX;
    }
    for (size_t slot = hash & (map->slots - 1); map->index[slot]; slot = (slot + 1) & (map->slots - 1)) {
        size_t at = map->index[slot] - 1;
        if (map->at[at].hash == hash && @EQK@(map->at[at].key, key)) return at;
    }
    return SIZE_MAX;
}
FGX void index_@M@(@M@ map) {
    if (map->len <= 8) { map->slots = 0; return; }
    if (map->slots < map->len * 2) {
        size_t slots = 32;
        while (slots < map->len * 4) slots *= 2;
        map->slots = slots;
        map->index = fgx_grow(map->index, slots * sizeof(uint32_t));
    }
    memset(map->index, 0, map->slots * sizeof(uint32_t));
    for (size_t at = 0; at < map->len; at++) {
        size_t slot = map->at[at].hash & (map->slots - 1);
        while (map->index[slot]) slot = (slot + 1) & (map->slots - 1);
        map->index[slot] = (uint32_t)at + 1;
    }
}
FGX void own_@M@(@M@ *map) {
    @M@ old = *map;
    if (old && old->owners == 1) return;
    @M@ fresh = fgx_take(sizeof *fresh);
    memset(fresh, 0, sizeof *fresh);
    fresh->owners = 1;
    if (old && old->len) {
        fresh->room = fresh->len = old->len;
        fresh->at = fgx_take(old->len * sizeof(@M@_entry));
        for (size_t at = 0; at < old->len; at++)
            fresh->at[at] = (@M@_entry){@KEEPK@(old->at[at].key), @KEEPV@(old->at[at].value), old->at[at].hash};
        index_@M@(fresh);
    }
    if (old) old->owners--;
    *map = fresh;
}
FGX void set_@M@(@M@ *map, @K@ key, @V@ value) {
    own_@M@(map);
    @M@ own = *map;
    uint64_t hash = @HASHK@(key);
    size_t at = find_@M@(own, key, hash);
    if (at != SIZE_MAX) {
        @DROPK@(key);
        @DROPV@(own->at[at].value);
        own->at[at].value = value;
        return;
    }
    if (own->len == own->room) {
        own->room = own->room ? own->room * 2 : 4;
        own->at = fgx_grow(own->at, own->room * sizeof(@M@_entry));
    }
    own->at[own->len++] = (@M@_entry){key, value, hash};
    if (!own->slots || own->len * 2 > own->slots) { index_@M@(own); return; }
    size_t slot = hash & (own->slots - 1);
    while (own->index[slot]) slot = (slot + 1) & (own->slots - 1);
    own->index[slot] = (uint32_t)own->len;
}
/* Take a key out, and give its value; there must be one. */
FGX @V@ remove_@M@(@M@ *map, size_t at) {
    own_@M@(map);
    @M@ own = *map;
    @V@ value = own->at[at].value;
    @DROPK@(own->at[at].key);
    memmove(&own->at[at], &own->at[at + 1], (own->len - at - 1) * sizeof(@M@_entry));
    own->len--;
    index_@M@(own);
    return value;
}
"#;

impl<'p> Shapes<'p> {
    pub fn new(program: &'p Program) -> Self {
        Self {
            program,
            by_type: BTreeMap::new(),
            all: Vec::new(),
            names: BTreeSet::new(),
            ops: BTreeSet::new(),
            made: BTreeSet::new(),
        }
    }

    /// The C type of a type.
    pub fn c(&mut self, ty: &Type) -> Result<String, String> {
        let ty = plain(ty);
        if let Some(name) = scalar(&ty) {
            return Ok(name.to_string());
        }
        if is_text(&ty) {
            return Ok("fgx_str".to_string());
        }
        Ok(self.shape(&ty)?.name)
    }

    /// A type's part in the names of what is done with it: `eq_i64`.
    pub fn tag(&mut self, ty: &Type) -> Result<String, String> {
        Ok(match plain(ty) {
            Type::Bool => "bool".to_string(),
            Type::Void => "void".to_string(),
            Type::Primitive(name) => name,
            ty => self.shape(&ty)?.name,
        })
    }

    pub fn shape(&mut self, ty: &Type) -> Result<Shape, String> {
        let ty = plain(ty);
        let key = ty.to_agent();
        if let Some(at) = self.by_type.get(&key) {
            return Ok(self.all[*at].clone());
        }
        let kind = self.kind(&ty)?;
        let mut name = String::new();
        for ch in key.chars() {
            if ch.is_ascii_alphanumeric() {
                name.push(ch);
            } else if !name.is_empty() && !name.ends_with('_') {
                name.push('_');
            }
        }
        let base = match &ty {
            Type::Generic { name: own, .. } if own == TUPLE => format!("Tuple_{name}"),
            _ => name,
        };
        let base = base.trim_end_matches('_').to_string();
        // Two types may read alike once spelled as a name.
        let name = std::iter::once(format!("T_{base}"))
            .chain((2..).map(|number| format!("T_{base}_{number}")))
            .find(|name| !self.names.contains(name))
            .expect("the numbers do not end");
        self.names.insert(name.clone());
        let shape = Shape {
            ty,
            name,
            kind: kind.clone(),
        };
        self.by_type.insert(key, self.all.len());
        self.all.push(shape.clone());
        // What it holds is declared too.
        for held in held_types(&kind) {
            self.c(&held)?;
        }
        Ok(shape)
    }

    fn kind(&self, ty: &Type) -> Result<Kind, String> {
        if let Some((params, ret, _)) = ty.function_parts() {
            return Ok(Kind::Function(params.to_vec(), ret.clone()));
        }
        let variant = |name: &str, held: Option<Type>| Variant {
            name: name.to_string(),
            boxed: held.as_ref().is_some_and(|held| self.reaches(held, ty)),
            held,
        };
        match ty {
            Type::Generic { name, args } => match (name.as_str(), args.as_slice()) {
                ("Vec", [item]) => return Ok(Kind::List(item.clone())),
                ("Map", [key, value]) => return Ok(Kind::Map(key.clone(), value.clone())),
                ("Option", [item]) => {
                    return Ok(Kind::Union(vec![
                        variant("None", None),
                        variant("Some", Some(item.clone())),
                    ]))
                }
                ("Result", [good, bad]) => {
                    return Ok(Kind::Union(vec![
                        variant("Ok", Some(good.clone())),
                        variant("Err", Some(bad.clone())),
                    ]))
                }
                _ => {}
            },
            Type::Named(name) => {
                if let Some(decl) = self.program.enums().find(|decl| decl.name == *name) {
                    let variants = decl.variants.iter();
                    return Ok(Kind::Union(
                        variants
                            .map(|v| variant(&v.name, v.payload.as_ref().map(plain)))
                            .collect(),
                    ));
                }
            }
            _ => {}
        }
        let find = |name: &str| self.program.structs().find(|decl| decl.name == name);
        let Some(decl) = struct_of(ty, find) else {
            return Err(format!("the type {}", ty.to_human()));
        };
        let fields = decl.fields.iter().map(|field| {
            let own = field.name.clone();
            (format!("m_{own}"), own, plain(&field.ty))
        });
        Ok(Kind::Record(fields.collect()))
    }

    /// Whether a value of `from` holds one of `to` in itself, not behind a
    /// list, a map, or a closure.
    fn reaches(&self, from: &Type, to: &Type) -> bool {
        fn go(shapes: &Shapes, from: &Type, to: &Type, seen: &mut BTreeSet<String>) -> bool {
            if from == to {
                return true;
            }
            if !seen.insert(from.to_agent()) {
                return false;
            }
            let held: Vec<Type> = match from {
                Type::Generic { name, args } if name == "Option" || name == "Result" => {
                    args.clone()
                }
                Type::Generic { name, .. }
                    if matches!(name.as_str(), "Vec" | "Map" | "Fn" | "FnOnce") =>
                {
                    return false
                }
                Type::Named(name) if shapes.program.enums().any(|decl| decl.name == *name) => {
                    let decl = shapes.program.enums().find(|decl| decl.name == *name);
                    let variants = decl.into_iter().flat_map(|decl| &decl.variants);
                    variants
                        .filter_map(|v| v.payload.as_ref().map(plain))
                        .collect()
                }
                _ => {
                    let find = |name: &str| shapes.program.structs().find(|decl| decl.name == name);
                    struct_of(from, find)
                        .map(|decl| decl.fields.iter().map(|field| plain(&field.ty)).collect())
                        .unwrap_or_default()
                }
            };
            held.iter().any(|held| go(shapes, held, to, seen))
        }
        go(self, from, to, &mut BTreeSet::new())
    }

    /// Whether a value of this type owns a share of something counted.
    pub fn is_counted(&mut self, ty: &Type) -> Result<bool, String> {
        let ty = plain(ty);
        if scalar(&ty).is_some() {
            return Ok(false);
        }
        if is_text(&ty) {
            return Ok(true);
        }
        Ok(match self.shape(&ty)?.kind {
            Kind::List(_) | Kind::Map(..) | Kind::Function(..) => true,
            Kind::Record(fields) => {
                let mut any = false;
                for (_, _, ty) in fields {
                    any |= self.is_counted(&ty)?;
                }
                any
            }
            Kind::Union(variants) => {
                let mut any = false;
                for variant in variants {
                    any |= variant.boxed;
                    if let (Some(held), false) = (&variant.held, variant.boxed) {
                        any |= self.is_counted(held)?;
                    }
                }
                any
            }
        })
    }

    /// A value with one more owner.
    pub fn keep(&mut self, ty: &Type, code: &str) -> Result<String, String> {
        Ok(if self.is_counted(ty)? {
            format!("keep_{}({code})", self.tag(ty)?)
        } else {
            code.to_string()
        })
    }

    /// The function that lets go of a value, or one that does nothing.
    fn dropper(&mut self, ty: &Type) -> Result<String, String> {
        Ok(if self.is_counted(ty)? {
            format!("drop_{}", self.tag(ty)?)
        } else {
            "(void)".to_string()
        })
    }

    fn keeper(&mut self, ty: &Type) -> Result<String, String> {
        Ok(if self.is_counted(ty)? {
            format!("keep_{}", self.tag(ty)?)
        } else {
            String::new()
        })
    }

    /// Ask for something to be done with a type, by the name it has.
    pub fn op(&mut self, op: Op, ty: &Type) -> Result<String, String> {
        let ty = plain(ty);
        let tag = self.tag(&ty)?;
        self.ops.insert((op, ty.to_agent()));
        Ok(format!("{}_{tag}", op.prefix()))
    }

    /// Everything declared here: the types, and what is done with them.
    pub fn declarations(&mut self) -> Result<String, String> {
        // Making one thing may ask for more, so the bodies are written first.
        let mut bodies = String::new();
        let mut protos = String::new();
        let mut done = 0;
        loop {
            while done < self.all.len() {
                let shape = self.all[done].clone();
                done += 1;
                self.write_keep_and_drop(&shape, &mut protos, &mut bodies)?;
            }
            let wanted = self.ops.difference(&self.made).next().cloned();
            let Some((op, key)) = wanted else {
                break;
            };
            self.made.insert((op, key.clone()));
            self.write_op(op, &Type::parse(&key), &mut protos, &mut bodies)?;
        }
        let mut out = String::from("typedef uint8_t fgx_void;\n");
        for shape in self.all.clone() {
            let name = &shape.name;
            out.push_str(&match shape.kind {
                Kind::List(_) | Kind::Map(..) => {
                    format!("typedef struct {name}_box {name}_box, *{name};\n")
                }
                _ => format!("typedef struct {name} {name};\n"),
            });
        }
        let mut placed = BTreeSet::new();
        for shape in self.all.clone() {
            self.write_layout(&shape, &mut placed, &mut out)?;
        }
        for shape in self.all.clone() {
            let Kind::Union(variants) = shape.kind else {
                continue;
            };
            for held in variants.iter().filter(|v| v.boxed) {
                let held = held.held.as_ref().expect("a box holds something");
                let (tag, c) = (self.tag(held)?, self.c(held)?);
                if placed.insert(format!("Hold_{tag}")) {
                    out.push_str(&format!(
                        "struct Hold_{tag} {{ int64_t owners; {c} it; }};\nFGX struct Hold_{tag} *hold_{tag}({c} it) {{ struct Hold_{tag} *held = fgx_take(sizeof *held); held->owners = 1; held->it = it; return held; }}\n"
                    ));
                }
            }
        }
        // What a counted pointer points to holds whole values of the above.
        for shape in self.all.clone() {
            let name = &shape.name;
            match &shape.kind {
                Kind::List(item) => {
                    let c = self.c(item)?;
                    out.push_str(&format!(
                        "struct {name}_box {{ int64_t owners; size_t len, room; {c} at[]; }};\n"
                    ));
                }
                // The entries are in the order their keys were first set, and
                // once there are more than a few, `index` has where each is by
                // its key's hash.
                Kind::Map(key, value) => {
                    let (key, value) = (self.c(key)?, self.c(value)?);
                    out.push_str(&format!(
                        "typedef struct {{ {key} key; {value} value; uint64_t hash; }} {name}_entry;\nstruct {name}_box {{ int64_t owners; size_t len, room, slots; {name}_entry *at; uint32_t *index; }};\n"
                    ));
                }
                _ => {}
            }
        }
        out.push_str(&protos);
        out.push_str(&bodies);
        Ok(out)
    }

    /// A struct's or an enum's members, after those of the types it holds.
    fn write_layout(
        &mut self,
        shape: &Shape,
        placed: &mut BTreeSet<String>,
        out: &mut String,
    ) -> Result<(), String> {
        if !placed.insert(shape.name.clone()) {
            return Ok(());
        }
        let mut held = Vec::new();
        match &shape.kind {
            Kind::Record(fields) => held.extend(fields.iter().map(|(_, _, ty)| ty.clone())),
            Kind::Union(variants) => {
                let own = variants.iter().filter(|variant| !variant.boxed);
                held.extend(own.filter_map(|variant| variant.held.clone()));
            }
            _ => {}
        }
        for ty in held {
            if scalar(&ty).is_none() && !is_text(&ty) {
                let inner = self.shape(&ty)?;
                self.write_layout(&inner, placed, out)?;
            }
        }
        let name = &shape.name;
        match &shape.kind {
            Kind::Record(fields) => {
                out.push_str(&format!("struct {name} {{ /* {} */", shape.ty.to_human()));
                for (field, _, ty) in fields {
                    out.push_str(&format!(" {} {field};", self.c(ty)?));
                }
                if fields.is_empty() {
                    out.push_str(" char empty;");
                }
                out.push_str(" };\n");
            }
            Kind::Union(variants) => {
                out.push_str(&format!(
                    "struct {name} {{ /* {} */ uint8_t tag;",
                    shape.ty.to_human()
                ));
                if variants.iter().any(|variant| variant.held.is_some()) {
                    out.push_str(" union {");
                    for (at, variant) in variants.iter().enumerate() {
                        let Some(held) = &variant.held else { continue };
                        if variant.boxed {
                            out.push_str(&format!(" struct Hold_{} *at{at};", self.tag(held)?));
                        } else {
                            out.push_str(&format!(" {} at{at};", self.c(held)?));
                        }
                    }
                    out.push_str(" } u;");
                }
                out.push_str(" };\n");
            }
            Kind::Function(params, ret) => {
                let mut takes = vec!["fgx_held *".to_string()];
                for param in params {
                    takes.push(self.c(param)?);
                }
                let ret = match ret {
                    Type::Void => "void".to_string(),
                    ret => self.c(ret)?,
                };
                out.push_str(&format!(
                    "struct {name} {{ /* {} */ {ret} (*call)({}); fgx_held *held; }};\n",
                    shape.ty.to_human(),
                    takes.join(", ")
                ));
            }
            Kind::List(_) | Kind::Map(..) => {}
        }
        Ok(())
    }

    fn write_keep_and_drop(
        &mut self,
        shape: &Shape,
        protos: &mut String,
        bodies: &mut String,
    ) -> Result<(), String> {
        let name = shape.name.as_str();
        if self.is_counted(&shape.ty)? {
            protos.push_str(&format!(
                "FGX_FAST {name} keep_{name}({name} it);\nFGX void drop_{name}({name} it);\n"
            ));
        }
        match &shape.kind {
            Kind::List(item) => {
                bodies.push_str(&format!(
                    "FGX_FAST {name} keep_{name}({name} it) {{ if (it) it->owners++; return it; }}"
                ));
                let (c, keep, drop) = (self.c(item)?, self.keeper(item)?, self.dropper(item)?);
                bodies.push_str(&fill(
                    LIST,
                    &[("L", name), ("T", &c), ("KEEP", &keep), ("DROP", &drop)],
                ));
            }
            Kind::Map(key, value) => {
                bodies.push_str(&format!(
                    "FGX_FAST {name} keep_{name}({name} it) {{ if (it) it->owners++; return it; }}"
                ));
                let (k, v) = (self.c(key)?, self.c(value)?);
                let (keep_k, keep_v) = (self.keeper(key)?, self.keeper(value)?);
                let (drop_k, drop_v) = (self.dropper(key)?, self.dropper(value)?);
                let (eq, hash) = (self.op(Op::Eq, key)?, self.op(Op::Hash, key)?);
                bodies.push_str(&fill(
                    MAP,
                    &[
                        ("M", name),
                        ("K", &k),
                        ("V", &v),
                        ("KEEPK", &keep_k),
                        ("KEEPV", &keep_v),
                        ("DROPK", &drop_k),
                        ("DROPV", &drop_v),
                        ("EQK", &eq),
                        ("HASHK", &hash),
                    ],
                ));
            }
            Kind::Function(..) => bodies.push_str(&format!(
                "FGX_FAST {name} keep_{name}({name} it) {{ fgx_keep_held(it.held); return it; }}\nFGX void drop_{name}({name} it) {{ fgx_drop_held(it.held); }}\n"
            )),
            Kind::Record(fields) if self.is_counted(&shape.ty)? => {
                let (mut keep, mut drop) = (String::new(), String::new());
                for (field, _, ty) in fields {
                    if self.is_counted(ty)? {
                        let tag = self.tag(ty)?;
                        keep.push_str(&format!(" keep_{tag}(it.{field});"));
                        drop.push_str(&format!(" drop_{tag}(it.{field});"));
                    }
                }
                bodies.push_str(&format!(
                    "FGX_FAST {name} keep_{name}({name} it) {{{keep} return it; }}\nFGX void drop_{name}({name} it) {{{drop} }}\n"
                ));
            }
            Kind::Union(variants) if self.is_counted(&shape.ty)? => {
                let (mut keep, mut drop) = (String::new(), String::new());
                for (at, variant) in variants.iter().enumerate() {
                    let Some(held) = &variant.held else { continue };
                    let tag = self.tag(held)?;
                    if variant.boxed {
                        let let_go = self.dropper(held)?;
                        keep.push_str(&format!(
                            " if (it.tag == {at} && it.u.at{at}) it.u.at{at}->owners++;"
                        ));
                        drop.push_str(&format!(" if (it.tag == {at} && it.u.at{at} && --it.u.at{at}->owners == 0) {{ {let_go}(it.u.at{at}->it); fgx_free(it.u.at{at}); }}"));
                    } else if self.is_counted(held)? {
                        keep.push_str(&format!(" if (it.tag == {at}) keep_{tag}(it.u.at{at});"));
                        drop.push_str(&format!(" if (it.tag == {at}) drop_{tag}(it.u.at{at});"));
                    }
                }
                bodies.push_str(&format!(
                    "FGX_FAST {name} keep_{name}({name} it) {{{keep} return it; }}\nFGX void drop_{name}({name} it) {{{drop} }}\n"
                ));
            }
            _ => {}
        }
        Ok(())
    }

    fn write_op(
        &mut self,
        op: Op,
        ty: &Type,
        protos: &mut String,
        bodies: &mut String,
    ) -> Result<(), String> {
        let (tag, c) = (self.tag(ty)?, self.c(ty)?);
        let name = format!("{}_{tag}", op.prefix());
        // The runtime has these.
        if is_text(ty) && matches!(op, Op::Eq | Op::Hash) {
            return Ok(());
        }
        let is_float = *ty == number("f64");
        let shape = match scalar(ty).is_some() || is_text(ty) {
            true => None,
            false => Some(self.shape(ty)?),
        };
        let (head, body) = match op {
            Op::Eq => {
                let body = match shape.as_ref().map(|shape| &shape.kind) {
                    None => "return a == b;".to_string(),
                    Some(Kind::List(item)) => {
                        let eq = self.op(Op::Eq, item)?;
                        format!("size_t len = len_{tag}(a); if (a == b) return true; if (len != len_{tag}(b)) return false; for (size_t at = 0; at < len; at++) if (!{eq}(a->at[at], b->at[at])) return false; return true;")
                    }
                    Some(Kind::Map(key, value)) => {
                        let (k, v) = (self.op(Op::Eq, key)?, self.op(Op::Eq, value)?);
                        format!("size_t len = len_{tag}(a); if (a == b) return true; if (len != len_{tag}(b)) return false; for (size_t at = 0; at < len; at++) if (!{k}(a->at[at].key, b->at[at].key) || !{v}(a->at[at].value, b->at[at].value)) return false; return true;")
                    }
                    Some(Kind::Record(fields)) => {
                        let mut all = Vec::new();
                        for (field, _, ty) in fields {
                            all.push(format!("{}(a.{field}, b.{field})", self.op(Op::Eq, ty)?));
                        }
                        all.push("true".to_string());
                        format!("(void)a; (void)b; return {};", all.join(" && "))
                    }
                    Some(Kind::Union(variants)) => {
                        let mut body = String::from("if (a.tag != b.tag) return false;");
                        for (at, variant) in variants.iter().enumerate() {
                            let Some(held) = &variant.held else { continue };
                            let eq = self.op(Op::Eq, held)?;
                            let arrow = if variant.boxed { "->it" } else { "" };
                            body.push_str(&format!(" if (a.tag == {at}) return {eq}(a.u.at{at}{arrow}, b.u.at{at}{arrow});"));
                        }
                        body + " return true;"
                    }
                    Some(Kind::Function(..)) => {
                        return Err("comparing functions".to_string());
                    }
                };
                (format!("bool {name}({c} a, {c} b)"), body)
            }
            Op::Order => {
                let body = if is_text(ty) {
                    "return fgx_text_order(a, b);"
                } else if is_float {
                    "return fgx_order(a, b);"
                } else if scalar(ty).is_some() {
                    "return (a > b) - (a < b);"
                } else {
                    return Err(format!("ordering values of type {}", ty.to_human()));
                };
                (format!("int {name}({c} a, {c} b)"), body.to_string())
            }
            Op::Hash => {
                let body = match shape.as_ref().map(|shape| &shape.kind) {
                    // `0.0` equals `-0.0`.
                    None if is_float => {
                        "uint64_t bits; it += 0.0; memcpy(&bits, &it, 8); return fgx_mix(1, bits);"
                            .to_string()
                    }
                    None => "return fgx_mix(1, (uint64_t)it);".to_string(),
                    Some(Kind::List(item)) => {
                        let hash = self.op(Op::Hash, item)?;
                        format!("uint64_t all = 2; for (size_t at = 0; at < len_{tag}(it); at++) all = fgx_mix(all, {hash}(it->at[at])); return all;")
                    }
                    Some(Kind::Record(fields)) => {
                        let mut body = String::from("uint64_t all = 3; (void)it;");
                        for (field, _, ty) in fields {
                            let hash = self.op(Op::Hash, ty)?;
                            body.push_str(&format!(" all = fgx_mix(all, {hash}(it.{field}));"));
                        }
                        body + " return all;"
                    }
                    Some(Kind::Union(variants)) => {
                        let mut body = String::from("uint64_t all = fgx_mix(4, it.tag);");
                        for (at, variant) in variants.iter().enumerate() {
                            let Some(held) = &variant.held else { continue };
                            let hash = self.op(Op::Hash, held)?;
                            let arrow = if variant.boxed { "->it" } else { "" };
                            body.push_str(&format!(
                                " if (it.tag == {at}) all = fgx_mix(all, {hash}(it.u.at{at}{arrow}));"
                            ));
                        }
                        body + " return all;"
                    }
                    Some(Kind::Map(..) | Kind::Function(..)) => {
                        return Err(format!("a map whose keys are {}", ty.to_human()));
                    }
                };
                (format!("uint64_t {name}({c} it)"), body)
            }
            Op::Json => (
                format!("void {name}(fgx_buffer *out, {c} it)"),
                self.json_body(ty, shape.as_ref())?,
            ),
            Op::Say => (
                format!("void {name}(fgx_buffer *out, {c} it)"),
                self.say_body(ty, shape.as_ref())?,
            ),
            Op::Read => (
                format!(
                    "bool {name}(const fgx_json *from, {c} *to, const fgx_way *way, fgx_str *why)"
                ),
                self.read_body(ty, &c, shape.as_ref())?,
            ),
            Op::Sort | Op::SortBy => {
                let Some(Kind::List(item)) = shape.map(|shape| shape.kind) else {
                    return Err(format!("sorting a {}", ty.to_human()));
                };
                let t = self.c(&item)?;
                let (before, more, pass) = if op == Op::Sort {
                    let order = self.op(Op::Order, &item)?;
                    let before = format!("{order}(items[right], items[left]) < 0");
                    (before, String::new(), "")
                } else {
                    let test =
                        Type::function_type(vec![item.clone(), item.clone()], Type::Bool, &[]);
                    let (right, left) = (
                        self.keep(&item, "items[right]")?,
                        self.keep(&item, "items[left]")?,
                    );
                    (
                        format!("before.call(before.held, {right}, {left})"),
                        format!(", {} before", self.c(&test)?),
                        ", before",
                    )
                };
                bodies.push_str(&fill(
                    SORT,
                    &[
                        ("N", &name),
                        ("L", &tag),
                        ("T", &t),
                        ("BEFORE", &before),
                        ("MORE", &more),
                        ("PASS", pass),
                    ],
                ));
                return Ok(());
            }
        };
        protos.push_str(&format!("FGX {head};\n"));
        bodies.push_str(&format!("FGX {head} {{ {body} }}\n"));
        Ok(())
    }

    fn json_body(&mut self, ty: &Type, shape: Option<&Shape>) -> Result<String, String> {
        let put = |text: &str| format!("fgx_put(out, {}, {});", c_string(text), text.len());
        Ok(match shape.map(|shape| (&shape.kind, &shape.name)) {
            None => match ty {
                Type::Bool => "fgx_put_bool(out, it);".to_string(),
                Type::Void => "(void)it; fgx_put(out, \"null\", 4);".to_string(),
                ty if is_text(ty) => "fgx_put_json_text(out, it);".to_string(),
                ty if *ty == number("f64") => "fgx_put_json_float(out, it);".to_string(),
                _ => "fgx_put_int(out, it);".to_string(),
            },
            Some((Kind::List(item), name)) => {
                let item = self.op(Op::Json, item)?;
                format!("fgx_put(out, \"[\", 1); for (size_t at = 0; at < len_{name}(it); at++) {{ if (at) fgx_put(out, \",\", 1); {item}(out, it->at[at]); }} fgx_put(out, \"]\", 1);")
            }
            Some((Kind::Map(key, value), name)) => {
                if !is_text(key) {
                    return Err(format!(
                        "to_json of a map whose keys are {}",
                        key.to_human()
                    ));
                }
                let value = self.op(Op::Json, value)?;
                format!("fgx_put(out, \"{{\", 1); for (size_t at = 0; at < len_{name}(it); at++) {{ if (at) fgx_put(out, \",\", 1); fgx_put_json_text(out, it->at[at].key); fgx_put(out, \":\", 1); {value}(out, it->at[at].value); }} fgx_put(out, \"}}\", 1);")
            }
            Some((Kind::Record(fields), _)) => {
                let tuple = ty.tuple_parts().is_some();
                let mut body = put(if tuple { "[" } else { "{" }) + " (void)it;";
                for (at, (field, own, ty)) in fields.iter().enumerate() {
                    let comma = if at > 0 { "," } else { "" };
                    let lead = match tuple {
                        true => comma.to_string(),
                        false => format!("{comma}{}:", crate::json::string(own)),
                    };
                    if !lead.is_empty() {
                        body.push_str(&put(&lead));
                    }
                    let json = self.op(Op::Json, ty)?;
                    body.push_str(&format!(" {json}(out, it.{field});"));
                }
                body + &put(if tuple { "]" } else { "}" })
            }
            Some((Kind::Union(variants), _)) => {
                let kind = match ty {
                    Type::Generic { name, .. } => name.as_str(),
                    _ => "",
                };
                let mut body = String::from("switch (it.tag) {");
                for (at, variant) in variants.iter().enumerate() {
                    body.push_str(&format!(" case {at}: "));
                    let arrow = if variant.boxed { "->it" } else { "" };
                    let held = match &variant.held {
                        Some(held) => Some(format!(
                            "{}(out, it.u.at{at}{arrow});",
                            self.op(Op::Json, held)?
                        )),
                        None => None,
                    };
                    body.push_str(&match (kind, held) {
                        ("Option", None) => put("null"),
                        ("Option", Some(held)) => held,
                        ("Result", Some(held)) => {
                            let name = if at == 0 { "{\"ok\":" } else { "{\"err\":" };
                            format!("{} {held} {}", put(name), put("}"))
                        }
                        (_, None) => put(&crate::json::string(&variant.name)),
                        (_, Some(held)) => {
                            let name = format!("{{{}:", crate::json::string(&variant.name));
                            format!("{} {held} {}", put(&name), put("}"))
                        }
                    });
                    body.push_str(" break;");
                }
                body + " }"
            }
            Some((Kind::Function(..), _)) => return Err("to_json of a function".to_string()),
        })
    }

    /// What a JSON value is as this type. What is read before a mistake stays
    /// in `to`, for the caller to let go of.
    fn read_body(&mut self, ty: &Type, c: &str, shape: Option<&Shape>) -> Result<String, String> {
        let unlike =
            |wanted: &str| format!("return fgx_unlike(way, {}, from, why);", c_string(wanted));
        // One part, into a variable of its own first.
        let part = |read: String, c: String, from: String, way: &str| {
            format!("{c} part; memset(&part, 0, sizeof part); bool good = {read}({from}, &part, {way}, why);")
        };
        Ok(match shape.map(|shape| (&shape.kind, &shape.name)) {
            None => match ty {
                Type::Bool => format!(
                    "if (from->kind != FGX_TRUTH) {} *to = from->u.yes; return true;",
                    unlike("true or false")
                ),
                Type::Void => format!(
                    "if (from->kind != FGX_NULL) {} *to = 0; return true;",
                    unlike("null")
                ),
                ty if is_text(ty) => format!(
                    "if (from->kind != FGX_WORDS) {} *to = keep_str(from->u.text); return true;",
                    unlike("text")
                ),
                ty if *ty == number("f64") => {
                    "return fgx_json_fraction(from, to, way, why);".to_string()
                }
                Type::Primitive(name) => {
                    let bits = name.trim_start_matches(['i', 'u']).replace("size", "64");
                    let (low, high) = match name.starts_with('u') {
                        true => ("0".to_string(), format!("UINT{bits}_MAX")),
                        false => (format!("INT{bits}_MIN"), format!("INT{bits}_MAX")),
                    };
                    format!("fgx_wide whole; if (!fgx_json_whole(from, {low}, {high}, \"{name}\", &whole, way, why)) return false; *to = ({c})whole; return true;")
                }
                ty => return Err(format!("reading a {} from JSON", ty.to_human())),
            },
            Some((Kind::List(item), name)) => {
                let one = part(
                    self.op(Op::Read, item)?,
                    self.c(item)?,
                    "&from->u.items[at]".to_string(),
                    "&here",
                );
                format!(
                    "if (from->kind != FGX_LIST) {} for (size_t at = 0; at < from->count; at++) {{ fgx_way here = {{way, NULL, NULL, at}}; {one} push_{name}(to, part); if (!good) return false; }} return true;",
                    unlike("a list")
                )
            }
            Some((Kind::Map(key, value), name)) => {
                if !is_text(key) {
                    return Err(format!("a map whose keys are {} from JSON", key.to_human()));
                }
                let one = part(
                    self.op(Op::Read, value)?,
                    self.c(value)?,
                    "&from->u.members[at].value".to_string(),
                    "&here",
                );
                format!(
                    "if (from->kind != FGX_OBJECT) {} for (size_t at = 0; at < from->count; at++) {{ const fgx_str *key = &from->u.members[at].key; fgx_way here = {{way, NULL, key, 0}}; {one} set_{name}(to, keep_str(*key), part); if (!good) return false; }} return true;",
                    unlike("an object")
                )
            }
            Some((Kind::Record(fields), _)) if ty.tuple_parts().is_some() => {
                let mut body = format!(
                    "if (from->kind != FGX_LIST) {} if (from->count != {count}) return fgx_uncounted(way, {count}, from->count, why); fgx_way here = {{way, NULL, NULL, 0}};",
                    unlike("a list"),
                    count = fields.len()
                );
                for (at, (field, _, ty)) in fields.iter().enumerate() {
                    let read = self.op(Op::Read, ty)?;
                    body.push_str(&format!(" here.index = {at}; if (!{read}(&from->u.items[{at}], &to->{field}, &here, why)) return false;"));
                }
                body + " return true;"
            }
            Some((Kind::Record(fields), _)) => {
                let own = match ty {
                    Type::Named(name) | Type::Generic { name, .. } => name.as_str(),
                    _ => "",
                };
                let mut body = format!(
                    "if (from->kind != FGX_OBJECT) {} const fgx_json *found; fgx_way here = {{way, NULL, NULL, 0}}; (void)found;",
                    unlike(&format!("an object ({own})"))
                );
                for (field, own, ty) in fields {
                    let read = self.op(Op::Read, ty)?;
                    let named = c_string(own);
                    // Nothing there is a `None`, which zeroed memory is.
                    let optional = matches!(ty, Type::Generic { name, .. } if name == "Option");
                    let absent = match optional {
                        true => String::new(),
                        false => " else return fgx_absent(&here, why);".to_string(),
                    };
                    body.push_str(&format!(" here.field = {named}; found = fgx_member_of(from, {named}, {}); if (found) {{ if (!{read}(found, &to->{field}, &here, why)) return false; }}{absent}", own.len()));
                }
                body + " return true;"
            }
            Some((Kind::Union(variants), _)) => {
                let of = match ty {
                    Type::Generic { name, .. } => name.as_str(),
                    _ => "",
                };
                let variants = variants.clone();
                let hold = |shapes: &mut Self, at: usize, from: &str| -> Result<String, String> {
                    let held = variants[at].held.as_ref().expect("asked where one is held");
                    let read = shapes.op(Op::Read, held)?;
                    let one = part(read, shapes.c(held)?, from.to_string(), "way");
                    let tag = shapes.tag(held)?;
                    let value = match variants[at].boxed {
                        true => format!("hold_{tag}(part)"),
                        false => "part".to_string(),
                    };
                    Ok(format!(
                        "{{ {one} to->tag = {at}; to->u.at{at} = {value}; return good; }}"
                    ))
                };
                match of {
                    "Option" => {
                        let some = hold(self, 1, "from")?;
                        format!("if (from->kind == FGX_NULL) return true; {some}")
                    }
                    "Result" => {
                        let member = "&from->u.members[0].value";
                        let (good, bad) = (hold(self, 0, member)?, hold(self, 1, member)?);
                        let named = |name: &str| {
                            format!("eq_str(from->u.members[0].key, FGX_TEXT(\"{name}\"))")
                        };
                        format!(
                            "if (from->kind == FGX_OBJECT && from->count == 1) {{ if ({}) {good} if ({}) {bad} }} {}",
                            named("ok"),
                            named("err"),
                            unlike("{\"ok\": …} or {\"err\": …}")
                        )
                    }
                    _ => {
                        let (mut plain, mut held, mut choices) =
                            (String::new(), String::new(), Vec::new());
                        for (at, variant) in variants.iter().enumerate() {
                            let name = c_string(&variant.name);
                            let quoted = crate::json::string(&variant.name);
                            if variant.held.is_some() {
                                let one = hold(self, at, "&from->u.members[0].value")?;
                                held.push_str(&format!(
                                    " if (eq_str(from->u.members[0].key, FGX_TEXT({name}))) {one}"
                                ));
                                choices.push(format!("{{{quoted}: …}}"));
                            } else {
                                plain.push_str(&format!(" if (eq_str(from->u.text, FGX_TEXT({name}))) {{ to->tag = {at}; return true; }}"));
                                choices.push(quoted);
                            }
                        }
                        format!("if (from->kind == FGX_WORDS) {{{plain} }} if (from->kind == FGX_OBJECT && from->count == 1) {{{held} }} {}", unlike(&choices.join(" or ")))
                    }
                }
            }
            Some((Kind::Function(..), _)) => return Err("a function from JSON".to_string()),
        })
    }

    /// As the interpreter shows a value in a message, `Point { x: 1, y: 2 }`.
    fn say_body(&mut self, ty: &Type, shape: Option<&Shape>) -> Result<String, String> {
        let put = |text: &str| format!("fgx_put(out, {}, {});", c_string(text), text.len());
        Ok(match shape.map(|shape| (&shape.kind, &shape.name)) {
            None => match ty {
                Type::Bool => "fgx_put_bool(out, it);".to_string(),
                Type::Void => "(void)it; fgx_put(out, \"void\", 4);".to_string(),
                ty if is_text(ty) => "fgx_put_quoted(out, it);".to_string(),
                ty if *ty == number("f64") => "fgx_put_short_float(out, it);".to_string(),
                _ => "fgx_put_int(out, it);".to_string(),
            },
            Some((Kind::List(item), name)) => {
                let item = self.op(Op::Say, item)?;
                format!("fgx_put(out, \"[\", 1); for (size_t at = 0; at < len_{name}(it); at++) {{ if (at) fgx_put(out, \", \", 2); {item}(out, it->at[at]); }} fgx_put(out, \"]\", 1);")
            }
            Some((Kind::Map(key, value), name)) => {
                let (key, value) = (self.op(Op::Say, key)?, self.op(Op::Say, value)?);
                format!("fgx_put(out, \"map {{ \", 6); for (size_t at = 0; at < len_{name}(it); at++) {{ if (at) fgx_put(out, \", \", 2); {key}(out, it->at[at].key); fgx_put(out, \": \", 2); {value}(out, it->at[at].value); }} fgx_put(out, \" }}\", 2);")
            }
            Some((Kind::Record(fields), _)) => {
                let tuple = ty.tuple_parts().is_some();
                let head = match ty {
                    Type::Named(name) | Type::Generic { name, .. } if !tuple => {
                        format!("{name} {{ ")
                    }
                    _ => "(".to_string(),
                };
                let mut fields = fields.clone();
                if !tuple {
                    fields.sort_by(|a, b| a.1.cmp(&b.1));
                }
                let mut body = put(&head) + " (void)it;";
                for (at, (field, own, ty)) in fields.iter().enumerate() {
                    let comma = if at > 0 { ", " } else { "" };
                    let lead = match tuple {
                        true => comma.to_string(),
                        false => format!("{comma}{own}: "),
                    };
                    if !lead.is_empty() {
                        body.push_str(&put(&lead));
                    }
                    let say = self.op(Op::Say, ty)?;
                    body.push_str(&format!(" {say}(out, it.{field});"));
                }
                body + &put(if tuple { ")" } else { " }" })
            }
            Some((Kind::Union(variants), _)) => {
                let owner = match ty {
                    Type::Named(name) | Type::Generic { name, .. } => name.clone(),
                    _ => String::new(),
                };
                let mut body = String::from("switch (it.tag) {");
                for (at, variant) in variants.iter().enumerate() {
                    let arrow = if variant.boxed { "->it" } else { "" };
                    let name = format!("{owner}.{}", variant.name);
                    body.push_str(&format!(" case {at}: "));
                    body.push_str(&match &variant.held {
                        None => put(&name),
                        Some(held) => {
                            let say = self.op(Op::Say, held)?;
                            let open = put(&format!("{name}("));
                            format!("{open} {say}(out, it.u.at{at}{arrow}); {}", put(")"))
                        }
                    });
                    body.push_str(" break;");
                }
                body + " }"
            }
            Some((Kind::Function(..), _)) => put("a function") + " (void)it;",
        })
    }
}

impl Op {
    fn prefix(self) -> &'static str {
        match self {
            Op::Eq => "eq",
            Op::Order => "order",
            Op::Hash => "hash",
            Op::Json => "json",
            Op::Say => "say",
            Op::Read => "read",
            Op::Sort => "sort",
            Op::SortBy => "sort_by",
        }
    }
}

fn held_types(kind: &Kind) -> Vec<Type> {
    match kind {
        Kind::List(item) => vec![item.clone()],
        Kind::Map(key, value) => vec![key.clone(), value.clone()],
        Kind::Record(fields) => fields.iter().map(|(_, _, ty)| ty.clone()).collect(),
        Kind::Union(variants) => variants.iter().filter_map(|v| v.held.clone()).collect(),
        Kind::Function(params, ret) => params.iter().chain([ret]).cloned().collect(),
    }
}

/// Text as a C string literal.
pub fn c_string(text: &str) -> String {
    let mut out = String::from("\"");
    for byte in text.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            // `??` starts a trigraph.
            b'?' => out.push_str("\\?"),
            b' '..=b'~' => out.push(byte as char),
            // Three digits, so that a digit after it is its own.
            _ => out.push_str(&format!("\\{byte:03o}")),
        }
    }
    out.push('"');
    out
}
