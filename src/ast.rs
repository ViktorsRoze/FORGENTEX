use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub items: Vec<Item>,
    /// What the file declares it leaves out, `@elide(let_types)`. A way of
    /// writing, not part of the program: the parser puts back what was left
    /// out, so the canonical form, which leaves this out, is the explicit
    /// one. See `elide.rs`.
    pub elide: Elisions,
    /// What the file says about itself as a module: its name, what it
    /// imports, and what it exports. Not an item, and not in the canonical
    /// form; the formatter writes it back, and `imports.rs` follows it.
    pub header: ModuleHeader,
}

/// A file's `module`, `import`, and `pub` lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleHeader {
    pub module: Option<String>,
    /// The modules imported, in the order written.
    pub imports: Vec<String>,
    /// The items marked `pub` or `export`, by id, with the word used.
    pub exported: BTreeMap<String, String>,
}

/// The elisions a file declares at its top. Each kind has one rule for what
/// may be left out and how it is put back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Elisions {
    /// A `let` may leave out its type when its initializer's type is concrete.
    pub let_types: bool,
}

impl Elisions {
    /// Every kind there is, by the name a file writes.
    pub const KINDS: &'static [&'static str] = &["let_types"];

    pub fn any(&self) -> bool {
        self.let_types
    }

    /// The declared kinds, by name, in `KINDS` order.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.let_types {
            names.push("let_types");
        }
        names
    }

    /// Declare `kind`, or say which kinds there are.
    pub fn declare(&mut self, kind: &str) -> Result<(), String> {
        match kind {
            "let_types" => self.let_types = true,
            other => {
                return Err(format!(
                    "unknown elision '{other}'; the kinds are {}",
                    Self::KINDS.join(", ")
                ))
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// `const LIMIT: i64 = 10`: a named value known before the program runs.
    Const(ConstDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Trait(TraitDecl),
    TraitImpl(TraitImplDecl),
    Function(FunctionDecl),
    Test(TestDecl),
    Capsule(Capsule),
    Share(ShareDecl),
    Pipeline(PipelineDecl),
    /// A named text payload carried in the project file: CSV, JSON, YAML,
    /// XML, SQL, Markdown — anything whose bytes are text.
    Data(DataSection),
    /// A named byte payload: an image, an audio or video clip, a spreadsheet,
    /// a columnar file, or a compiled artifact.
    Blob(BlobSection),
    /// One node of the annotation graph: a remark attached to another item,
    /// optionally replying to an earlier one.
    Note(NoteNode),
    /// A notebook cell: prose, or code run in the file's notebook session.
    Cell(CellDecl),
}

/// The canonical node id of any item, in one place.
///
/// Tools that walk a program by id — the project map, the workbench, `fgx fs` —
/// all need this, and each having its own copy is how they drift apart when a
/// new item kind appears.
pub fn item_node_id(item: &Item) -> &str {
    match item {
        Item::Const(decl) => &decl.id,
        Item::Struct(decl) => &decl.id,
        Item::Enum(decl) => &decl.id,
        Item::Trait(decl) => &decl.id,
        Item::TraitImpl(decl) => &decl.id,
        Item::Function(function) => &function.id,
        Item::Test(test) => &test.id,
        Item::Capsule(capsule) => &capsule.id,
        Item::Share(share) => &share.id,
        Item::Pipeline(pipeline) => &pipeline.id,
        Item::Data(section) => &section.id,
        Item::Blob(section) => &section.id,
        Item::Note(note) => &note.id,
        Item::Cell(cell) => &cell.id,
    }
}

/// What kind of item this is, for messages a person reads.
pub fn item_kind_name(item: &Item) -> &'static str {
    match item {
        Item::Struct(_) => "struct",
        Item::Enum(_) => "enum",
        Item::Const(_) => "const",
        Item::Trait(_) => "trait",
        Item::TraitImpl(_) => "trait impl",
        Item::Function(_) => "function",
        Item::Test(_) => "test",
        Item::Capsule(_) => "capsule",
        Item::Share(_) => "share",
        Item::Pipeline(_) => "pipeline",
        Item::Data(_) => "data section",
        Item::Blob(_) => "blob",
        Item::Note(_) => "note",
        Item::Cell(_) => "cell",
    }
}

/// A notebook cell, `cell load effects [alloc]:` or `cell intro markdown:`.
///
/// A file's cells form a notebook in file order. Code cells share one
/// session: a binding a cell's top-level `let` makes is in scope for every cell
/// after it, as in a Jupyter notebook. Each code cell declares its effects as
/// a function does, so reading a notebook shows what each step touches.
/// Definitions stay ordinary items between the cells.
#[derive(Clone, Debug, PartialEq)]
pub struct CellDecl {
    pub id: String,
    pub name: String,
    pub body: CellBody,
    pub attrs: Vec<Attribute>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CellBody {
    /// Markdown, verbatim, for a person to read.
    Markdown(Vec<String>),
    /// Statements run in the notebook session.
    Code {
        effects: Vec<String>,
        body: Vec<Stmt>,
    },
}

impl CellDecl {
    /// `markdown` or `code`, as maps and JSON name it.
    pub fn kind_name(&self) -> &'static str {
        match self.body {
            CellBody::Markdown(_) => "markdown",
            CellBody::Code { .. } => "code",
        }
    }

    pub fn new(name: String, body: CellBody) -> Self {
        Self {
            id: format!("@cell.{}", node_safe_name(&name)),
            name,
            body,
            attrs: Vec::new(),
        }
    }
}

/// Who last touched a section, and when.
///
/// Provenance is part of the section rather than a side file because the point
/// of a single-file project is that an agent picking it up can see, from the
/// section alone, when it appeared and who changed it last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SectionMeta {
    pub created: Option<String>,
    pub created_by: Option<String>,
    pub modified: Option<String>,
    pub modified_by: Option<String>,
}

/// A text payload: `data sales csv: ...`.
#[derive(Clone, Debug, PartialEq)]
pub struct DataSection {
    pub id: String,
    pub name: String,
    /// The payload's shape — `csv`, `json`, `yaml`, `xml`, `sql`, `md`, `txt`.
    /// Free-form on purpose: the format carries what it is, and checking a
    /// payload against its shape is a separate, opt-in concern.
    pub kind: String,
    pub meta: SectionMeta,
    /// Verbatim lines, exactly as authored.
    pub content: Vec<String>,
    pub attrs: Vec<Attribute>,
}

impl DataSection {
    pub fn new(name: String, kind: String) -> Self {
        let id = format!("@data.{}", node_safe_name(&name));
        Self {
            id,
            name,
            kind,
            meta: SectionMeta::default(),
            content: Vec::new(),
            attrs: Vec::new(),
        }
    }
}

/// Where a blob's bytes actually live.
#[derive(Clone, Debug, PartialEq)]
pub enum BlobPayload {
    /// Base64 in the project file itself, for small payloads.
    Inline(Vec<String>),
    /// A path into the content-addressed store, for payloads too large to sit
    /// in a file people read and diff.
    Store(String),
}

/// A byte payload: `blob logo image/png: ...`.
#[derive(Clone, Debug, PartialEq)]
pub struct BlobSection {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub meta: SectionMeta,
    /// The declared decoded size. Checked against the payload, so a truncated
    /// or edited blob is caught rather than silently used.
    pub bytes: u64,
    pub sha256: Option<String>,
    pub payload: BlobPayload,
    pub attrs: Vec<Attribute>,
}

impl BlobSection {
    pub fn new(name: String, media_type: String, payload: BlobPayload) -> Self {
        let id = format!("@blob.{}", node_safe_name(&name));
        Self {
            id,
            name,
            media_type,
            meta: SectionMeta::default(),
            bytes: 0,
            sha256: None,
            payload,
            attrs: Vec::new(),
        }
    }
}

/// One remark in the annotation graph.
///
/// A note carries its own name rather than taking a position, because agents
/// append notes constantly and a positional identity would renumber every
/// later note — invalidating the very references other notes use to reply.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteNode {
    pub id: String,
    pub name: String,
    /// The node this remark is about, for example `@data.sales`.
    pub target: String,
    /// `agent:<name>` or `human:<name>`. The prefix is what lets a reader
    /// filter a file's machine-written remarks from its human ones.
    pub author: String,
    pub created: Option<String>,
    /// The note this one answers, which is what makes the annotations a graph
    /// rather than a list.
    pub reply_to: Option<String>,
    /// `open` or `resolved`.
    pub status: String,
    pub text: Vec<String>,
    pub attrs: Vec<Attribute>,
}

impl NoteNode {
    pub fn new(name: String, target: String, author: String) -> Self {
        let id = format!("@note.{}", node_safe_name(&name));
        Self {
            id,
            name,
            target,
            author,
            created: None,
            reply_to: None,
            status: "open".to_string(),
            text: Vec::new(),
            attrs: Vec::new(),
        }
    }

    /// Whether this remark was written by an agent rather than a person.
    pub fn is_agent(&self) -> bool {
        self.author.starts_with("agent:")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitDecl {
    pub id: String,
    pub name: String,
    pub attrs: Vec<Attribute>,
    pub methods: Vec<TraitMethodDecl>,
    pub constants: Vec<TraitConstDecl>,
    pub associated_types: Vec<TraitTypeDecl>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitTypeDecl {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitConstDecl {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitMethodDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Type,
    pub default_function: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitImplDecl {
    pub id: String,
    pub trait_name: String,
    pub for_type: Type,
    pub type_params: Vec<String>,
    pub type_bounds: Vec<TypeParamBound>,
    pub attrs: Vec<Attribute>,
    pub methods: Vec<TraitMethodImpl>,
    pub constants: Vec<TraitConstImpl>,
    pub associated_types: Vec<TraitTypeImpl>,
}

impl TraitImplDecl {
    pub fn bounds_for(&self, type_param: &str) -> &[String] {
        self.type_bounds
            .iter()
            .find(|bound| bound.type_param == type_param)
            .map_or(&[], |bound| bound.traits.as_slice())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitTypeImpl {
    pub name: String,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitConstImpl {
    pub name: String,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraitMethodImpl {
    pub method: String,
    pub function: String,
}

/// A sum type. Each variant is data-less or carries a single optional payload
/// (`Circle(i32)`); matched with exhaustive `match` and binding patterns.
#[derive(Clone, Debug, PartialEq)]
pub struct EnumDecl {
    pub id: String,
    pub name: String,
    pub attrs: Vec<Attribute>,
    pub variants: Vec<EnumVariant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    /// A single optional payload field (`Circle(i32)`); `None` is data-less.
    /// Multi-field variants are expressed by carrying a struct.
    pub payload: Option<Type>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StructDecl {
    pub id: String,
    pub name: String,
    /// The types it is filled in with where it is used: `struct Pair[A, B]:`
    /// declares `["A", "B"]`, and `Pair[i64, str]` is one of its types.
    pub type_params: Vec<String>,
    pub attrs: Vec<Attribute>,
    pub fields: Vec<Field>,
}

/// The name of a tuple's type and of the call that makes one. A tuple,
/// `(i64, str)`, is a struct every program has: its fields are `0`, `1`, and
/// so on, and it is copied when all of them are.
pub const TUPLE: &str = "(,)";

/// The struct a type names, with its type arguments in place of its
/// parameters, so that its fields have the types they have in that value.
/// `find` finds a declaration by name.
pub fn struct_of<'a>(
    ty: &Type,
    find: impl Fn(&str) -> Option<&'a StructDecl>,
) -> Option<Cow<'a, StructDecl>> {
    match ty {
        Type::Named(name) => {
            let decl = find(name)?;
            Some(if decl.type_params.is_empty() {
                Cow::Borrowed(decl)
            } else {
                Cow::Owned(decl.with_type_args(&[]))
            })
        }
        Type::Generic { name, args } if name == TUPLE => {
            let fields = args.iter().enumerate().map(|(index, ty)| Field {
                name: index.to_string(),
                ty: ty.clone(),
                attrs: Vec::new(),
            });
            Some(Cow::Owned(StructDecl::new(name.clone(), fields.collect())))
        }
        Type::Generic { name, args } => {
            let decl = find(name).filter(|decl| !decl.type_params.is_empty())?;
            Some(Cow::Owned(decl.with_type_args(args)))
        }
        _ => None,
    }
}

impl StructDecl {
    /// Marked `@copy`: a value of this struct is copied where it is used, as
    /// a number is, rather than moved. The checker accepts the mark only on a
    /// struct whose every field is itself copied.
    pub fn is_copy(&self) -> bool {
        self.attrs
            .iter()
            .any(|attr| attr.name == "copy" && attr.args.is_empty())
    }

    /// This struct with types in place of its parameters. One that is not
    /// given is unknown.
    pub fn with_type_args(&self, args: &[Type]) -> StructDecl {
        let mut decl = self.clone();
        for field in &mut decl.fields {
            field.ty = field.ty.with_params(&self.type_params, args);
        }
        decl.type_params.clear();
        decl
    }

    /// The type of one of its values, named by its own parameters.
    pub fn own_type(&self) -> Type {
        if self.type_params.is_empty() {
            Type::Named(self.name.clone())
        } else {
            Type::Generic {
                name: self.name.clone(),
                args: self.type_params.iter().cloned().map(Type::Named).collect(),
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
    pub attrs: Vec<Attribute>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionDecl {
    pub id: String,
    pub name: String,
    /// Generic type parameters (lang.4), e.g. `fn first[T](v: Vec[T]) -> T`
    /// declares `["T"]`. Empty for monomorphic functions.
    pub type_params: Vec<String>,
    /// Static interface constraints for generic parameters (lang.4 slice 5),
    /// e.g. `T: Eq`. Kept separate so existing monomorphization continues to
    /// use plain parameter names.
    pub type_bounds: Vec<TypeParamBound>,
    pub unsafe_fn: bool,
    pub params: Vec<Param>,
    pub ret: Type,
    pub effects: Vec<String>,
    pub attrs: Vec<Attribute>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeParamBound {
    pub type_param: String,
    pub traits: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub ty: Type,
    /// How the caller's value is taken: given, or lent for the call.
    pub lent: Lent,
}

/// How a parameter takes its argument. `order: Order` is given the value;
/// `order: &Order` is lent it to read, and `order: &mut Order` to change where
/// it is, and the caller keeps it. Lending belongs to the parameter and not
/// to the type, so a reference cannot be stored or outlive the call. (A list
/// slice, `&[T]`, is a type of its own.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lent {
    #[default]
    No,
    Read,
    Change,
}

impl Param {
    pub fn new(name: impl Into<String>, ty: Type) -> Self {
        Self {
            name: name.into(),
            ty,
            lent: Lent::No,
        }
    }

    /// A parameter from its type as written, `&Order` or `&mut Order` too.
    pub fn parse(name: &str, ty: &str) -> Self {
        let written = ty.trim();
        let (lent, rest) = match written.strip_prefix('&') {
            Some(rest) => match rest.trim_start().strip_prefix("mut ") {
                Some(rest) => (Lent::Change, rest.trim_start()),
                None => (Lent::Read, rest.trim_start()),
            },
            None => (Lent::No, written),
        };
        // `&[T]`, `&mut [T]`, and `&mut str` are types, with or without the
        // space, which the agent view leaves out.
        let compact = written.replace(' ', "");
        let is_type = ["&[", "&mut["]
            .iter()
            .any(|start| compact.starts_with(start))
            || matches!(compact.as_str(), "&mutstr" | "&mutString");
        if lent == Lent::No || is_type {
            return Self::new(name, Type::parse(written));
        }
        Self {
            name: name.to_string(),
            ty: Type::parse(rest),
            lent,
        }
    }

    fn lending(&self) -> &'static str {
        match self.lent {
            Lent::No => "",
            Lent::Read => "&",
            Lent::Change => "&mut ",
        }
    }

    /// The parameter's type as written in a `.fgx` file.
    pub fn human_type(&self) -> String {
        format!("{}{}", self.lending(), self.ty.to_human())
    }

    /// The parameter's type as written in a `.fgai` file.
    pub fn agent_type(&self) -> String {
        format!("{}{}", self.lending(), self.ty.to_agent())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Bool,
    Primitive(String),
    Named(String),
    Generic { name: String, args: Vec<Type> },
    Array { elem: Box<Type>, len: usize },
    Slice { mutable: bool, elem: Box<Type> },
    Pointer { mutable: bool, elem: Box<Type> },
    Void,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Let {
        name: String,
        ty: Option<Type>,
        expr: Expr,
    },
    Return(Option<Expr>),
    Require(Expr),
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
    },
    /// `for i in start .. end:` counts in `usize`; `for i: i64 in start ..
    /// end:` names the counter's integer type, which the bounds then have.
    For {
        var: String,
        var_ty: Option<Type>,
        start: Expr,
        end: Expr,
        body: Vec<Stmt>,
    },
    /// `for x in xs:` over the elements of a `Vec[T]`, `[T; N]`, or `&[T]`.
    ///
    /// The collection is evaluated once, before the first iteration, and each
    /// element is bound the way `xs[i]` would bind it — so the ownership rules
    /// for reading an element are the ones indexing already has. A separate
    /// statement rather than a desugaring to an index loop, because that would
    /// evaluate `xs` twice and `fgx fmt` would print the loop back rewritten.
    ///
    /// `for i, x in xs:` also binds `key`, each element's position as a
    /// `usize`; `for k, v in m:` walks a `Map[K, V]`, binding each key and its
    /// value in the order the keys were first set. A map is walked only with
    /// both names, so the loop says which it reads.
    ForEach {
        key: Option<String>,
        var: String,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    /// `if_let` records that it was written `if let Some(x) = opt:`, a match
    /// of two arms, the pattern's and `_`'s (the `else`, possibly empty), so
    /// it prints back that way; every pass reads it as the match it is.
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArm>,
        if_let: bool,
    },
    Assign {
        target: Expr,
        expr: Expr,
        /// Written as a compound assignment, `target += value`. `expr` is
        /// then the whole `target + value`, with a copy of the target as its
        /// left operand, so every pass that reads an assignment reads this
        /// one correctly without knowing the spelling. The formatter prints
        /// it as written, and the interpreter evaluates the target once.
        compound: bool,
    },
    Break,
    Continue,
    Expr(Expr),
    Asm(AsmBlock),
}

/// One arm of a `match`: a pattern and the body it guards.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Vec<Stmt>,
}

/// A `match` pattern: the wildcard `_`, or an enum variant path (`Color::Red`)
/// optionally binding its payload (`Shape::Circle(r)` binds `r`).
#[derive(Clone, Debug, PartialEq)]
pub enum Pattern {
    Wildcard,
    /// A variant: a program enum's, `Shape::Circle(r)`, or an `Option`'s or a
    /// `Result`'s, written bare: `Some(x)`, `None`, `Ok(v)`, `Err(e)`.
    Variant {
        path: String,
        binding: Option<String>,
    },
    /// An integer, string, or bool literal, matching an equal value.
    Literal(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Var(String),
    TraitConst {
        trait_name: String,
        name: String,
        for_type: Type,
    },
    Unary {
        op: String,
        expr: Box<Expr>,
    },
    Binary {
        op: String,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// A call, `name(args)`. Written `args[0].name(rest)` it is the same call
    /// in method form: `xs.push(x)` means exactly `push(xs, x)`, resolved by
    /// the same rules, so a built-in or a free function is reachable both
    /// ways. A method call whose name reaches nothing else calls the trait
    /// method it names: `shape.area()` is `Shape::area(shape)`. `method`
    /// records only how the call was written, so the source prints back as
    /// it was written.
    ///
    /// `labels` names arguments, `Point(x: 1, y: 2)`: each label must be the
    /// name of the parameter (or field) at its position, and labels never
    /// reorder arguments, so every pass may read `args` positionally. It is
    /// empty when no argument is labelled, and otherwise has one entry per
    /// argument.
    Call {
        name: String,
        args: Vec<Expr>,
        method: bool,
        labels: Vec<Option<String>>,
    },
    Cast {
        ty: Type,
        expr: Box<Expr>,
    },
    Field {
        base: Box<Expr>,
        field: String,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    /// A list literal, `[a, b, c]`.
    ///
    /// Typed by its context: a `Vec[T]` binding makes a growable vector (which
    /// allocates, so it carries the `alloc` effect like `vec_new`), a `[T; N]`
    /// binding makes a fixed array whose length must match, and with no
    /// context it is a `Vec[T]`. Every element must agree on `T`, so an empty
    /// literal needs its context to say what it holds.
    Array(Vec<Expr>),
    /// `then_value if cond else else_value`: one of two values, chosen by a
    /// `bool`. Only the chosen branch is evaluated. The branches agree on one
    /// type, as a list's elements do.
    Conditional {
        cond: Box<Expr>,
        then_value: Box<Expr>,
        else_value: Box<Expr>,
    },
    /// `operand?`: the payload of an `Option`'s `Some` or a `Result`'s `Ok`,
    /// or else an early return of the `None` or the `Err` as it is, from a
    /// function that returns the same kind (and, for a `Result`, the same
    /// error type — `?` converts nothing).
    Try(Box<Expr>),
    /// An interpolated string, `f"total: {sum} of {count}"`: text with a value
    /// in each hole, rendered in order. `texts` has one more entry than
    /// `values` — the text before each value, and the text after the last —
    /// so `f"{a}{b}"` is `["", "", ""]` around two values. A value is read,
    /// never moved, and must be an integer, a float, a bool, or a string.
    FormatString {
        texts: Vec<String>,
        values: Vec<Expr>,
        /// Each value's layout as written after its `:`, `".2"` for
        /// `{price:.2}`; empty for none, and the list may be shorter than
        /// `values`. See `format_spec.rs`.
        specs: Vec<String>,
    },
    /// A half-open slice projection, `base[start .. end]`. Source may leave
    /// out a bound, `xs[2 ..]`; the parser writes it out, `xs[2 .. xs.len]`,
    /// so both are always here. Inclusive bounds remain future work.
    SliceRange {
        base: Box<Expr>,
        start: Box<Expr>,
        end: Box<Expr>,
    },
    /// An anonymous function (lang.4 closures): typed parameters and a single
    /// expression body. Free variables are captured by value at creation.
    Lambda {
        params: Vec<Param>,
        body: Box<Expr>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct AsmBlock {
    pub target: String,
    pub inputs: Vec<AsmBinding>,
    pub outputs: Vec<AsmBinding>,
    pub clobbers: Vec<String>,
    pub ops: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AsmBinding {
    pub register: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TestDecl {
    pub id: String,
    pub name: String,
    pub xfail: bool,
    pub expectations: Vec<TestExpectation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TestExpectation {
    Expr { expr: Expr },
    Diagnostic { code: String },
}

/// A foreign-language code capsule (v2.0). The capsule contract — language,
/// version, runtime environment, typed boundary, declared effects, pinned
/// dependencies, and sandbox policy — maps to the AST and is reviewable.
/// The `code` body is opaque foreign source carried verbatim as a payload
/// in both `.fgx` and `.fgai` views.
#[derive(Clone, Debug, PartialEq)]
pub struct Capsule {
    pub id: String,
    pub name: String,
    pub language: String,
    pub version: String,
    pub env: Option<String>,
    pub effects: Vec<String>,
    pub inputs: Vec<CapsuleBinding>,
    pub outputs: Vec<CapsuleBinding>,
    pub deps: Vec<CapsuleDep>,
    pub sandbox: Vec<String>,
    pub bindings: Vec<CapsuleShareBinding>,
    pub fixtures: Vec<CapsuleFixture>,
    pub code: Vec<String>,
    pub attrs: Vec<Attribute>,
}

/// A Forgentex-owned shared typed value (v2.2). Capsules bind it by name
/// and see it as a native value under snapshot-in / write-back-out
/// semantics; Forgentex remains the single source of truth.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareDecl {
    pub id: String,
    pub name: String,
    pub ty: Type,
    pub default: Option<CapsuleValue>,
    pub attrs: Vec<Attribute>,
}

/// An authored deterministic pipeline graph. Runtime validation requires its
/// stages and edges to match the capsule share-binding dataflow exactly.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineDecl {
    pub id: String,
    pub name: String,
    pub stages: Vec<String>,
    pub edges: Vec<PipelineEdgeDecl>,
    pub attrs: Vec<Attribute>,
}

impl PipelineDecl {
    pub fn new(name: String) -> Self {
        let id = format!("@pipeline.{name}");
        Self {
            id,
            name,
            stages: Vec::new(),
            edges: Vec::new(),
            attrs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PipelineEdgeDecl {
    pub from: String,
    pub to: String,
    pub share: String,
}

/// `const LIMIT: i64 = 10`. The type is written, and is an integer, a float,
/// a bool, or `str`; the value is made of literals, other consts, operators,
/// casts, and conditionals, so it is known before the program runs. A
/// const is read by name in any function, and no local or parameter takes
/// its name.
#[derive(Clone, Debug, PartialEq)]
pub struct ConstDecl {
    pub id: String,
    pub name: String,
    pub ty: Type,
    pub expr: Expr,
    pub attrs: Vec<Attribute>,
}

impl ConstDecl {
    pub fn new(name: String, ty: Type, expr: Expr) -> Self {
        Self {
            id: format!("@const.{name}"),
            name,
            ty,
            expr,
            attrs: Vec::new(),
        }
    }
}

impl ShareDecl {
    pub fn new(name: String, ty: Type, default: Option<CapsuleValue>) -> Self {
        let id = format!("@share.{name}");
        Self {
            id,
            name,
            ty,
            default,
            attrs: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareMode {
    Read,
    Move,
    Update,
    Rw,
}

impl ShareMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ShareMode::Read => "read",
            ShareMode::Move => "move",
            ShareMode::Update => "update",
            ShareMode::Rw => "rw",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read" => Some(ShareMode::Read),
            "move" => Some(ShareMode::Move),
            "update" => Some(ShareMode::Update),
            "rw" => Some(ShareMode::Rw),
            _ => None,
        }
    }

    pub fn is_writer(&self) -> bool {
        matches!(self, ShareMode::Rw)
    }

    pub fn is_source(&self) -> bool {
        matches!(self, ShareMode::Read | ShareMode::Move | ShareMode::Update)
    }
}

/// A capsule's binding of a shared name into its runtime.
#[derive(Clone, Debug, PartialEq)]
pub struct CapsuleShareBinding {
    /// The declared share name, optionally suffixed with an explicit
    /// pipeline version (`samples@2`). Versioned references are resolved by
    /// the pipeline runtime; other shared-namespace consumers use the base
    /// name returned by `split_share_reference`.
    pub name: String,
    pub mode: ShareMode,
}

/// Split a shared binding reference into its declared base name and optional
/// explicit pipeline version. The spelling is deliberately canonical: zero is
/// `@0`, while positive versions may not contain leading zeroes.
pub fn split_share_reference(value: &str) -> Result<(&str, Option<u64>), String> {
    let Some((name, version_text)) = value.rsplit_once('@') else {
        return Ok((value, None));
    };
    if name.is_empty() || name.contains('@') || version_text.is_empty() {
        return Err(format!("invalid shared version reference '{value}'"));
    }
    if version_text.len() > 1 && version_text.starts_with('0') {
        return Err(format!(
            "shared version reference '{value}' is not canonical; remove leading zeroes"
        ));
    }
    let version = version_text.parse::<u64>().map_err(|_| {
        format!("shared version reference '{value}' requires an unsigned 64-bit version")
    })?;
    Ok((name, Some(version)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapsuleBinding {
    pub name: String,
    pub ty: Type,
}

/// A deterministic mock-execution fixture (v2.1): a tuple of input literal
/// values mapped to expected output literal values at the typed boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct CapsuleFixture {
    pub inputs: Vec<CapsuleValue>,
    pub outputs: Vec<CapsuleValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CapsuleValue {
    Int(i64),
    UInt(u64),
    Float(f64),
    Bool(bool),
    Str(String),
}

impl CapsuleValue {
    pub fn type_name(&self) -> &'static str {
        match self {
            CapsuleValue::Int(_) => "int",
            CapsuleValue::UInt(_) => "uint",
            CapsuleValue::Float(_) => "float",
            CapsuleValue::Bool(_) => "bool",
            CapsuleValue::Str(_) => "str",
        }
    }

    /// A fixture literal is compatible with a boundary type when it is the
    /// same kind, or an integer literal filling a float-typed binding.
    pub fn matches_type(&self, ty: &Type) -> bool {
        match (self, ty) {
            (CapsuleValue::Bool(_), Type::Bool) => true,
            // An integer literal may fill an integer or float binding.
            (CapsuleValue::Int(_), Type::Primitive(name)) => {
                is_integer_primitive(name) || is_float_primitive(name)
            }
            (CapsuleValue::UInt(_), Type::Primitive(name)) => name == "u64" || name == "usize",
            (CapsuleValue::Float(_), Type::Primitive(name)) => is_float_primitive(name),
            (CapsuleValue::Str(_), Type::Primitive(name)) => name == "str",
            (CapsuleValue::Str(_), Type::Named(name)) => name == "str",
            _ => false,
        }
    }

    /// The canonical source literal form, chosen so it re-parses to the
    /// same value (floats always carry a decimal point).
    pub fn to_literal(&self) -> String {
        match self {
            CapsuleValue::Int(value) => value.to_string(),
            CapsuleValue::UInt(value) => value.to_string(),
            CapsuleValue::Float(value) => {
                let text = format!("{value}");
                if text.contains('.') || text.contains('e') || text.contains("inf") {
                    text
                } else {
                    format!("{text}.0")
                }
            }
            CapsuleValue::Bool(value) => value.to_string(),
            CapsuleValue::Str(value) => {
                format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
            }
        }
    }
}

pub fn is_integer_primitive(name: &str) -> bool {
    matches!(
        name,
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize"
    )
}

pub fn is_float_primitive(name: &str) -> bool {
    matches!(name, "f32" | "f64")
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapsuleDep {
    /// The raw dependency reference exactly as authored, for example
    /// `pypi:numpy==2.2.0#sha256:...` or `github:org/repo@<commit>`.
    pub source: String,
}

impl CapsuleDep {
    /// A dependency is considered pinned when it carries an exact version,
    /// a commit/revision, or a checksum/artifact hash. Floating references
    /// (bare names, `latest`, `*`, branch names) are not pinned.
    pub fn is_pinned(&self) -> bool {
        let source = &self.source;
        let has_hash = source.contains("#sha256:")
            || source.contains("#sha512:")
            || source.contains("#blake3:");
        let has_exact_version = source.contains("==");
        let has_commit = source
            .rsplit_once('@')
            .map(|(_, rev)| is_commit_like(rev))
            .unwrap_or(false);
        let floating = source.ends_with("latest")
            || source.ends_with('*')
            || source.contains("@latest")
            || source.contains("@main")
            || source.contains("@master");
        (has_hash || has_exact_version || has_commit) && !floating
    }
}

fn is_commit_like(rev: &str) -> bool {
    rev.len() >= 7 && rev.chars().all(|ch| ch.is_ascii_hexdigit())
}

impl Capsule {
    pub fn new(name: String, language: String, version: String) -> Self {
        let id = format!("@capsule.{name}");
        Self {
            id,
            name,
            language,
            version,
            env: None,
            effects: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            deps: Vec::new(),
            sandbox: Vec::new(),
            bindings: Vec::new(),
            fixtures: Vec::new(),
            code: Vec::new(),
            attrs: Vec::new(),
        }
    }

    /// High-risk capsule classes carry stricter review requirements
    /// (shell, native, GPU, and smart-contract code per the v2 roadmap).
    pub fn risk_class(&self) -> &'static str {
        match self.language.as_str() {
            "bash" | "powershell" | "sh" => "shell",
            "c" | "cpp" | "c++" | "rust" | "zig" => "native",
            "cuda" => "gpu",
            "solidity" | "vyper" => "smart_contract",
            _ => "managed",
        }
    }
}

/// The name of a tuple binding, `(a, b)`: what `let (a, b): (i64, str) = f()`,
/// `for (a, b) in pairs:`, and `case Shape::Rect(a, b):` bind.
///
/// Such a binding is one variable for the whole value, named `$a$b`, followed
/// by a `let` for each part, `let a = $a$b.0`. No program can write that name,
/// every pass reads the parts as the fields they are, and the formatter prints
/// the binding as it was written and leaves its parts out.
pub fn tuple_binding(names: &[&str]) -> String {
    names.iter().map(|name| format!("${name}")).collect()
}

/// The names a tuple binding binds, or `None` for a plain name.
pub fn tuple_names(binding: &str) -> Option<Vec<&str>> {
    Some(binding.strip_prefix('$')?.split('$').collect())
}

/// A binding as a program writes it: `(a, b)`, or the plain name it is.
pub fn spell_binding(binding: &str) -> Cow<'_, str> {
    match tuple_names(binding) {
        Some(names) => Cow::Owned(format!("({})", names.join(", "))),
        None => Cow::Borrowed(binding),
    }
}

/// Text for a person, with every tuple binding in it spelled as written.
pub fn spell_bindings_in(text: &str) -> Cow<'_, str> {
    if !text.contains('$') {
        return Cow::Borrowed(text);
    }
    let named = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$';
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        let (before, from) = rest.split_at(at);
        let end = from.find(|ch| !named(ch)).unwrap_or(from.len());
        out.push_str(before);
        // `$int` and the like are types, with one name.
        match from[1..end].contains('$') {
            true => out.push_str(&spell_binding(&from[..end])),
            false => out.push_str(&from[..end]),
        }
        rest = &from[end..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The `let`s that bind a tuple binding's parts; none for a plain name. `_`
/// binds nothing.
pub fn tuple_part_lets(binding: &str) -> Vec<Stmt> {
    tuple_names(binding)
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, name)| *name != "_")
        .map(|(index, name)| Stmt::Let {
            name: name.to_string(),
            ty: None,
            expr: Expr::Field {
                base: Box::new(Expr::Var(binding.to_string())),
                field: index.to_string(),
            },
        })
        .collect()
}

impl Stmt {
    /// Whether this is a part of the tuple binding before it, which was
    /// written there and not as a statement of its own.
    pub fn is_tuple_part(&self) -> bool {
        matches!(
            self,
            Stmt::Let { ty: None, expr: Expr::Field { base, .. }, .. }
                if matches!(base.as_ref(), Expr::Var(name) if name.starts_with('$'))
        )
    }
}

impl Program {
    /// The struct a type names, with its type arguments in place.
    pub fn struct_of(&self, ty: &Type) -> Option<Cow<'_, StructDecl>> {
        struct_of(ty, |name| self.structs().find(|decl| decl.name == name))
    }

    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            elide: Elisions::default(),
            header: ModuleHeader::default(),
        }
    }

    pub fn functions(&self) -> impl Iterator<Item = &FunctionDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Function(function) => Some(function),
            _ => None,
        })
    }

    pub fn structs(&self) -> impl Iterator<Item = &StructDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Struct(decl) => Some(decl),
            _ => None,
        })
    }

    /// The structs with one layout: all but the generic ones, which have one
    /// for each way they are filled in.
    pub fn structs_with_layout(&self) -> impl Iterator<Item = &StructDecl> {
        self.structs().filter(|decl| decl.type_params.is_empty())
    }

    pub fn enums(&self) -> impl Iterator<Item = &EnumDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Enum(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn traits(&self) -> impl Iterator<Item = &TraitDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Trait(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn trait_impls(&self) -> impl Iterator<Item = &TraitImplDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::TraitImpl(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn find_function(&self, name: &str) -> Option<&FunctionDecl> {
        self.functions().find(|function| function.name == name)
    }

    pub fn find_function_mut(&mut self, name: &str) -> Option<&mut FunctionDecl> {
        self.items.iter_mut().find_map(|item| match item {
            Item::Function(function) if function.name == name => Some(function),
            _ => None,
        })
    }

    pub fn find_struct_mut(&mut self, name: &str) -> Option<&mut StructDecl> {
        self.items.iter_mut().find_map(|item| match item {
            Item::Struct(decl) if decl.name == name => Some(decl),
            _ => None,
        })
    }

    pub fn tests(&self) -> impl Iterator<Item = &TestDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Test(test) => Some(test),
            _ => None,
        })
    }

    pub fn data_sections(&self) -> impl Iterator<Item = &DataSection> {
        self.items.iter().filter_map(|item| match item {
            Item::Data(section) => Some(section),
            _ => None,
        })
    }

    pub fn blobs(&self) -> impl Iterator<Item = &BlobSection> {
        self.items.iter().filter_map(|item| match item {
            Item::Blob(section) => Some(section),
            _ => None,
        })
    }

    pub fn notes(&self) -> impl Iterator<Item = &NoteNode> {
        self.items.iter().filter_map(|item| match item {
            Item::Note(note) => Some(note),
            _ => None,
        })
    }

    pub fn capsules(&self) -> impl Iterator<Item = &Capsule> {
        self.items.iter().filter_map(|item| match item {
            Item::Capsule(capsule) => Some(capsule),
            _ => None,
        })
    }

    pub fn consts(&self) -> impl Iterator<Item = &ConstDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Const(decl) => Some(decl),
            _ => None,
        })
    }

    pub fn find_const(&self, name: &str) -> Option<&ConstDecl> {
        self.consts().find(|decl| decl.name == name)
    }

    pub fn shares(&self) -> impl Iterator<Item = &ShareDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Share(share) => Some(share),
            _ => None,
        })
    }

    pub fn pipelines(&self) -> impl Iterator<Item = &PipelineDecl> {
        self.items.iter().filter_map(|item| match item {
            Item::Pipeline(pipeline) => Some(pipeline),
            _ => None,
        })
    }

    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n  \"items\": [\n");
        for (idx, item) in self.items.iter().enumerate() {
            if idx > 0 {
                out.push_str(",\n");
            }
            out.push_str(&item_to_json(item, 4));
        }
        out.push_str("\n  ]\n}");
        out
    }

    pub fn to_canonical_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        push_prop(&mut out, 1, "schema", "\"forgentex.ast.v1\"", true);
        out.push_str("  \"items\": [");
        if !self.items.is_empty() {
            out.push('\n');
        }
        for (idx, item) in self.items.iter().enumerate() {
            if idx > 0 {
                out.push_str(",\n");
            }
            item_to_canonical_json(&mut out, item, 2);
        }
        if !self.items.is_empty() {
            out.push('\n');
        }
        out.push_str("  ]\n}");
        out
    }

    /// The traits that require a method named `method`. A method call whose
    /// name reaches nothing else — no local, built-in, constructor, capsule,
    /// or function — calls the one trait method it names: `shape.area()` is
    /// `Shape::area(shape)`. Several traits make it ambiguous.
    pub fn traits_requiring(&self, method: &str) -> Vec<&str> {
        self.traits()
            .filter(|decl| decl.methods.iter().any(|required| required.name == method))
            .map(|decl| decl.name.as_str())
            .collect()
    }

    pub fn canonical_eq(&self, other: &Program) -> bool {
        self.to_canonical_json() == other.to_canonical_json()
    }
}

impl StructDecl {
    pub fn new(name: String, fields: Vec<Field>) -> Self {
        let id = format!("@struct.{name}");
        Self {
            id,
            name,
            type_params: Vec::new(),
            attrs: Vec::new(),
            fields,
        }
    }

    pub fn with_attrs(name: String, attrs: Vec<Attribute>, fields: Vec<Field>) -> Self {
        let id = format!("@struct.{name}");
        Self {
            id,
            name,
            type_params: Vec::new(),
            attrs,
            fields,
        }
    }
}

impl FunctionDecl {
    pub fn new(
        name: String,
        unsafe_fn: bool,
        params: Vec<Param>,
        ret: Type,
        body: Vec<Stmt>,
    ) -> Self {
        let id = format!("@function.{name}");
        Self {
            id,
            name,
            type_params: Vec::new(),
            type_bounds: Vec::new(),
            unsafe_fn,
            params,
            ret,
            effects: Vec::new(),
            attrs: Vec::new(),
            body,
        }
    }

    pub fn has_asm(&self) -> bool {
        body_has_asm(&self.body)
    }

    pub fn bounds_for(&self, type_param: &str) -> &[String] {
        self.type_bounds
            .iter()
            .find(|bound| bound.type_param == type_param)
            .map_or(&[], |bound| bound.traits.as_slice())
    }
}

impl TestDecl {
    pub fn new(name: String, xfail: bool, expectations: Vec<TestExpectation>) -> Self {
        let id = format!("@test.{}", node_safe_name(&name));
        Self {
            id,
            name,
            xfail,
            expectations,
        }
    }
}

impl Type {
    pub fn parse(raw: &str) -> Self {
        let compact = raw.trim().replace(' ', "");
        if compact.is_empty() {
            return Type::Unknown;
        }
        if compact == "void" {
            return Type::Void;
        }
        if compact == "bool" {
            return Type::Bool;
        }
        if compact == "&mutstr" {
            return Type::Slice {
                mutable: true,
                elem: Box::new(Type::Primitive("str".to_string())),
            };
        }
        if compact == "&mutString" {
            return Type::Slice {
                mutable: true,
                elem: Box::new(Type::Named("$String".to_string())),
            };
        }
        if let Some(array) = parse_array_type(&compact) {
            return array;
        }
        if let Some(inner) = compact.strip_prefix("&mut[") {
            if let Some(inner) = inner.strip_suffix(']') {
                return Type::Slice {
                    mutable: true,
                    elem: Box::new(Type::parse(inner)),
                };
            }
        }
        if let Some(inner) = compact.strip_prefix("&[") {
            if let Some(inner) = inner.strip_suffix(']') {
                return Type::Slice {
                    mutable: false,
                    elem: Box::new(Type::parse(inner)),
                };
            }
        }
        if let Some(inner) = compact.strip_prefix("*mut") {
            return Type::Pointer {
                mutable: true,
                elem: Box::new(Type::parse(inner)),
            };
        }
        if let Some(inner) = compact.strip_prefix("*const") {
            return Type::Pointer {
                mutable: false,
                elem: Box::new(Type::parse(inner)),
            };
        }
        if let Some(inner) = compact
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let args = split_type_args(inner)
                .into_iter()
                .map(Type::parse)
                .collect::<Vec<_>>();
            // `(T)` is `T`; a tuple has two parts or more.
            return match <[Type; 1]>::try_from(args) {
                Ok([only]) => only,
                Err(args) => Type::tuple(args),
            };
        }
        if let Some(generic) = parse_generic_type(&compact) {
            return generic;
        }
        if is_primitive_name(&compact) {
            Type::Primitive(compact)
        } else {
            Type::Named(compact)
        }
    }

    /// The type of a tuple of these types.
    pub fn tuple(args: Vec<Type>) -> Self {
        Type::Generic {
            name: TUPLE.to_string(),
            args,
        }
    }

    /// The types of a tuple's parts, if this is a tuple.
    pub fn tuple_parts(&self) -> Option<&[Type]> {
        match self {
            Type::Generic { name, args } if name == TUPLE => Some(args),
            _ => None,
        }
    }

    /// This type with `args` in place of `params`. A parameter that is not
    /// given is unknown.
    pub fn with_params(&self, params: &[String], args: &[Type]) -> Type {
        let inside = |ty: &Type| Box::new(ty.with_params(params, args));
        match self {
            Type::Named(name) => match params.iter().position(|param| param == name) {
                Some(index) => args.get(index).cloned().unwrap_or(Type::Unknown),
                None => self.clone(),
            },
            Type::Generic { name, args: own } => Type::Generic {
                name: name.clone(),
                args: own
                    .iter()
                    .map(|arg| arg.with_params(params, args))
                    .collect(),
            },
            Type::Array { elem, len } => Type::Array {
                elem: inside(elem),
                len: *len,
            },
            Type::Slice { mutable, elem } => Type::Slice {
                mutable: *mutable,
                elem: inside(elem),
            },
            Type::Pointer { mutable, elem } => Type::Pointer {
                mutable: *mutable,
                elem: inside(elem),
            },
            Type::Bool | Type::Primitive(_) | Type::Void | Type::Unknown => self.clone(),
        }
    }

    pub fn to_human(&self) -> String {
        match self {
            Type::Bool => "bool".to_string(),
            Type::Primitive(name) | Type::Named(name) => name.clone(),
            Type::Generic { name, args } => {
                let args = args
                    .iter()
                    .map(Type::to_human)
                    .collect::<Vec<_>>()
                    .join(", ");
                if name == TUPLE {
                    return format!("({args})");
                }
                format!("{name}[{args}]")
            }
            Type::Array { elem, len } => format!("[{}; {len}]", elem.to_human()),
            Type::Slice { mutable, elem } => {
                if *mutable && matches!(elem.as_ref(), Type::Primitive(name) if name == "str") {
                    "&mut str".to_string()
                } else if *mutable
                    && matches!(elem.as_ref(), Type::Named(name) if name == "$String")
                {
                    "&mut String".to_string()
                } else if *mutable {
                    format!("&mut [{}]", elem.to_human())
                } else {
                    format!("&[{}]", elem.to_human())
                }
            }
            Type::Pointer { mutable, elem } => {
                if *mutable {
                    format!("*mut {}", elem.to_human())
                } else {
                    format!("*const {}", elem.to_human())
                }
            }
            Type::Void => "void".to_string(),
            Type::Unknown => "unknown".to_string(),
        }
    }

    pub fn to_agent(&self) -> String {
        match self {
            Type::Bool => "bool".to_string(),
            Type::Primitive(name) | Type::Named(name) => name.clone(),
            Type::Generic { name, args } => {
                let args = args
                    .iter()
                    .map(Type::to_agent)
                    .collect::<Vec<_>>()
                    .join(",");
                if name == TUPLE {
                    return format!("({args})");
                }
                format!("{name}[{args}]")
            }
            Type::Array { elem, len } => format!("[{};{len}]", elem.to_agent()),
            Type::Slice { mutable, elem } => {
                if *mutable && matches!(elem.as_ref(), Type::Primitive(name) if name == "str") {
                    "&mutstr".to_string()
                } else if *mutable
                    && matches!(elem.as_ref(), Type::Named(name) if name == "$String")
                {
                    "&mutString".to_string()
                } else if *mutable {
                    format!("&mut[{}]", elem.to_agent())
                } else {
                    format!("&[{}]", elem.to_agent())
                }
            }
            Type::Pointer { mutable, elem } => {
                if *mutable {
                    format!("*mut{}", elem.to_agent())
                } else {
                    format!("*const{}", elem.to_agent())
                }
            }
            Type::Void => "void".to_string(),
            Type::Unknown => "unknown".to_string(),
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Type::Primitive(name) if is_numeric_name(name))
    }

    pub fn is_integer(&self) -> bool {
        matches!(self, Type::Primitive(name) if is_integer_name(name))
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::Primitive(name) if name == "f32" || name == "f64")
    }

    pub fn is_literal(&self) -> bool {
        matches!(self, Type::Primitive(name) if name == "$int" || name == "$float")
    }

    pub fn element_type(&self) -> Option<Type> {
        match self {
            Type::Array { elem, .. } | Type::Slice { elem, .. } | Type::Pointer { elem, .. } => {
                Some((**elem).clone())
            }
            // A growable `Vec<T>` indexes to `T`.
            Type::Generic { name, args } if name == "Vec" => args.first().cloned(),
            _ => None,
        }
    }

    /// What `operand?` yields from an `Option[T]` or a `Result[T, E]`: `T`.
    pub fn try_payload_type(&self) -> Option<Type> {
        match self {
            Type::Generic { name, args }
                if (name == "Option" && args.len() == 1)
                    || (name == "Result" && args.len() == 2) =>
            {
                Some(args[0].clone())
            }
            _ => None,
        }
    }

    /// The element `for x in xs:` binds: `T` for a `Vec[T]`, `[T; N]`, or
    /// `&[T]`. Unlike indexing, a raw pointer is not iterable — it has no
    /// length. A context-free list of untyped literals iterates as `i64` or
    /// `f64`, the widths an untyped literal lowers to.
    /// The type a range loop counts in: the one written, `for i: i64 in`, or
    /// `usize`.
    pub fn loop_counter(written: Option<&Type>) -> Type {
        written
            .cloned()
            .unwrap_or_else(|| Type::Primitive("usize".to_string()))
    }

    /// What `for k, x in` a value of this type binds: a list's position (a
    /// `usize`) and element, or a map's key and value.
    pub fn loop_entry_types(&self) -> Option<(Type, Type)> {
        match self {
            Type::Generic { name, args } if name == "Map" && args.len() == 2 => {
                Some((args[0].clone(), args[1].clone()))
            }
            _ => Some((
                Type::Primitive("usize".to_string()),
                self.iterable_element_type()?,
            )),
        }
    }

    pub fn iterable_element_type(&self) -> Option<Type> {
        let element = match self {
            Type::Array { elem, .. } | Type::Slice { elem, .. } => (**elem).clone(),
            Type::Generic { name, args } if name == "Vec" && args.len() == 1 => args[0].clone(),
            _ => return None,
        };
        Some(match element {
            Type::Primitive(name) if name == "$int" => Type::Primitive("i64".to_string()),
            Type::Primitive(name) if name == "$float" => Type::Primitive("f64".to_string()),
            other => other,
        })
    }

    /// Decode a first-class callable type. The copyable form is `Fn[P..., R]`
    /// and the affine, one-shot form is `FnOnce[P..., R]`;
    /// `forall[T: Bound]` may appear first and `effects[E...]` may appear last.
    /// Both markers reuse generic type nodes and are excluded from the returned
    /// parameter/return slices.
    pub fn function_parts(&self) -> Option<(&[Type], &Type, &[Type])> {
        let Type::Generic { name, args } = self else {
            return None;
        };
        if !matches!(name.as_str(), "Fn" | "FnOnce") || args.is_empty() {
            return None;
        }
        let (signature, effects) = match args.last() {
            Some(Type::Generic {
                name: marker,
                args: effects,
            }) if marker == "effects" => (&args[..args.len() - 1], effects.as_slice()),
            _ => (args.as_slice(), &[][..]),
        };
        let signature = match signature.first() {
            Some(Type::Generic { name, .. }) if name == "forall" => &signature[1..],
            _ => signature,
        };
        let (ret, params) = signature.split_last()?;
        Some((params, ret, effects))
    }

    /// Return the higher-rank binders declared by a leading `forall[...]`
    /// marker. Each entry is `(parameter, bounds)`; malformed entries return
    /// `None` so the checker can diagnose the contract.
    pub fn function_binders(&self) -> Option<Vec<(String, Vec<String>)>> {
        let Type::Generic { name, args } = self else {
            return None;
        };
        if !matches!(name.as_str(), "Fn" | "FnOnce") {
            return None;
        }
        let Some(Type::Generic {
            name: marker,
            args: binders,
        }) = args.first()
        else {
            return Some(Vec::new());
        };
        if marker != "forall" {
            return Some(Vec::new());
        }
        binders
            .iter()
            .map(|binder| {
                let Type::Named(spec) = binder else {
                    return None;
                };
                let (name, bounds) = spec.split_once(':').map_or_else(
                    || (spec.as_str(), Vec::new()),
                    |(name, bounds)| {
                        (
                            name,
                            bounds
                                .split('+')
                                .filter(|bound| !bound.is_empty())
                                .map(str::to_string)
                                .collect(),
                        )
                    },
                );
                (!name.is_empty()).then(|| (name.to_string(), bounds))
            })
            .collect()
    }

    pub fn function_effect_names(&self) -> Option<Vec<String>> {
        let (_, _, effects) = self.function_parts()?;
        Some(effects.iter().map(Type::to_agent).collect())
    }

    pub fn function_type(params: Vec<Type>, ret: Type, effects: &[String]) -> Type {
        Self::generic_function_type(&[], &[], params, ret, effects)
    }

    pub fn generic_function_type(
        type_params: &[String],
        type_bounds: &[TypeParamBound],
        params: Vec<Type>,
        ret: Type,
        effects: &[String],
    ) -> Type {
        let mut signature = Vec::new();
        if !type_params.is_empty() {
            let binders = type_params
                .iter()
                .map(|param| {
                    let bounds = type_bounds
                        .iter()
                        .find(|bound| bound.type_param == *param)
                        .map(|bound| bound.traits.join("+"))
                        .unwrap_or_default();
                    Type::Named(if bounds.is_empty() {
                        param.clone()
                    } else {
                        format!("{param}:{bounds}")
                    })
                })
                .collect();
            signature.push(Type::Generic {
                name: "forall".to_string(),
                args: binders,
            });
        }
        signature.extend(params);
        signature.push(ret);
        if !effects.is_empty() {
            signature.push(Type::Generic {
                name: "effects".to_string(),
                args: effects.iter().map(|effect| Type::parse(effect)).collect(),
            });
        }
        Type::Generic {
            name: "Fn".to_string(),
            args: signature,
        }
    }

    pub fn is_mutable_slice(&self) -> bool {
        matches!(self, Type::Slice { mutable: true, .. })
    }

    /// Decode a standalone associated-type projection such as
    /// `Iterator::Item[Vec[i32]]`. Keeping this in the existing generic type
    /// node preserves both source syntaxes and the canonical AST schema.
    pub fn associated_projection_parts(&self) -> Option<(&str, &str, &Type)> {
        let Type::Generic { name, args } = self else {
            return None;
        };
        let (trait_name, item_name) = name.split_once("::")?;
        if trait_name.is_empty() || item_name.is_empty() || args.len() != 1 {
            return None;
        }
        Some((trait_name, item_name, &args[0]))
    }
}

fn parse_array_type(compact: &str) -> Option<Type> {
    let inner = compact.strip_prefix('[')?.strip_suffix(']')?;
    let semicolon = find_top_level_char(inner, ';')?;
    let elem = inner[..semicolon].trim();
    let len = inner[semicolon + 1..].trim().parse::<usize>().ok()?;
    Some(Type::Array {
        elem: Box::new(Type::parse(elem)),
        len,
    })
}

fn parse_generic_type(compact: &str) -> Option<Type> {
    let close = compact.strip_suffix(']')?;
    let open = close.find('[')?;
    let name = close[..open].trim();
    if name.is_empty() {
        return None;
    }
    let args = split_type_args(&close[open + 1..])
        .into_iter()
        .filter(|arg| !arg.trim().is_empty())
        .map(Type::parse)
        .collect::<Vec<_>>();
    if args.is_empty() {
        return None;
    }
    Some(Type::Generic {
        name: name.to_string(),
        args,
    })
}

fn find_top_level_char(value: &str, needle: char) -> Option<usize> {
    let mut bracket = 0i32;
    let mut paren = 0i32;
    for (index, ch) in value.char_indices() {
        match ch {
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '(' => paren += 1,
            ')' => paren -= 1,
            _ if ch == needle && bracket == 0 && paren == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn split_type_args(value: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut start = 0;
    let mut bracket = 0i32;
    let mut paren = 0i32;
    for (index, ch) in value.char_indices() {
        match ch {
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '(' => paren += 1,
            ')' => paren -= 1,
            ',' if bracket == 0 && paren == 0 => {
                args.push(&value[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    args.push(&value[start..]);
    args
}

pub fn is_primitive_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "isize"
            | "f32"
            | "f64"
            | "str"
    )
}

pub fn is_numeric_name(name: &str) -> bool {
    is_integer_name(name) || matches!(name, "f32" | "f64" | "$int" | "$float")
}

pub fn is_integer_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize" | "$int"
    )
}

pub fn body_has_asm(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::Asm(_) => true,
        Stmt::If {
            then_body,
            else_body,
            ..
        } => body_has_asm(then_body) || body_has_asm(else_body),
        Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
            body_has_asm(body)
        }
        Stmt::Match { arms, .. } => arms.iter().any(|arm| body_has_asm(&arm.body)),
        _ => false,
    })
}

fn function_target_metadata(function: &FunctionDecl) -> Vec<String> {
    let mut labels = BTreeSet::new();
    for effect in &function.effects {
        if effect.starts_with("cpu.") || effect.starts_with("target.") {
            labels.insert(effect.clone());
        }
    }
    collect_asm_target_metadata(&function.body, &mut labels);
    labels.into_iter().collect()
}

fn collect_asm_target_metadata(body: &[Stmt], labels: &mut BTreeSet<String>) {
    for stmt in body {
        match stmt {
            Stmt::Asm(asm) => {
                labels.insert(format!("target.{}", asm.target));
            }
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_asm_target_metadata(then_body, labels);
                collect_asm_target_metadata(else_body, labels);
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::While { body, .. } => {
                collect_asm_target_metadata(body, labels)
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    collect_asm_target_metadata(&arm.body, labels);
                }
            }
            Stmt::Let { .. }
            | Stmt::Return(_)
            | Stmt::Require(_)
            | Stmt::Assign { .. }
            | Stmt::Expr(_)
            | Stmt::Break
            | Stmt::Continue => {}
        }
    }
}

fn item_to_json(item: &Item, indent: usize) -> String {
    let pad = " ".repeat(indent);
    match item {
        Item::Const(decl) => format!(
            "{pad}{{\n{pad}  \"kind\": \"const\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"type\": \"{}\"\n{pad}}}",
            escape(&decl.id),
            escape(&decl.name),
            escape(&decl.ty.to_agent())
        ),
        Item::Data(section) => format!(
            "{pad}{{\n{pad}  \"kind\": \"data\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"shape\": \"{}\",\n{pad}  \"lines\": {}\n{pad}}}",
            escape(&section.id),
            escape(&section.name),
            escape(&section.kind),
            section.content.len()
        ),
        Item::Blob(section) => format!(
            "{pad}{{\n{pad}  \"kind\": \"blob\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"media_type\": \"{}\",\n{pad}  \"bytes\": {}\n{pad}}}",
            escape(&section.id),
            escape(&section.name),
            escape(&section.media_type),
            section.bytes
        ),
        Item::Cell(cell) => format!(
            "{pad}{{\n{pad}  \"kind\": \"cell\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"cell_kind\": \"{}\"\n{pad}}}",
            escape(&cell.id),
            escape(&cell.name),
            cell.kind_name()
        ),
        Item::Note(note) => format!(
            "{pad}{{\n{pad}  \"kind\": \"note\",\n{pad}  \"id\": \"{}\",\n{pad}  \"target\": \"{}\",\n{pad}  \"author\": \"{}\",\n{pad}  \"status\": \"{}\"\n{pad}}}",
            escape(&note.id),
            escape(&note.target),
            escape(&note.author),
            escape(&note.status)
        ),
        Item::Struct(decl) => {
            let mut out = format!(
                "{pad}{{\n{pad}  \"kind\": \"struct\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"fields\": [",
                escape(&decl.id),
                escape(&decl.name)
            );
            for (idx, field) in decl.fields.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!(
                    "{{\"name\":\"{}\",\"type\":\"{}\",\"annotations\":{}}}",
                    escape(&field.name),
                    escape(&field.ty.to_agent()),
                    attributes_to_json_inline(&field.attrs)
                ));
            }
            out.push_str(&format!("]\n{pad}}}"));
            out
        }
        Item::Enum(decl) => {
            let mut out = format!(
                "{pad}{{\n{pad}  \"kind\": \"enum\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"variants\": [",
                escape(&decl.id),
                escape(&decl.name)
            );
            for (idx, variant) in decl.variants.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("\"{}\"", escape(&variant_repr(variant))));
            }
            out.push_str(&format!("]\n{pad}}}"));
            out
        }
        Item::Trait(decl) => format!(
            "{pad}{{\n{pad}  \"kind\": \"trait\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\"\n{pad}}}",
            escape(&decl.id),
            escape(&decl.name)
        ),
        Item::TraitImpl(decl) => format!(
            "{pad}{{\n{pad}  \"kind\": \"trait_impl\",\n{pad}  \"id\": \"{}\",\n{pad}  \"trait\": \"{}\",\n{pad}  \"for_type\": \"{}\"\n{pad}}}",
            escape(&decl.id),
            escape(&decl.trait_name),
            escape(&decl.for_type.to_agent())
        ),
        Item::Function(function) => {
            let mut out = format!(
                "{pad}{{\n{pad}  \"kind\": \"function\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"unsafe\": {},\n{pad}  \"return\": \"{}\",\n{pad}  \"params\": [",
                escape(&function.id),
                escape(&function.name),
                function.unsafe_fn,
                escape(&function.ret.to_agent())
            );
            for (idx, param) in function.params.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!(
                    "{{\"name\":\"{}\",\"type\":\"{}\"}}",
                    escape(&param.name),
                    escape(&param.agent_type())
                ));
            }
            out.push_str(&format!(
                "],\n{pad}  \"effects\": [{}],\n{pad}  \"target_metadata\": [{}],\n{pad}  \"body_len\": {},\n{pad}  \"has_asm\": {}\n{pad}}}",
                function
                    .effects
                    .iter()
                    .map(|effect| quoted(effect))
                    .collect::<Vec<_>>()
                    .join(", "),
                function_target_metadata(function)
                    .iter()
                    .map(|label| quoted(label))
                    .collect::<Vec<_>>()
                    .join(", "),
                function.body.len(),
                function.has_asm()
            ));
            out
        }
        Item::Test(test) => {
            let mut out = format!(
                "{pad}{{\n{pad}  \"kind\": \"test\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"xfail\": {},\n{pad}  \"expectations\": [",
                escape(&test.id),
                escape(&test.name),
                test.xfail
            );
            for (idx, expectation) in test.expectations.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                match expectation {
                    TestExpectation::Expr { expr } => out.push_str(&format!(
                        "{{\"kind\":\"expr\",\"expr\":\"{}\"}}",
                        escape(&expr_to_inline_text(expr))
                    )),
                    TestExpectation::Diagnostic { code } => out.push_str(&format!(
                        "{{\"kind\":\"diagnostic\",\"code\":\"{}\"}}",
                        escape(code)
                    )),
                }
            }
            out.push_str(&format!("]\n{pad}}}"));
            out
        }
        Item::Capsule(capsule) => {
            let bindings = |bindings: &[CapsuleBinding]| {
                bindings
                    .iter()
                    .map(|binding| {
                        format!(
                            "{{\"name\":\"{}\",\"type\":\"{}\"}}",
                            escape(&binding.name),
                            escape(&binding.ty.to_agent())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!(
                "{pad}{{\n{pad}  \"kind\": \"capsule\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"language\": \"{}\",\n{pad}  \"version\": \"{}\",\n{pad}  \"env\": {},\n{pad}  \"risk_class\": \"{}\",\n{pad}  \"effects\": [{}],\n{pad}  \"inputs\": [{}],\n{pad}  \"outputs\": [{}],\n{pad}  \"deps\": [{}],\n{pad}  \"sandbox\": [{}],\n{pad}  \"bindings\": [{}],\n{pad}  \"fixtures\": {},\n{pad}  \"code_lines\": {}\n{pad}}}",
                escape(&capsule.id),
                escape(&capsule.name),
                escape(&capsule.language),
                escape(&capsule.version),
                capsule
                    .env
                    .as_ref()
                    .map(|env| format!("\"{}\"", escape(env)))
                    .unwrap_or_else(|| "null".to_string()),
                capsule.risk_class(),
                capsule
                    .effects
                    .iter()
                    .map(|effect| format!("\"{}\"", escape(effect)))
                    .collect::<Vec<_>>()
                    .join(", "),
                bindings(&capsule.inputs),
                bindings(&capsule.outputs),
                capsule
                    .deps
                    .iter()
                    .map(|dep| format!(
                        "{{\"source\":\"{}\",\"pinned\":{}}}",
                        escape(&dep.source),
                        dep.is_pinned()
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                capsule
                    .sandbox
                    .iter()
                    .map(|rule| format!("\"{}\"", escape(rule)))
                    .collect::<Vec<_>>()
                    .join(", "),
                capsule
                    .bindings
                    .iter()
                    .map(|binding| format!(
                        "{{\"name\":\"{}\",\"mode\":\"{}\"}}",
                        escape(&binding.name),
                        binding.mode.as_str()
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                capsule.fixtures.len(),
                capsule.code.len()
            )
        }
        Item::Share(share) => {
            format!(
                "{pad}{{\n{pad}  \"kind\": \"share\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"type\": \"{}\",\n{pad}  \"default\": {}\n{pad}}}",
                escape(&share.id),
                escape(&share.name),
                escape(&share.ty.to_agent()),
                share
                    .default
                    .as_ref()
                    .map(|value| value.to_literal())
                    .unwrap_or_else(|| "null".to_string())
            )
        }
        Item::Pipeline(pipeline) => format!(
            "{pad}{{\n{pad}  \"kind\": \"pipeline\",\n{pad}  \"id\": \"{}\",\n{pad}  \"name\": \"{}\",\n{pad}  \"stages\": [{}],\n{pad}  \"edges\": [{}]\n{pad}}}",
            escape(&pipeline.id),
            escape(&pipeline.name),
            pipeline
                .stages
                .iter()
                .map(|stage| format!("\"{}\"", escape(stage)))
                .collect::<Vec<_>>()
                .join(", "),
            pipeline
                .edges
                .iter()
                .map(|edge| format!(
                    "{{\"from\":\"{}\",\"to\":\"{}\",\"share\":\"{}\"}}",
                    escape(&edge.from),
                    escape(&edge.to),
                    escape(&edge.share)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn item_to_canonical_json(out: &mut String, item: &Item, indent: usize) {
    match item {
        Item::Const(decl) => const_to_canonical_json(out, decl, indent),
        Item::Struct(decl) => struct_to_canonical_json(out, decl, indent),
        Item::Enum(decl) => enum_to_canonical_json(out, decl, indent),
        Item::Trait(decl) => trait_to_canonical_json(out, decl, indent),
        Item::TraitImpl(decl) => trait_impl_to_canonical_json(out, decl, indent),
        Item::Function(function) => function_to_canonical_json(out, function, indent),
        Item::Test(test) => test_to_canonical_json(out, test, indent),
        // Carried sections are part of the canonical AST: a round-trip that
        // dropped one has to fail rather than compare equal without it.
        Item::Data(section) => data_to_canonical_json(out, section, indent),
        Item::Blob(section) => blob_to_canonical_json(out, section, indent),
        Item::Note(note) => note_to_canonical_json(out, note, indent),
        Item::Cell(cell) => cell_to_canonical_json(out, cell, indent),
        Item::Capsule(capsule) => capsule_to_canonical_json(out, capsule, indent),
        Item::Share(share) => share_to_canonical_json(out, share, indent),
        Item::Pipeline(pipeline) => pipeline_to_canonical_json(out, pipeline, indent),
    }
}

fn trait_to_canonical_json(out: &mut String, decl: &TraitDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("trait"), true);
    push_prop(out, indent + 1, "id", &quoted(&decl.id), true);
    push_prop(out, indent + 1, "name", &quoted(&decl.name), true);
    let methods = decl
        .methods
        .iter()
        .map(|method| {
            let params = method
                .params
                .iter()
                .map(|param| param.agent_type())
                .collect::<Vec<_>>()
                .join(",");
            let mut signature = format!("{}({})->{}", method.name, params, method.ret.to_agent());
            if let Some(default) = &method.default_function {
                signature.push_str(&format!("={default}"));
            }
            signature
        })
        .map(|method| quoted(&method))
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(out, indent + 1, "methods", &format!("[{methods}]"), true);
    let constants = decl
        .constants
        .iter()
        .map(|constant| quoted(&format!("{}:{}", constant.name, constant.ty.to_agent())))
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(
        out,
        indent + 1,
        "constants",
        &format!("[{constants}]"),
        true,
    );
    let associated_types = decl
        .associated_types
        .iter()
        .map(|associated_type| quoted(&associated_type.name))
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(
        out,
        indent + 1,
        "associated_types",
        &format!("[{associated_types}]"),
        true,
    );
    push_attributes(out, indent + 1, "annotations", &decl.attrs, false);
    push_line(out, indent, "}");
}

fn trait_impl_to_canonical_json(out: &mut String, decl: &TraitImplDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("trait_impl"), true);
    push_prop(out, indent + 1, "id", &quoted(&decl.id), true);
    push_prop(out, indent + 1, "trait", &quoted(&decl.trait_name), true);
    if !decl.type_params.is_empty() {
        let list = decl
            .type_params
            .iter()
            .map(|param| quoted(param))
            .collect::<Vec<_>>()
            .join(", ");
        push_prop(out, indent + 1, "type_params", &format!("[{list}]"), true);
    }
    if !decl.type_bounds.is_empty() {
        let list = decl
            .type_bounds
            .iter()
            .map(|bound| quoted(&format!("{}:{}", bound.type_param, bound.traits.join("+"))))
            .collect::<Vec<_>>()
            .join(", ");
        push_prop(out, indent + 1, "type_bounds", &format!("[{list}]"), true);
    }
    push_prop(
        out,
        indent + 1,
        "for_type",
        &quoted(&decl.for_type.to_agent()),
        true,
    );
    let methods = decl
        .methods
        .iter()
        .map(|method| quoted(&format!("{}={}", method.method, method.function)))
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(out, indent + 1, "methods", &format!("[{methods}]"), true);
    let constants = decl
        .constants
        .iter()
        .map(|constant| {
            quoted(&format!(
                "{}={}",
                constant.name,
                expr_to_inline_text(&constant.value)
            ))
        })
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(
        out,
        indent + 1,
        "constants",
        &format!("[{constants}]"),
        true,
    );
    let associated_types = decl
        .associated_types
        .iter()
        .map(|associated_type| {
            quoted(&format!(
                "{}={}",
                associated_type.name,
                associated_type.ty.to_agent()
            ))
        })
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(
        out,
        indent + 1,
        "associated_types",
        &format!("[{associated_types}]"),
        true,
    );
    push_attributes(out, indent + 1, "annotations", &decl.attrs, false);
    push_line(out, indent, "}");
}

fn enum_to_canonical_json(out: &mut String, decl: &EnumDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("enum"), true);
    push_prop(out, indent + 1, "id", &quoted(&decl.id), true);
    push_prop(out, indent + 1, "name", &quoted(&decl.name), true);
    push_array_block_start(out, indent + 1, "variants");
    for (idx, variant) in decl.variants.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        push_indent(out, indent + 2);
        out.push_str(&quoted(&variant_repr(variant)));
    }
    out.push('\n');
    push_line(out, indent + 1, "]");
    push_line(out, indent, "}");
}

fn const_to_canonical_json(out: &mut String, decl: &ConstDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("const"), true);
    push_prop(out, indent + 1, "id", &quoted(&decl.id), true);
    push_prop(out, indent + 1, "name", &quoted(&decl.name), true);
    push_prop(out, indent + 1, "type", &quoted(&decl.ty.to_agent()), true);
    push_expr_prop(
        out,
        indent + 1,
        "expr",
        &decl.expr,
        &format!("{}.expr", decl.id),
        false,
    );
    push_line(out, indent, "}");
}

fn share_to_canonical_json(out: &mut String, share: &ShareDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("share"), true);
    push_prop(out, indent + 1, "id", &quoted(&share.id), true);
    push_prop(out, indent + 1, "name", &quoted(&share.name), true);
    push_prop(out, indent + 1, "type", &quoted(&share.ty.to_agent()), true);
    let default = share
        .default
        .as_ref()
        .map(|value| value.to_literal())
        .unwrap_or_else(|| "null".to_string());
    push_prop(out, indent + 1, "default", &default, false);
    push_line(out, indent, "}");
}

fn pipeline_to_canonical_json(out: &mut String, pipeline: &PipelineDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("pipeline"), true);
    push_prop(out, indent + 1, "id", &quoted(&pipeline.id), true);
    push_prop(out, indent + 1, "name", &quoted(&pipeline.name), true);
    let stages = pipeline
        .stages
        .iter()
        .map(|stage| quoted(stage))
        .collect::<Vec<_>>()
        .join(", ");
    push_prop(out, indent + 1, "stages", &format!("[{stages}]"), true);
    push_array_block_start(out, indent + 1, "edges");
    for (idx, edge) in pipeline.edges.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        push_indent(out, indent + 2);
        out.push_str(&format!(
            "{{\"from\": {}, \"to\": {}, \"share\": {}}}",
            quoted(&edge.from),
            quoted(&edge.to),
            quoted(&edge.share)
        ));
    }
    out.push('\n');
    push_line(out, indent + 1, "],");
    push_attributes(out, indent + 1, "annotations", &pipeline.attrs, false);
    push_line(out, indent, "}");
}

fn section_meta_to_canonical_json(out: &mut String, meta: &SectionMeta, indent: usize) {
    push_line(out, indent, "\"meta\": {");
    for (key, value) in [
        ("created", &meta.created),
        ("created_by", &meta.created_by),
        ("modified", &meta.modified),
        ("modified_by", &meta.modified_by),
    ] {
        push_prop(
            out,
            indent + 1,
            key,
            &value
                .as_ref()
                .map(|value| quoted(value))
                .unwrap_or_else(|| "null".to_string()),
            key != "modified_by",
        );
    }
    push_line(out, indent, "},");
}

fn cell_to_canonical_json(out: &mut String, cell: &CellDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("cell"), true);
    push_prop(out, indent + 1, "id", &quoted(&cell.id), true);
    push_prop(out, indent + 1, "name", &quoted(&cell.name), true);
    push_prop(
        out,
        indent + 1,
        "cell_kind",
        &quoted(cell.kind_name()),
        true,
    );
    match &cell.body {
        CellBody::Markdown(lines) => {
            push_prop(out, indent + 1, "text", &quoted(&lines.join("\n")), false);
        }
        CellBody::Code { effects, body } => {
            push_array_start(out, indent + 1, "effects");
            for (idx, effect) in effects.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                out.push_str(&quoted(effect));
            }
            out.push_str("],\n");
            push_array_block_start(out, indent + 1, "body");
            for (idx, stmt) in body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{}.stmt.{idx}", cell.id), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
    }
    push_line(out, indent, "}");
}

fn data_to_canonical_json(out: &mut String, section: &DataSection, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("data"), true);
    push_prop(out, indent + 1, "id", &quoted(&section.id), true);
    push_prop(out, indent + 1, "name", &quoted(&section.name), true);
    push_prop(out, indent + 1, "shape", &quoted(&section.kind), true);
    section_meta_to_canonical_json(out, &section.meta, indent + 1);
    push_prop(
        out,
        indent + 1,
        "content",
        &quoted(&section.content.join("\n")),
        false,
    );
    push_line(out, indent, "}");
}

fn blob_to_canonical_json(out: &mut String, section: &BlobSection, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("blob"), true);
    push_prop(out, indent + 1, "id", &quoted(&section.id), true);
    push_prop(out, indent + 1, "name", &quoted(&section.name), true);
    push_prop(
        out,
        indent + 1,
        "media_type",
        &quoted(&section.media_type),
        true,
    );
    push_prop(out, indent + 1, "bytes", &section.bytes.to_string(), true);
    push_prop(
        out,
        indent + 1,
        "sha256",
        &section
            .sha256
            .as_ref()
            .map(|hash| quoted(hash))
            .unwrap_or_else(|| "null".to_string()),
        true,
    );
    section_meta_to_canonical_json(out, &section.meta, indent + 1);
    match &section.payload {
        BlobPayload::Inline(lines) => {
            push_prop(out, indent + 1, "storage", &quoted("inline"), true);
            push_prop(out, indent + 1, "base64", &quoted(&lines.join("")), false);
        }
        BlobPayload::Store(path) => {
            push_prop(out, indent + 1, "storage", &quoted("store"), true);
            push_prop(out, indent + 1, "store", &quoted(path), false);
        }
    }
    push_line(out, indent, "}");
}

fn note_to_canonical_json(out: &mut String, note: &NoteNode, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("note"), true);
    push_prop(out, indent + 1, "id", &quoted(&note.id), true);
    push_prop(out, indent + 1, "name", &quoted(&note.name), true);
    push_prop(out, indent + 1, "target", &quoted(&note.target), true);
    push_prop(out, indent + 1, "author", &quoted(&note.author), true);
    push_prop(
        out,
        indent + 1,
        "created",
        &note
            .created
            .as_ref()
            .map(|value| quoted(value))
            .unwrap_or_else(|| "null".to_string()),
        true,
    );
    push_prop(
        out,
        indent + 1,
        "reply_to",
        &note
            .reply_to
            .as_ref()
            .map(|value| quoted(value))
            .unwrap_or_else(|| "null".to_string()),
        true,
    );
    push_prop(out, indent + 1, "status", &quoted(&note.status), true);
    push_prop(
        out,
        indent + 1,
        "text",
        &quoted(&note.text.join("\n")),
        false,
    );
    push_line(out, indent, "}");
}

fn capsule_to_canonical_json(out: &mut String, capsule: &Capsule, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("capsule"), true);
    push_prop(out, indent + 1, "id", &quoted(&capsule.id), true);
    push_prop(out, indent + 1, "name", &quoted(&capsule.name), true);
    push_prop(
        out,
        indent + 1,
        "language",
        &quoted(&capsule.language),
        true,
    );
    push_prop(out, indent + 1, "version", &quoted(&capsule.version), true);
    push_prop(
        out,
        indent + 1,
        "env",
        &capsule
            .env
            .as_ref()
            .map(|env| quoted(env))
            .unwrap_or_else(|| "null".to_string()),
        true,
    );
    push_prop(
        out,
        indent + 1,
        "risk_class",
        &quoted(capsule.risk_class()),
        true,
    );
    push_string_list(out, indent + 1, "effects", &capsule.effects, true);
    push_capsule_bindings(out, indent + 1, "inputs", &capsule.inputs, true);
    push_capsule_bindings(out, indent + 1, "outputs", &capsule.outputs, true);
    push_array_block_start(out, indent + 1, "deps");
    for (idx, dep) in capsule.deps.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        push_line(out, indent + 2, "{");
        push_prop(out, indent + 3, "source", &quoted(&dep.source), true);
        push_prop(
            out,
            indent + 3,
            "pinned",
            if dep.is_pinned() { "true" } else { "false" },
            false,
        );
        push_indent(out, indent + 2);
        out.push('}');
    }
    if !capsule.deps.is_empty() {
        out.push('\n');
    }
    push_line(out, indent + 1, "],");
    push_string_list(out, indent + 1, "sandbox", &capsule.sandbox, true);
    push_indent(out, indent + 1);
    out.push_str("\"bindings\": [");
    for (idx, binding) in capsule.bindings.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"name\": {}, \"mode\": {}}}",
            quoted(&binding.name),
            quoted(binding.mode.as_str())
        ));
    }
    out.push_str("],\n");
    push_array_block_start(out, indent + 1, "fixtures");
    for (idx, fixture) in capsule.fixtures.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        push_indent(out, indent + 2);
        out.push_str(&format!(
            "{{\"inputs\": [{}], \"outputs\": [{}]}}",
            fixture
                .inputs
                .iter()
                .map(|value| value.to_literal())
                .collect::<Vec<_>>()
                .join(", "),
            fixture
                .outputs
                .iter()
                .map(|value| value.to_literal())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !capsule.fixtures.is_empty() {
        out.push('\n');
    }
    push_line(out, indent + 1, "],");
    push_string_list(out, indent + 1, "code", &capsule.code, false);
    push_line(out, indent, "}");
}

fn push_string_list(out: &mut String, indent: usize, key: &str, values: &[String], trailing: bool) {
    push_indent(out, indent);
    out.push_str(&format!("\"{key}\": ["));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&quoted(value));
    }
    out.push(']');
    if trailing {
        out.push(',');
    }
    out.push('\n');
}

fn push_capsule_bindings(
    out: &mut String,
    indent: usize,
    key: &str,
    bindings: &[CapsuleBinding],
    trailing: bool,
) {
    push_indent(out, indent);
    out.push_str(&format!("\"{key}\": ["));
    for (idx, binding) in bindings.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"name\": {}, \"type\": {}}}",
            quoted(&binding.name),
            quoted(&binding.ty.to_agent())
        ));
    }
    out.push(']');
    if trailing {
        out.push(',');
    }
    out.push('\n');
}

fn struct_to_canonical_json(out: &mut String, decl: &StructDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("struct"), true);
    push_prop(out, indent + 1, "id", &quoted(&decl.id), true);
    push_prop(out, indent + 1, "name", &quoted(&decl.name), true);
    // Only for a generic struct, so every other keeps its canonical form.
    if !decl.type_params.is_empty() {
        let params = decl.type_params.iter().map(|param| quoted(param));
        let params = params.collect::<Vec<_>>().join(", ");
        push_prop(out, indent + 1, "type_params", &format!("[{params}]"), true);
    }
    push_array_block_start(out, indent + 1, "fields");
    for (idx, field) in decl.fields.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        field_to_canonical_json(out, decl, field, indent + 2);
    }
    out.push('\n');
    push_line(out, indent + 1, "],");
    push_attributes(out, indent + 1, "annotations", &decl.attrs, false);
    push_line(out, indent, "}");
}

fn field_to_canonical_json(out: &mut String, decl: &StructDecl, field: &Field, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("field"), true);
    push_prop(
        out,
        indent + 1,
        "id",
        &quoted(&format!("{}.field.{}", decl.id, field.name)),
        true,
    );
    push_prop(out, indent + 1, "name", &quoted(&field.name), true);
    push_prop(out, indent + 1, "type", &quoted(&field.ty.to_agent()), true);
    push_attributes(out, indent + 1, "annotations", &field.attrs, false);
    push_line(out, indent, "}");
}

fn function_to_canonical_json(out: &mut String, function: &FunctionDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("function"), true);
    push_prop(out, indent + 1, "id", &quoted(&function.id), true);
    push_prop(out, indent + 1, "name", &quoted(&function.name), true);
    // Emitted only for generic functions (lang.4) so monomorphic programs keep
    // their existing canonical form byte-for-byte.
    if !function.type_params.is_empty() {
        let list = function
            .type_params
            .iter()
            .map(|p| quoted(p))
            .collect::<Vec<_>>()
            .join(", ");
        push_prop(out, indent + 1, "type_params", &format!("[{list}]"), true);
    }
    if !function.type_bounds.is_empty() {
        let list = function
            .type_bounds
            .iter()
            .map(|bound| quoted(&format!("{}:{}", bound.type_param, bound.traits.join("+"))))
            .collect::<Vec<_>>()
            .join(", ");
        push_prop(out, indent + 1, "type_bounds", &format!("[{list}]"), true);
    }
    push_prop(
        out,
        indent + 1,
        "unsafe",
        if function.unsafe_fn { "true" } else { "false" },
        true,
    );
    if function.unsafe_fn {
        push_prop(
            out,
            indent + 1,
            "unsafe_region_id",
            &quoted(&format!("{}.unsafe", function.id)),
            true,
        );
    }
    push_prop(
        out,
        indent + 1,
        "return",
        &quoted(&function.ret.to_agent()),
        true,
    );
    push_array_start(out, indent + 1, "effects");
    for (idx, effect) in function.effects.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&quoted(effect));
    }
    out.push_str("],\n");
    push_array_start(out, indent + 1, "target_metadata");
    for (idx, label) in function_target_metadata(function).iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&quoted(label));
    }
    out.push_str("],\n");
    push_array_block_start(out, indent + 1, "params");
    for (idx, param) in function.params.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        param_to_canonical_json(out, function, param, indent + 2);
    }
    out.push('\n');
    push_line(out, indent + 1, "],");
    push_array_block_start(out, indent + 1, "body");
    for (idx, stmt) in function.body.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        stmt_to_canonical_json(
            out,
            stmt,
            &format!("{}.stmt.{idx}", function.id),
            indent + 2,
        );
    }
    out.push('\n');
    push_line(out, indent + 1, "],");
    push_attributes(out, indent + 1, "annotations", &function.attrs, false);
    push_line(out, indent, "}");
}

fn test_to_canonical_json(out: &mut String, test: &TestDecl, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("test"), true);
    push_prop(out, indent + 1, "id", &quoted(&test.id), true);
    push_prop(out, indent + 1, "name", &quoted(&test.name), true);
    push_prop(
        out,
        indent + 1,
        "xfail",
        if test.xfail { "true" } else { "false" },
        true,
    );
    push_array_block_start(out, indent + 1, "expectations");
    for (idx, expectation) in test.expectations.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        test_expectation_to_canonical_json(
            out,
            expectation,
            &format!("{}.expect.{idx}", test.id),
            indent + 2,
        );
    }
    out.push('\n');
    push_line(out, indent + 1, "]");
    push_line(out, indent, "}");
}

fn test_expectation_to_canonical_json(
    out: &mut String,
    expectation: &TestExpectation,
    id: &str,
    indent: usize,
) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "id", &quoted(id), true);
    match expectation {
        TestExpectation::Expr { expr } => {
            push_prop(out, indent + 1, "kind", &quoted("expect"), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        TestExpectation::Diagnostic { code } => {
            push_prop(out, indent + 1, "kind", &quoted("expect_diagnostic"), true);
            push_prop(out, indent + 1, "code", &quoted(code), false);
        }
    }
    push_line(out, indent, "}");
}

fn param_to_canonical_json(
    out: &mut String,
    function: &FunctionDecl,
    param: &Param,
    indent: usize,
) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "kind", &quoted("param"), true);
    push_prop(
        out,
        indent + 1,
        "id",
        &quoted(&format!("{}.param.{}", function.id, param.name)),
        true,
    );
    push_prop(out, indent + 1, "name", &quoted(&param.name), true);
    push_prop(out, indent + 1, "type", &quoted(&param.agent_type()), false);
    push_line(out, indent, "}");
}

/// Canonical text for a match pattern: `_` for the wildcard, otherwise the
/// variant path verbatim (`Color::Red`).
/// Canonical text for an enum variant: `Name` when data-less, `Name(Type)`
/// when it carries a payload (the agent type rendering).
pub fn variant_repr(variant: &EnumVariant) -> String {
    match &variant.payload {
        // A tuple is held as several values, `Rect(i64,i64)`.
        Some(ty) if ty.tuple_parts().is_some() => format!("{}{}", variant.name, ty.to_agent()),
        Some(ty) => format!("{}({})", variant.name, ty.to_agent()),
        None => variant.name.clone(),
    }
}

pub fn pattern_to_string(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Wildcard => "_".to_string(),
        Pattern::Literal(literal) => crate::format::format_expr(literal),
        Pattern::Variant {
            path,
            binding: Some(name),
        } if path.contains("::") && name.starts_with('$') => {
            format!("{path}{}", spell_binding(name))
        }
        Pattern::Variant {
            path,
            binding: Some(name),
        } => format!("{path}({})", spell_binding(name)),
        Pattern::Variant {
            path,
            binding: None,
        } => path.clone(),
    }
}

fn stmt_to_canonical_json(out: &mut String, stmt: &Stmt, id: &str, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "id", &quoted(id), true);
    match stmt {
        Stmt::Let { name, ty, expr } => {
            push_prop(out, indent + 1, "kind", &quoted("let"), true);
            push_prop(out, indent + 1, "name", &quoted(name), true);
            let ty = ty
                .as_ref()
                .map(Type::to_agent)
                .unwrap_or_else(|| "inferred".to_string());
            push_prop(out, indent + 1, "type", &quoted(&ty), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Stmt::Return(Some(expr)) => {
            push_prop(out, indent + 1, "kind", &quoted("return"), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Stmt::Return(None) => {
            push_prop(out, indent + 1, "kind", &quoted("return"), true);
            push_prop(out, indent + 1, "expr", "null", false);
        }
        Stmt::Break => {
            push_prop(out, indent + 1, "kind", &quoted("break"), false);
        }
        Stmt::Continue => {
            push_prop(out, indent + 1, "kind", &quoted("continue"), false);
        }
        Stmt::Require(expr) => {
            push_prop(out, indent + 1, "kind", &quoted("require"), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("if"), true);
            push_expr_prop(out, indent + 1, "cond", cond, &format!("{id}.cond"), true);
            push_array_block_start(out, indent + 1, "then_body");
            for (idx, stmt) in then_body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{id}.then.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "],");
            push_array_block_start(out, indent + 1, "else_body");
            for (idx, stmt) in else_body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{id}.else.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Stmt::For {
            var,
            var_ty,
            start,
            end,
            body,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("for"), true);
            push_prop(
                out,
                indent + 1,
                "loop_id",
                &quoted(&format!("{id}.loop")),
                true,
            );
            push_prop(out, indent + 1, "var", &quoted(var), true);
            // Present only for `for i: i64 in`, so a loop counting in
            // `usize` has the canonical form it always had.
            if let Some(var_ty) = var_ty {
                push_prop(
                    out,
                    indent + 1,
                    "var_type",
                    &quoted(&var_ty.to_agent()),
                    true,
                );
            }
            push_expr_prop(
                out,
                indent + 1,
                "start",
                start,
                &format!("{id}.start"),
                true,
            );
            push_expr_prop(out, indent + 1, "end", end, &format!("{id}.end"), true);
            push_array_block_start(out, indent + 1, "body");
            for (idx, stmt) in body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{id}.body.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Stmt::ForEach {
            key,
            var,
            iterable,
            body,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("for_each"), true);
            push_prop(
                out,
                indent + 1,
                "loop_id",
                &quoted(&format!("{id}.loop")),
                true,
            );
            // Present only for `for i, x in xs:`, so a loop with one name has
            // the canonical form it always had.
            if let Some(key) = key {
                push_prop(out, indent + 1, "key", &quoted(key), true);
            }
            push_prop(out, indent + 1, "var", &quoted(var), true);
            push_expr_prop(
                out,
                indent + 1,
                "iterable",
                iterable,
                &format!("{id}.iterable"),
                true,
            );
            push_array_block_start(out, indent + 1, "body");
            for (idx, stmt) in body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{id}.body.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Stmt::While { cond, body } => {
            push_prop(out, indent + 1, "kind", &quoted("while"), true);
            push_prop(
                out,
                indent + 1,
                "loop_id",
                &quoted(&format!("{id}.loop")),
                true,
            );
            push_expr_prop(out, indent + 1, "cond", cond, &format!("{id}.cond"), true);
            push_array_block_start(out, indent + 1, "body");
            for (idx, stmt) in body.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                stmt_to_canonical_json(out, stmt, &format!("{id}.body.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Stmt::Match {
            scrutinee,
            arms,
            if_let,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("match"), true);
            // Present only for `if let`, so a `match` has the canonical form
            // it always had.
            if *if_let {
                push_prop(out, indent + 1, "if_let", "true", true);
            }
            push_expr_prop(
                out,
                indent + 1,
                "scrutinee",
                scrutinee,
                &format!("{id}.scrutinee"),
                true,
            );
            push_array_block_start(out, indent + 1, "arms");
            for (idx, arm) in arms.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                push_line(out, indent + 2, "{");
                push_prop(
                    out,
                    indent + 3,
                    "pattern",
                    &quoted(&pattern_to_string(&arm.pattern)),
                    true,
                );
                push_array_block_start(out, indent + 3, "body");
                for (sidx, stmt) in arm.body.iter().enumerate() {
                    if sidx > 0 {
                        out.push_str(",\n");
                    }
                    stmt_to_canonical_json(
                        out,
                        stmt,
                        &format!("{id}.arm.{idx}.{sidx}"),
                        indent + 4,
                    );
                }
                out.push('\n');
                push_line(out, indent + 3, "]");
                push_line(out, indent + 2, "}");
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Stmt::Assign {
            target,
            expr,
            compound,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("assign"), true);
            if *compound {
                push_prop(out, indent + 1, "compound", "true", true);
            }
            push_expr_prop(
                out,
                indent + 1,
                "target",
                target,
                &format!("{id}.target"),
                true,
            );
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Stmt::Expr(expr) => {
            push_prop(out, indent + 1, "kind", &quoted("expr"), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Stmt::Asm(asm) => {
            push_prop(out, indent + 1, "kind", &quoted("asm"), true);
            push_prop(
                out,
                indent + 1,
                "asm_id",
                &quoted(&format!("{id}.asm")),
                true,
            );
            asm_to_canonical_json(out, asm, indent + 1, false);
        }
    }
    push_line(out, indent, "}");
}

fn asm_to_canonical_json(out: &mut String, asm: &AsmBlock, indent: usize, trailing: bool) {
    push_line(out, indent, "\"asm\": {");
    push_prop(out, indent + 1, "target", &quoted(&asm.target), true);
    push_bindings(out, indent + 1, "inputs", &asm.inputs, true);
    push_bindings(out, indent + 1, "outputs", &asm.outputs, true);
    push_string_array(out, indent + 1, "clobbers", &asm.clobbers, true);
    push_ops(out, indent + 1, &asm.ops, false);
    if trailing {
        push_line(out, indent, "},");
    } else {
        push_line(out, indent, "}");
    }
}

fn expr_to_canonical_json(out: &mut String, expr: &Expr, id: &str, indent: usize) {
    push_line(out, indent, "{");
    push_prop(out, indent + 1, "id", &quoted(id), true);
    match expr {
        Expr::Int(value) => {
            push_prop(out, indent + 1, "kind", &quoted("int"), true);
            push_prop(out, indent + 1, "value", &value.to_string(), false);
        }
        Expr::Float(value) => {
            push_prop(out, indent + 1, "kind", &quoted("float"), true);
            push_prop(out, indent + 1, "value", &canonical_float(*value), false);
        }
        Expr::Bool(value) => {
            push_prop(out, indent + 1, "kind", &quoted("bool"), true);
            push_prop(
                out,
                indent + 1,
                "value",
                if *value { "true" } else { "false" },
                false,
            );
        }
        Expr::String(value) => {
            push_prop(out, indent + 1, "kind", &quoted("string"), true);
            push_prop(out, indent + 1, "value", &quoted(value), false);
        }
        Expr::Var(name) => {
            push_prop(out, indent + 1, "kind", &quoted("var"), true);
            push_prop(out, indent + 1, "name", &quoted(name), false);
        }
        Expr::TraitConst {
            trait_name,
            name,
            for_type,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("trait_const"), true);
            push_prop(out, indent + 1, "trait", &quoted(trait_name), true);
            push_prop(out, indent + 1, "name", &quoted(name), true);
            push_prop(
                out,
                indent + 1,
                "for_type",
                &quoted(&for_type.to_agent()),
                false,
            );
        }
        Expr::Unary { op, expr } => {
            push_prop(out, indent + 1, "kind", &quoted("unary"), true);
            push_prop(out, indent + 1, "op", &quoted(op), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Expr::Try(expr) => {
            push_prop(out, indent + 1, "kind", &quoted("try"), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Expr::Binary { op, left, right } => {
            push_prop(out, indent + 1, "kind", &quoted("binary"), true);
            push_prop(out, indent + 1, "op", &quoted(op), true);
            push_expr_prop(out, indent + 1, "left", left, &format!("{id}.left"), true);
            push_expr_prop(
                out,
                indent + 1,
                "right",
                right,
                &format!("{id}.right"),
                false,
            );
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("conditional"), true);
            push_expr_prop(out, indent + 1, "cond", cond, &format!("{id}.cond"), true);
            push_expr_prop(
                out,
                indent + 1,
                "then",
                then_value,
                &format!("{id}.then"),
                true,
            );
            push_expr_prop(
                out,
                indent + 1,
                "else",
                else_value,
                &format!("{id}.else"),
                false,
            );
        }
        Expr::Array(items) => {
            push_prop(out, indent + 1, "kind", &quoted("array"), true);
            push_array_block_start(out, indent + 1, "items");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                expr_to_canonical_json(out, item, &format!("{id}.item.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Expr::FormatString {
            texts,
            values,
            specs,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("format_string"), true);
            let texts = texts.iter().map(|text| quoted(text)).collect::<Vec<_>>();
            push_prop(
                out,
                indent + 1,
                "texts",
                &format!("[{}]", texts.join(", ")),
                true,
            );
            // Present only when a value has a spec, so a format string
            // without one has the canonical form it always had.
            if specs.iter().any(|spec| !spec.is_empty()) {
                let specs = specs.iter().map(|spec| quoted(spec)).collect::<Vec<_>>();
                push_prop(
                    out,
                    indent + 1,
                    "specs",
                    &format!("[{}]", specs.join(", ")),
                    true,
                );
            }
            push_array_block_start(out, indent + 1, "values");
            for (idx, value) in values.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                expr_to_canonical_json(out, value, &format!("{id}.value.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Expr::Call {
            name,
            args,
            method,
            labels,
        } => {
            push_prop(out, indent + 1, "kind", &quoted("call"), true);
            push_prop(out, indent + 1, "name", &quoted(name), true);
            // Emitted only for the method form, so every call written the
            // older way keeps its canonical form.
            if *method {
                push_prop(out, indent + 1, "method", "true", true);
            }
            // Likewise only when an argument is labelled: one entry per
            // argument, `null` where there is no label.
            if !labels.is_empty() {
                let labels = labels
                    .iter()
                    .map(|label| {
                        label
                            .as_deref()
                            .map(quoted)
                            .unwrap_or_else(|| "null".into())
                    })
                    .collect::<Vec<_>>();
                push_prop(
                    out,
                    indent + 1,
                    "labels",
                    &format!("[{}]", labels.join(", ")),
                    true,
                );
            }
            push_array_block_start(out, indent + 1, "args");
            for (idx, arg) in args.iter().enumerate() {
                if idx > 0 {
                    out.push_str(",\n");
                }
                expr_to_canonical_json(out, arg, &format!("{id}.arg.{idx}"), indent + 2);
            }
            out.push('\n');
            push_line(out, indent + 1, "]");
        }
        Expr::Cast { ty, expr } => {
            push_prop(out, indent + 1, "kind", &quoted("cast"), true);
            push_prop(out, indent + 1, "type", &quoted(&ty.to_agent()), true);
            push_expr_prop(out, indent + 1, "expr", expr, &format!("{id}.expr"), false);
        }
        Expr::Field { base, field } => {
            push_prop(out, indent + 1, "kind", &quoted("field"), true);
            push_prop(out, indent + 1, "field", &quoted(field), true);
            push_expr_prop(out, indent + 1, "base", base, &format!("{id}.base"), false);
        }
        Expr::Index { base, index } => {
            push_prop(out, indent + 1, "kind", &quoted("index"), true);
            push_expr_prop(out, indent + 1, "base", base, &format!("{id}.base"), true);
            push_expr_prop(
                out,
                indent + 1,
                "index",
                index,
                &format!("{id}.index"),
                false,
            );
        }
        Expr::SliceRange { base, start, end } => {
            push_prop(out, indent + 1, "kind", &quoted("slice_range"), true);
            push_expr_prop(out, indent + 1, "base", base, &format!("{id}.base"), true);
            push_expr_prop(
                out,
                indent + 1,
                "start",
                start,
                &format!("{id}.start"),
                true,
            );
            push_expr_prop(out, indent + 1, "end", end, &format!("{id}.end"), false);
        }
        Expr::Lambda { params, body } => {
            push_prop(out, indent + 1, "kind", &quoted("lambda"), true);
            let params_json = params
                .iter()
                .map(|param| {
                    format!(
                        "{{\"name\": {}, \"type\": {}}}",
                        quoted(&param.name),
                        quoted(&param.agent_type())
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            push_prop(out, indent + 1, "params", &format!("[{params_json}]"), true);
            push_expr_prop(out, indent + 1, "body", body, &format!("{id}.body"), false);
        }
    }
    push_line(out, indent, "}");
}

fn push_expr_prop(
    out: &mut String,
    indent: usize,
    key: &str,
    expr: &Expr,
    id: &str,
    trailing: bool,
) {
    push_line(out, indent, &format!("\"{key}\": "));
    let suffix_start = out.len().saturating_sub(1);
    out.truncate(suffix_start);
    expr_to_canonical_json(out, expr, id, indent);
    if trailing {
        out.push(',');
    }
    out.push('\n');
}

fn push_bindings(
    out: &mut String,
    indent: usize,
    key: &str,
    bindings: &[AsmBinding],
    trailing: bool,
) {
    push_array_start(out, indent, key);
    for (idx, binding) in bindings.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"register\":\"{}\",\"value\":\"{}\"}}",
            escape(&binding.register),
            escape(&binding.value)
        ));
    }
    if trailing {
        out.push_str("],\n");
    } else {
        out.push(']');
    }
}

fn push_string_array(
    out: &mut String,
    indent: usize,
    key: &str,
    values: &[String],
    trailing: bool,
) {
    push_array_start(out, indent, key);
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&quoted(value));
    }
    if trailing {
        out.push_str("],\n");
    } else {
        out.push(']');
    }
}

fn push_ops(out: &mut String, indent: usize, ops: &[Vec<String>], trailing: bool) {
    push_array_start(out, indent, "ops");
    for (idx, op) in ops.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push('[');
        for (part_idx, part) in op.iter().enumerate() {
            if part_idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&quoted(part));
        }
        out.push(']');
    }
    if trailing {
        out.push_str("],\n");
    } else {
        out.push_str("]\n");
    }
}

fn push_empty_array(out: &mut String, indent: usize, key: &str, trailing: bool) {
    push_prop(out, indent, key, "[]", trailing);
}

fn push_attributes(
    out: &mut String,
    indent: usize,
    key: &str,
    attrs: &[Attribute],
    trailing: bool,
) {
    if attrs.is_empty() {
        push_empty_array(out, indent, key, trailing);
        return;
    }
    push_array_block_start(out, indent, key);
    for (idx, attr) in attrs.iter().enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        push_line(out, indent + 1, "{");
        push_prop(out, indent + 2, "kind", &quoted("attribute"), true);
        push_prop(out, indent + 2, "name", &quoted(&attr.name), true);
        push_array_start(out, indent + 2, "args");
        for (arg_idx, arg) in attr.args.iter().enumerate() {
            if arg_idx > 0 {
                out.push_str(", ");
            }
            out.push_str(&quoted(arg));
        }
        out.push_str("]\n");
        push_line(out, indent + 1, "}");
    }
    out.push('\n');
    push_indent(out, indent);
    out.push(']');
    if trailing {
        out.push(',');
    }
    out.push('\n');
}

fn attributes_to_json_inline(attrs: &[Attribute]) -> String {
    if attrs.is_empty() {
        return "[]".to_string();
    }
    let values = attrs
        .iter()
        .map(|attr| {
            let args = attr.args.iter().map(|arg| quoted(arg)).collect::<Vec<_>>();
            format!(
                "{{\"kind\":\"attribute\",\"name\":{},\"args\":[{}]}}",
                quoted(&attr.name),
                args.join(",")
            )
        })
        .collect::<Vec<_>>();
    format!("[{}]", values.join(","))
}

fn push_array_start(out: &mut String, indent: usize, key: &str) {
    push_indent(out, indent);
    out.push_str(&format!("\"{key}\": ["));
}

fn push_array_block_start(out: &mut String, indent: usize, key: &str) {
    push_array_start(out, indent, key);
    out.push('\n');
}

fn push_prop(out: &mut String, indent: usize, key: &str, value: &str, trailing: bool) {
    push_indent(out, indent);
    out.push_str(&format!("\"{key}\": {value}"));
    if trailing {
        out.push(',');
    }
    out.push('\n');
}

fn push_line(out: &mut String, indent: usize, line: &str) {
    push_indent(out, indent);
    out.push_str(line);
    out.push('\n');
}

fn push_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

/// The arguments of a call as written, `x: 1, y: 2`, given how to spell each
/// value. `labels` is empty, or has one entry per argument.
pub fn spell_call_args(
    args: &[Expr],
    labels: &[Option<String>],
    spell: impl Fn(&Expr) -> String,
) -> String {
    args.iter()
        .enumerate()
        .map(|(idx, arg)| match labels.get(idx) {
            Some(Some(label)) => format!("{label}: {}", spell(arg)),
            _ => spell(arg),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The source spelling of an interpolated string, `f"total: {sum}"`, given
/// how to spell each value. Braces in the text are doubled so they read as
/// text, and the escapes of a plain string literal apply.
/// One character of a string literal as source spells it: the quote, the
/// backslash, and control characters are escaped, so a literal never holds a
/// raw line break or an invisible character.
pub fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        '\0' => out.push_str("\\0"),
        other if other.is_control() => out.push_str(&format!("\\u{{{:x}}}", other as u32)),
        other => out.push(other),
    }
}

pub fn format_string_source(
    texts: &[String],
    values: &[Expr],
    specs: &[String],
    spell: impl Fn(&Expr) -> String,
) -> String {
    let mut out = String::from("f\"");
    for (idx, text) in texts.iter().enumerate() {
        for ch in text.chars() {
            match ch {
                '{' => out.push_str("{{"),
                '}' => out.push_str("}}"),
                other => push_escaped_char(&mut out, other),
            }
        }
        if let Some(value) = values.get(idx) {
            out.push('{');
            out.push_str(&spell(value));
            if let Some(spec) = specs.get(idx).filter(|spec| !spec.is_empty()) {
                out.push(':');
                out.push_str(spec);
            }
            out.push('}');
        }
    }
    out.push('"');
    out
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", escape(value))
}

fn canonical_float(value: f64) -> String {
    let mut text = value.to_string();
    if !text.contains('.') {
        text.push_str(".0");
    }
    text
}

fn expr_to_inline_text(expr: &Expr) -> String {
    match expr {
        Expr::Int(value) => value.to_string(),
        Expr::Float(value) => canonical_float(*value),
        Expr::Bool(value) => value.to_string(),
        Expr::String(value) => quoted(value),
        Expr::Var(name) => name.clone(),
        Expr::TraitConst {
            trait_name,
            name,
            for_type,
        } => format!("{trait_name}::{name}[{}]", for_type.to_agent()),
        Expr::Unary { op, expr } => format!("{op}{}", expr_to_inline_text(expr)),
        Expr::Try(expr) => match expr.as_ref() {
            Expr::Unary { .. }
            | Expr::Binary { .. }
            | Expr::Lambda { .. }
            | Expr::Conditional { .. } => {
                format!("({})?", expr_to_inline_text(expr))
            }
            _ => format!("{}?", expr_to_inline_text(expr)),
        },
        Expr::Binary { op, left, right } => {
            format!(
                "{} {op} {}",
                expr_to_inline_text(left),
                expr_to_inline_text(right)
            )
        }
        Expr::Conditional {
            cond,
            then_value,
            else_value,
        } => format!(
            "({} if {} else {})",
            expr_to_inline_text(then_value),
            expr_to_inline_text(cond),
            expr_to_inline_text(else_value)
        ),
        Expr::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(expr_to_inline_text)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::FormatString {
            texts,
            values,
            specs,
        } => format_string_source(texts, values, specs, expr_to_inline_text),
        Expr::Call {
            name,
            args,
            method,
            labels,
        } => match args.split_first() {
            Some((receiver, rest)) if *method => format!(
                "{}.{name}({})",
                expr_to_inline_text(receiver),
                spell_call_args(rest, labels.get(1..).unwrap_or(&[]), expr_to_inline_text)
            ),
            _ => format!(
                "{name}({})",
                spell_call_args(args, labels, expr_to_inline_text)
            ),
        },
        Expr::Cast { ty, expr } => format!("{}({})", ty.to_agent(), expr_to_inline_text(expr)),
        Expr::Field { base, field } => format!("{}.{}", expr_to_inline_text(base), field),
        Expr::Index { base, index } => {
            format!(
                "{}[{}]",
                expr_to_inline_text(base),
                expr_to_inline_text(index)
            )
        }
        Expr::SliceRange { base, start, end } => format!(
            "{}[{} .. {}]",
            expr_to_inline_text(base),
            expr_to_inline_text(start),
            expr_to_inline_text(end)
        ),
        Expr::Lambda { params, body } => format!(
            "|{}| {}",
            params
                .iter()
                .map(|param| format!("{}: {}", param.name, param.agent_type()))
                .collect::<Vec<_>>()
                .join(", "),
            expr_to_inline_text(body)
        ),
    }
}

fn node_safe_name(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

use crate::json::escape;
