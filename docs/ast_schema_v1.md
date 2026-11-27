# Forgentex AST Schema v1

The v1 canonical AST is the compiler contract used for semantic equality,
roundtripping, node IDs, and agent tooling.

Canonical AST output is available through:

```powershell
fgx ast <file> --canonical
```

The root object always contains:

```json
{
  "schema": "forgentex.ast.v1",
  "items": []
}
```

## Item Kinds

```text
Item
  Struct
  Enum
  Trait
  TraitImpl
  Function
  Test
  Capsule
  Share
  Pipeline
  Data      // a carried text payload
  Blob      // a carried byte payload
  Note      // a remark on any node
  Cell      // a notebook cell: prose, or code run in the file's session
```

A `cell` item has an `id` (`@cell.<name>`), a `name`, and a `cell_kind`. A
`markdown` cell carries its prose as `text`; a `code` cell carries `effects`
and a `body` of statements whose ids end in `.stmt.<n>`, as a function's do.
See [notebooks](notebooks.md).

Every item carries a canonical `id` — `@function.total`, `@data.sales`,
`@note.n1` — which is the address `fgx context`, `fgx map`, a semantic patch
target, and a `NODE_HASH` precondition all use.

Authored pipeline graphs use this canonical item shape:

```json
{
  "kind": "pipeline",
  "id": "@pipeline.preview",
  "name": "preview",
  "stages": ["produce", "consume"],
  "edges": [
    {"from": "produce", "to": "consume", "share": "middle"}
  ],
  "annotations": []
}
```

The stage array preserves the authored ready-node tie-break order. Edges
preserve source order and bind producer, consumer, and shared value explicitly.

Carried sections use three canonical item shapes. They are part of the
canonical AST rather than a side channel, so a round-trip that dropped one fails
instead of comparing equal:

```json
{
  "kind": "data",
  "id": "@data.sales",
  "name": "sales",
  "shape": "csv",
  "meta": {
    "created": "2026-09-20T09:00:00Z",
    "created_by": "human:viktor",
    "modified": "2026-09-21T08:00:00Z",
    "modified_by": "agent:claude-opus-5"
  },
  "content": "region,units\nnorth,120"
}
{
  "kind": "blob",
  "id": "@blob.logo",
  "name": "logo",
  "media_type": "image/png",
  "bytes": 6,
  "sha256": "c3ab8ff1…",
  "meta": {"created": null, "created_by": null, "modified": null, "modified_by": null},
  "storage": "inline",
  "base64": "Zm9vYmFy"
}
{
  "kind": "note",
  "id": "@note.n1",
  "name": "n1",
  "target": "@data.sales",
  "author": "agent:claude-opus-5",
  "created": "2026-09-20T10:20:00Z",
  "reply_to": null,
  "status": "open",
  "text": "North looks doubled after the Q3 import."
}
```

A payload appears as one string with `\n` separators rather than an array of
lines, because the payload is the value: two files that differ by a line break
are different data. A store-backed blob carries `"storage": "store"` with a
`path` in place of `base64`, and its `sha256` is mandatory there, since the bytes
live outside the file.

User-defined interfaces use two canonical item shapes:

```json
{"kind":"trait","id":"@trait.Stable","name":"Stable","methods":[],"constants":[],"associated_types":[],"annotations":[]}
{"kind":"trait_impl","id":"@impl.Stable.i32","trait":"Stable","for_type":"i32","methods":[],"constants":[],"associated_types":[],"annotations":[]}
```

Generic impls additionally emit `"type_params":["T"]` and optional bound
strings such as `"type_bounds":["T:Eq"]`. These fields are omitted for concrete
impls. Generic impls may carry the same method, constant, and associated-type
entries as concrete impls; item types retain their symbolic impl parameters.

Standalone associated-type projections reuse the canonical generic type string
shape: `Extract::Item[T]` or `Extract::Item[Vec[i32]]`. The qualified name is
the trait plus associated item and the single bracket argument is the projected
subject type, so this slice adds no AST node or schema field.

Generic function values also reuse canonical generic type strings. A leading
`forall[...]` marker records ordered binders and optional bounds, for example
`Fn[forall[T:Eq],T,T,bool]`; a final `effects[...]` marker remains optional.
The marker is part of the existing `Type::Generic` representation, so no schema
field is added.

Traits may additionally contain canonical method strings such as
`measure(Self)->i32`; impls map them to top-level functions as
`measure=measure_i32`. Associated constant contracts use `max:Self`; impl values
use `max=21`. Method bodies remain ordinary checked functions, while associated
constants are restricted to literal constant expressions. Associated type
contracts use `Item`; impl bindings use `Item=i32`, and trait contracts refer to
them as `Self::Item`.

A default method appends its pure backing function to the canonical signature,
for example `normalize(Self)->Self=identity`. Concrete impl mappings override
the default.

Struct fields:

```json
{
  "kind": "struct",
  "id": "@struct.Name",
  "name": "Name",
  "fields": [],
  "annotations": []
}
```

Function fields:

```json
{
  "kind": "function",
  "id": "@function.name",
  "name": "name",
  "type_params": ["T"],
  "type_bounds": ["T:Eq"],
  "unsafe": false,
  "return": "void",
  "effects": [],
  "target_metadata": [],
  "params": [],
  "body": [],
  "annotations": []
}
```

`effects` is the explicit capability list attached to the function declaration.
Source formatters preserve the function's effect list in declaration order.
`type_params` and `type_bounds` are emitted only for generic functions. Bounds
use canonical `Parameter:Trait+Trait` strings; slice 5a recognizes `Eq`.
`target_metadata` is derived metadata for target-aware tooling. It includes
labels such as `cpu.avx2` and `target.x86_64` from declared effects and
structured assembly blocks.

Unsafe functions also include:

```json
{
  "unsafe_region_id": "@function.name.unsafe"
}
```

## Statement Kinds

```text
let
return
require
if
for
for_each
while
match
assign
break
continue
expr
asm
```

Every statement has an `id`. Nested statements derive IDs from their containing
statement path.

Examples:

```text
@function.mix_samples.stmt.0
@function.mix_samples.stmt.2.body.0
@function.mix_samples.stmt.2.body.1
```

Loops additionally expose:

```text
@function.name.stmt.N.loop
```

A `for_each` statement walks a collection, `for x in xs:`, with `var`, an
`iterable` child expression whose id ends in `.iterable`, and a `body`. The
iterable is a `Vec[T]`, a fixed `[T; N]`, or a lent `&[T]`; it is evaluated
once, before the first iteration, and the loop variable is bound to each
element the way `xs[i]` would bind it. It is a statement of its own rather than
an index loop, so the canonical form records what was written.

Assembly statements additionally expose:

```text
@function.name.stmt.N.asm
```

## Expression Kinds

```text
int
float
bool
string
var
unary
binary
call
cast
field
index
slice_range
trait_const
lambda
array
format_string
try
conditional
```

Every expression has an `id` derived from the containing statement and expression
role:

```text
@function.mix_samples.stmt.0.expr
@function.mix_samples.stmt.2.cond.left
@function.mix_samples.stmt.2.body.0.expr.arg.1
```

An `array` expression is a list literal, `[a, b, c]`, with an `items` array of
child expressions whose ids end in `.item.<n>`. Its type comes from context: a
`Vec[T]` binding, a fixed `[T; N]` whose length must match, or a lent `&[T]`;
with no context it is a `Vec[T]`. Adding it is additive under the compatibility
rules: a reader that does not know the kind still parses the document.

A `conditional` expression, `a if cond else b`, has `cond`, `then`, and `else`
children whose ids end in `.cond`, `.then`, and `.else`.

A `try` expression, `x?`, has one `expr` child whose id ends in `.expr`: the
`Option` or `Result` whose payload it yields, or whose `None` or `Err` the
enclosing function returns.

A `format_string` expression, `f"total: {sum}"`, has a `texts` array of
strings and a `values` array of child expressions whose ids end in
`.value.<n>`. `texts` always has one more entry than `values` — the text before
each value and the text after the last — so `f"{a}{b}"` has three empty texts.
Braces in a text are the characters themselves; doubling them is only how the
source spells them.

A `call` expression has a `name` and an `args` array whose ids end in
`.arg.<n>`. A call written in method form, `xs.push(x)`, is the same call as
`push(xs, x)`: the receiver is `arg.0`, and the call additionally carries
`"method": true` so that it prints back as written. A call written the other
way carries no `method` field, so documents written before the field existed
are unchanged. A call with a labelled argument carries `labels`, one entry per
argument — the label, or `null` — and a call without one carries no `labels`
field. A label names the parameter at its position; it never reorders `args`.

An `index` expression has `base` and `index` children. A `slice_range`
expression has `base`, `start`, and `end` children and represents a half-open
borrowed-slice projection.

## Types

Types are serialized in canonical agent form:

```text
bool
u8 u16 u32 u64 usize
i8 i16 i32 i64 isize
f32 f64
str
void
Name
Name[T]
Name[T,E]
vec[T,N]
mask[N]
[T;N]
&[T]
&mut[T]
*constT
*mutT
```

`Option[T]`, `Result[T,E]`, portable SIMD types such as `vec[i16,8]` and
`mask[8]`, and other named generic types serialize through the `Name[...]`
form. Arrays serialize without spaces in canonical form, for example `[u8;4]`.

## Annotations

Every declaration-level canonical node reserves an `annotations` array. V1 does
not preserve comments yet. Stage 14 uses this array for parsed layout and ABI
attributes.

Future annotations will have this shape:

```json
{
  "kind": "review",
  "name": "risk",
  "payload": "abi-change",
  "target": "@function.decode"
}
```

Parsed attributes have this shape:

```json
{
  "kind": "attribute",
  "name": "repr",
  "args": ["C"]
}
```

## Compatibility Rules

- The `schema` field changes when the canonical AST contract changes.
- New item kinds are additive: a reader that does not know `data`, `blob`, or
  `note` still parses the document, and the fields of the kinds it does know are
  unchanged. Removing or renaming a kind or a field would not be.
- Field order in canonical output is stable.
- Formatter changes must not change canonical AST unless program semantics change.
- Roundtrip equality is based on canonical AST serialization.
