# Forgentex Human Grammar v1

This is the formal v1 grammar contract for `.fgx`, the human review syntax.
The current parser implements the v0 subset of this grammar.

Notation:

- Literal tokens are quoted.
- `*` means zero or more.
- `+` means one or more.
- `?` means optional.
- Newlines and indentation are significant in block structure.

## File

```text
file        ::= blank_line* (elide_decl blank_line*)? item (blank_line+ item)* blank_line*
elide_decl  ::= "@elide(" ident ("," ident)* ")" newline   # the kinds: let_types
item        ::= attribute* (const_decl | struct_decl | enum_decl | trait_decl | trait_impl
              | function_decl | test_decl | capsule_decl | share_decl
              | pipeline_decl | data_decl | blob_decl | note_decl)
blank_line  ::= newline
```

A file that leaves something out says so at its top, before its first item:
`@elide(let_types)` (`ELIDE let_types` in `.fgai`). Under `let_types` a
`let` may leave out its type when its initializer's type is concrete,
`let n = norm(p)`; an untyped literal or an empty list says no type, so its
binding keeps its own. The parser puts every such type back, so the checker,
the interpreter, the backends, and the canonical form see the explicit
program, and the declaration is not part of it. `fgx fmt` writes a file in
the style it declares, `--explicit` writes everything, and `--elide
let_types` converts a file. See the [design charter](design_charter.md).

## Declarations

A type parameter's bound says what its values can do. A bound is a trait the
program declares, `Eq`, or one of the closed bounds the built-ins use:
`Show` (shown in a format string), `Ord` (ordered by `<`, `>`, `<=`, `>=`,
and shown), and `Num` (computed by `+ - * / %`, ordered, and shown). So
`fn largest[T: Ord](xs: Vec[T]) -> T` compares its elements, and a call with
a type the bound does not admit is `trait_bound_not_satisfied` where it is
made. An operator takes two values of the parameter and gives one, so a
literal is not a `T`. Native code gets one copy of the function per type it
is called with.

A const names a value known before the program runs: `const LIMIT: i64 = 10`.
Its type is written and is an integer, a float, a bool, or `str`; its value is
made of literals, other consts, operators, casts, and conditionals
(`const TWICE: i64 = LIMIT * 2`), with no cycle. Any function reads it by name,
and nothing takes its name: no other const, function, parameter, `let`, loop
name, or match payload. It is never assigned. Consts in a row are one block,
written without blank lines between them, and native code reads each as its
value at its width, `i64(10)`.

```text
attribute   ::= "@" ident ("(" attr_args? ")")? newline
attr_args   ::= attr_arg ("," attr_arg)*
attr_arg    ::= ident | int_literal | string_literal

struct_decl ::= "struct" ident ("[" ident ("," ident)* "]")? ":" newline indent field+ dedent
field       ::= attribute* ident ":" type newline

trait_decl  ::= "trait" ident ":" newline (indent trait_item+ dedent)?
trait_item  ::= trait_requirement | trait_const_requirement | trait_type_requirement
trait_requirement ::= "requires" ident "(" params? ")" return_type ("default" ident)? newline
trait_const_requirement ::= "requires" "const" ident ":" type newline
trait_type_requirement ::= "requires" "type" ident newline
trait_impl  ::= "impl" type_params? ident "for" type ":" newline (indent impl_item+ dedent)?
impl_item   ::= method_binding | const_binding | type_binding
method_binding ::= ident "=" ident newline
const_binding ::= "const" ident "=" const_expr newline
type_binding ::= "type" ident "=" type newline

function_decl ::= unsafe_marker? "fn" ident type_params? "(" params? ")" return_type? effects? ":" newline block
unsafe_marker ::= "unsafe"
type_params ::= "[" type_param ("," type_param)* "]"
type_param  ::= ident (":" trait_bound ("+" trait_bound)*)?
trait_bound ::= ident
params      ::= param ("," param)*
param       ::= ident ":" type
return_type ::= "->" type
effects     ::= "effects" "[" effect ("," effect)* "]"
effect      ::= ident ("." ident)*

pipeline_decl ::= "pipeline" ident ":" newline indent pipeline_stage+ pipeline_edge* dedent
pipeline_stage ::= "stage" ident newline
pipeline_edge ::= "edge" ident "->" ident "via" ident newline

enum_decl   ::= "enum" ident ":" newline indent variant+ dedent
variant     ::= ident ("(" type ("," type)* ")")? newline

test_decl   ::= "xfail"? "test" string_literal ":" newline indent expectation+ dedent
expectation ::= "expect" expr newline | "expect_diagnostic" ident newline

share_decl  ::= "share" ident ":" type ("=" literal)? newline

const_decl  ::= "const" ident ":" type "=" expr newline

capsule_decl ::= "foreign" ident ident "version" string_literal capsule_env? effects? ":"
                 newline indent capsule_item* "code" ":" newline verbatim_block dedent
capsule_env ::= "env" string_literal
capsule_item ::= "input" ident ":" type newline
              | "output" ident ":" type newline
              | "dep" string_literal newline
              | "sandbox" string_literal newline
              | "bind" ident share_mode newline
              | "mock" literal_list "->" literal_list newline
share_mode  ::= "read" | "move" | "update" | "rw"
literal_list ::= literal ("," literal)*
```

A `verbatim_block` is an indented run of lines carried exactly as authored: the
formatter returns them unchanged, because a foreign body or a data payload that
gained a space would be corrupted rather than reformatted.

Resource limits are `sandbox` rules rather than separate syntax, for example
`sandbox "limit.wall_ms 1000"`.

## Carried sections

A file may carry the data it reads, the bytes it ships, and remarks about any
node, as ordinary items. See
[the project filesystem](project_filesystem.md) for what the toolchain does
with them.

```text
data_decl   ::= "data" ident shape ":" newline
                indent section_meta "content" ":" newline verbatim_block dedent
shape       ::= ident                        // csv, json, yaml, xml, sql, md, txt, …

blob_decl   ::= "blob" ident media_type ":" newline
                indent section_meta "bytes" int_literal ("sha256" string_literal)?
                blob_payload dedent
media_type  ::= ident "/" ident              // image/png, audio/wav, …
blob_payload ::= "inline" ":" newline verbatim_block | "store" string_literal newline

note_decl   ::= "note" ident "on" string_literal ":" newline
                indent "by" string_literal ("created" string_literal)?
                ("reply-to" string_literal)? "status" string_literal
                "text" ":" newline verbatim_block dedent

section_meta ::= ("created" string_literal ("by" string_literal)?)?
                 ("modified" string_literal ("by" string_literal)?)?
```

```fgx
data sales csv:
    created "2026-09-20T09:00:00Z" by "human:viktor"
    modified "2026-09-21T08:00:00Z" by "agent:claude-opus-5"
    content:
        region,units
        north,120

blob logo image/png:
    bytes 6
    sha256 "c3ab8ff13720e8ad9047dd39466b3c8974e592c2fa383d4a3960714caef0c4f2"
    inline:
        Zm9vYmFy

note n1 on "@data.sales":
    by "agent:claude-opus-5"
    created "2026-09-20T10:20:00Z"
    status "open"
    text:
        North looks doubled after the Q3 import.
```

Timestamps are fixed-width UTC (`YYYY-MM-DDTHH:MM:SSZ`) so they sort as text;
anything else is rejected with `section_timestamp_invalid`. An author is
`agent:<name>` or `human:<name>`, which is what lets a reader separate a file's
machine-written remarks from its human ones. A `status` is `open` or `resolved`.
An `inline` payload is base64 and may be at most 256 KB; larger payloads live in
the content-addressed store and must declare a `sha256`.

A pipeline declaration is an authored deterministic graph manifest. Live
execution requires its complete stage/edge set to match capsule share bindings;
its stage order breaks ties between independent ready nodes.

If `return_type` is omitted, the return type is `void`.

## Notebook Cells

```text
cell_item   ::= "cell" ident ("markdown" | effects_clause?) ":" newline block
```

A file with cells is a notebook; see [notebooks](notebooks.md).

## Statements

A line with a bracket still open, `(`, `[`, or `{`, goes on in the lines
indented deeper than it, up to the one that closes it, which may sit at the
line's own indentation (`]`). So a long list, map, call, or condition is
written one entry per line, with a trailing comma if wanted; the formatter
prints it on one line. A bracket left open is reported on its own line. A
bracket inside a string, and a region carried verbatim such as a capsule's
`code:`, never continues a line.

```text
block       ::= indent stmt+ dedent
stmt        ::= let_stmt
             | return_stmt
             | require_stmt
             | if_stmt
             | while_stmt
             | for_stmt
             | match_stmt
             | "break" newline
             | "continue" newline
             | assign_stmt
             | asm_block
             | expr_stmt

let_stmt    ::= "let" binding type_annotation? "=" expr newline
binding     ::= ident | "(" ident ("," ident)+ ")"   # a name, or one for each part of a tuple
type_annotation ::= ":" type

return_stmt ::= "return" expr? newline
require_stmt ::= "require" expr newline

if_stmt     ::= "if" expr ":" newline block
                ("else" "if" expr ":" newline block)*
                ("else" ":" newline block)?
             | "if" "let" pattern "=" expr ":" newline block
                ("else" ":" newline block)?
while_stmt  ::= "while" expr ":" newline block
for_stmt    ::= "for" ident (":" type)? "in" expr ".." expr ":" newline block
             | "for" (ident ",")? binding "in" expr ":" newline block
match_stmt  ::= "match" expr ":" newline indent match_arm+ dedent
match_arm   ::= "case" pattern ":" newline block
pattern     ::= "_"
              | int_literal | "-" int_literal | string_literal | bool_literal
              | ("Some" | "Ok" | "Err") ("(" binding ")")? | "None"
              | variant_path ("(" ident ("," ident)* ")")?

assign_stmt ::= place assign_op expr newline
assign_op   ::= "=" | "+=" | "-=" | "*=" | "/=" | "%="
              | "&=" | "|=" | "^=" | "<<=" | ">>="
expr_stmt   ::= expr newline
place       ::= ident | place "." ident | place "[" expr "]"
```

A place is a variable, a field of a place, or an element of a place, in any
combination: `count`, `point.x`, `grid[row][col]`, `bag.items[0].name`. A value
is stored through a list only if this code may change that list — a `Vec`, a
`&mut [T]`, or a mutable pointer — at every element step on the way, so
`rows[0].name = x` needs `rows` to be changeable just as `rows[0] = r` does
(`immutable_write`). The built-ins that change their first argument (`push`,
`pop`, `map_set`, `map_remove`) take a place too: `bag.items.push(x)`.

`place op= value` is `place = place op value` with the place evaluated once:
`hist[bucket(v)] += 1` calls `bucket` once. The arithmetic is checked at the
place's type, as it is written out in full. The formatter keeps the form that
was written, and the two are different programs to a node hash.

`break` leaves the nearest enclosing loop and `continue` starts its next
iteration; outside a loop each is an error.

`match` takes apart an enum by its variants, an `Option` by `Some(x)` and
`None`, a `Result` by `Ok(v)` and `Err(e)`, a bool by `true` and `false`, and
an integer or a string by literals. The arms are tried in order and the first
that matches runs. A binding names the payload in its arm, and `_` in its place
binds nothing: `case Some(_):`. Every case must be covered, or the last arm
must be `case _:`; an integer or a string is covered only by `case _:`. A float
is not matched, since arithmetic rounds: compare it in an `if`.

`if let Some(top) = xs.max():` takes one case apart: its body runs with the
payload bound when the pattern matches, and its `else`, if any, when not. It is
the match of two arms, the pattern's and `case _:`, checked and run as that
match, so the payload lives in the body alone and the pattern must fit the
value; it prints back as `if let`, and its canonical form is the match with
`"if_let": true`.

```fgx
match lines.first():
    case Some(line):
        println(line)
    case None:
        println("empty")

match command:
    case "add":
        total += amount
    case "reset":
        total = 0
    case _:
        eprintln(f"unknown command: {command}")
```

## Assembly Blocks

```text
asm_block   ::= "asm" target_arch ":" newline indent asm_stmt+ dedent
asm_stmt    ::= asm_input | asm_output | asm_clobber | asm_op
asm_input   ::= "in" register ":" ident newline
asm_output  ::= "out" register ":" ident newline
asm_clobber ::= "clobber" ident newline
asm_op      ::= "op" asm_token+ newline
```

Assembly blocks are only valid inside `unsafe fn` in v1.

## Types

```text
type        ::= primitive_type
             | named_type
             | associated_type
             | projected_type
             | generic_type
             | array_type
             | tuple_type
             | slice_type
             | pointer_type

primitive_type ::= "bool"
                 | "u8" | "u16" | "u32" | "u64" | "usize"
                 | "i8" | "i16" | "i32" | "i64" | "isize"
                 | "f32" | "f64"
                 | "str"
                 | "void"

named_type  ::= ident
associated_type ::= "Self" "::" ident
projected_type ::= ident "::" ident "[" type "]"
generic_type ::= ident "[" type ("," type)* "]"
fn_binder   ::= ident [":" ident ("+" ident)*]
array_type  ::= "[" type ";" int_literal "]"
tuple_type  ::= "(" type ("," type)+ ")"
slice_type  ::= "&[" type "]" | "&mut" "[" type "]"
pointer_type ::= "*const" type | "*mut" type
```

The `Fn` generic reserves an optional leading `forall[fn_binder, …]` marker
and an optional final `effects[...]` marker. For example,
`Fn[forall[T: Eq], T, T, bool]` is a generic equality-shaped callable.

Stage 14 attributes include `@repr(C)`, `@packed`, `@aligned(N)`,
`@endian(little|big|native)`, and `@extern(C)`.

The parser accepts unannotated `let` statements, but Stage 4 type checking
requires local `let` bindings to include an explicit `type_annotation`.

## Expressions

```text
expr        ::= binary_expr ("if" binary_expr "else" expr)?
binary_expr ::= unary_expr (binary_op unary_expr)*
unary_expr  ::= unary_op unary_expr | postfix_expr
postfix_expr ::= primary_expr postfix*
postfix     ::= "." ident "(" args? ")" | "." ident | "[" expr "]" | "[" expr? ".." expr? "]" | "?"
primary_expr ::= literal
               | ident
               | list_literal
               | map_literal
               | format_string
               | call_expr
               | trait_const_expr
               | cast_expr
              | "(" expr ")"

list_literal ::= "[" (expr ("," expr)* ","?)? "]"
map_literal ::= "{" (expr ":" expr ("," expr ":" expr)* ","?)? "}"
format_string ::= "f\"" (format_text | "{{" | "}}" | "{" expr (":" format_spec)? "}")* "\""
format_spec ::= ((char)? ("<" | ">" | "^"))? "0"? digit* ("." digit+)?
                ("x" | "X" | "b" | "o" | "e" | "f" | "d" | "s")?
call_expr   ::= ident "(" args? ")"
trait_const_expr ::= ident "::" ident "[" type "]"
cast_expr   ::= primitive_type "(" expr ")"
args        ::= arg ("," arg)*
arg         ::= (ident ":")? expr

binary_op   ::= "||" | "&&" | "==" | "!=" | "<" | ">" | "<=" | ">="
              | "|" | "^" | "&" | "<<" | ">>" | "+" | "-" | "*" | "/" | "%"
unary_op    ::= "-" | "!"
literal     ::= int_literal | float_literal | bool_literal | string_literal | "None"
int_literal ::= digit (digit | "_")*
              | "0x" hex_digit (hex_digit | "_")*
              | "0b" bin_digit (bin_digit | "_")*
              | "0o" oct_digit (oct_digit | "_")*
float_literal ::= digit (digit | "_")* ("." digit (digit | "_")*)? exponent?    // with a fraction, an exponent, or both
exponent    ::= ("e" | "E") ("+" | "-")? digit+
string_literal ::= "\"" (character | escape)* "\""
              | '"""' newline text_line* indent '"""'   # a text block
escape      ::= "\\\"" | "\\\\" | "\\n" | "\\r" | "\\t" | "\\0" | "\\u{" hex_digit{1,6} "}"
bool_literal ::= "true" | "false"
const_expr  ::= literal | unary_op const_expr | primitive_type "(" const_expr ")"
```

Binary operators bind in this order, loosest first; operators on one line
bind equally and group from the left:

```text
||
&&
==  !=
<  >  <=  >=
|
^
&
<<  >>
+  -
*  /  %
```

`a && b` and `a || b` evaluate `b` only when `a` does not settle the answer,
so `i < xs.len && xs[i] > 0` reaches the index only in range.

`+` adds two numbers or joins two strings, and converts neither: text and a
number meet in a format string, `f"{name}: {count}"`. `<`, `>`, `<=`, and `>=`
order two numbers of compatible types, or two strings by code point. `==` and
`!=` compare any two values of one type by structure.

An integer literal is decimal, or `0x`, `0b`, or `0o` and digits in that base,
and `_` may separate digits: `1_000_000`, `0xFF_FF`. A float literal has a
fraction, an exponent, or both: `1.5`, `2e10`, `1.5e-3`. A `.` begins a
fraction only before a digit, so `0..n` is a range and `3.abs()` a method call.
The formatter keeps a number's value, not its spelling: it writes integers in
decimal and floats in decimal notation.

A string escapes `"` and `\` with a backslash, has `\n`, `\r`, `\t`, and `\0`,
and names any other character by its code point, `\u{1F600}`. The formatter
writes a printable character as itself and keeps a control character escaped,
so a literal never holds an invisible one.

`None` is the `Option` with nothing in it; `None()` is the same thing.
`Some(x)`, `None`, `Ok(x)`, `Ok()`, and `Err(e)` are typed by what they hold,
and the side one says nothing about comes from its context: `Err("no")` is a
`Result` whose error is a string, checked against the declared return type.

A map literal, `{"ada": 36, "bob": 41}`, is shorthand for the call
`map_of(["ada", "bob"], [36, 41])`, which is its canonical form; the
formatter writes the shorthand back. Its keys agree on one type and its values
on another, a mismatch is said in those words (`key 1 has type ...`), and an
empty `{}` takes its types from its context. A key given again keeps its place
and takes the later value, as `set` does. It allocates, as a list does.

A list literal is typed by its context: a `Vec[T]` makes a growable vector
(which allocates, so the function declares `alloc`), a fixed `[T; N]` is built
in place with its length checked, and a `&[T]` lends the list for the
expression. Elements must agree on `T`, and each element is moved into the list
the way a call argument is moved into its callee. An empty `[]` takes its
element type from its context.

A `for` loop whose source has a `..` outside brackets counts over a range;
any other source is a collection, so `for x in xs[1 .. 3]:` walks a slice. A
collection loop takes a `Vec[T]`, a fixed `[T; N]`, or a `&[T]`, evaluates it
once before the first iteration, and binds each element the way `xs[i]` would.
A body that changes the collection does not change what the loop visits.

Two names bind the position with the element, `for i, name in names:`, where
`i` is a `usize` counted from 0 (from a slice's own start for
`xs[2 .. xs.len]`). Over a `Map[K, V]`, `for name, age in ages:` binds each
key and its value, in the order the keys were first set, as `keys()` lists
them; a key set again keeps its place. A map is walked only with both names,
so the loop says which it reads: `for name in ages:` is the error
`for_each_map_one_name`, and the keys alone are `for name in ages.keys():`. A
range loop counts with one name. The two names must differ.

A range loop counts in `usize`, the type of a length and an index. It names
another integer type after its counter, `for i: i64 in 1 .. n:`, and its bounds
then have that type; nothing infers the counter's type from its uses. A bound
of another integer type is the error `for_end_type` (or `for_start_type`),
whose message writes both fixes: the typed counter, or a conversion. Two
integer types are never mixed silently anywhere: a mismatch's message writes
the checked conversion, `i64(n)`. A collection loop takes its element's type
from what it walks, so it names none.

`a if cond else b` is `a` when `cond` is true and `b` otherwise, and only the
chosen branch is evaluated. It binds loosest of all expressions, so as an
operand it needs parentheses: `(a if c else b) + 1`. Its condition and its
first value cannot be bare conditionals; its else side can, so
`-1 if n < 0 else 1 if n > 0 else 0` nests to the right. The branches agree on
one type, as a list's elements do, and an untyped literal in one takes the
other's type. A conditional cannot choose between borrows yet; an `if`
statement can.

`x?` is the payload of an `Option`'s `Some` or a `Result`'s `Ok`. On a `None`
or an `Err`, the enclosing function returns that value as it is, from wherever
the `?` is — inside a loop body or a call argument, the function still ends
there — so the function must return the same kind, and a `Result` the same
error type: `?` converts nothing. Moving the payload moves the operand. A `?`
cannot appear in a closure, since it would return from the enclosing function.

An argument may be labelled with the name of the parameter at its position:
`Size(width: 4, height: 3)`, `resize(image, width: 640, height: 480)`. A
struct's fields, a capsule's inputs, and a function's or trait method's
parameters are named; a built-in, a function value, and an enum variant are
not, and take no labels. A label is checked, never used to reorder: a swapped
label is an error rather than a different call. Labels may be mixed with
unlabelled arguments, and a method call's receiver is never labelled.

A text block is a string of several lines written as its lines: it opens
with a `"""` that ends its line and closes at a line that starts with `"""`,
and what follows the closing one on its line goes on, `""")`. The text is the
lines between, joined by newlines, with as much leading space taken from each
as the closing `"""` is indented, so the block is indented with its code and
keeps only its own indentation. Its characters are its own: a `"` or a `\`
is text, and there are no escapes. A block may be an argument in a call
written over lines. It is a string like any other, so the agent view and the
canonical form write it escaped on one line; the formatter writes a string of
several lines as a block where it is a `let`'s or a `return`'s whole value,
or the one argument of a call statement, `println("""` ... `""")`.

A format string renders a value in each hole, in order:
`f"{name}: {count} items"`. A value must be an integer, shown in decimal; a
float, shown as its literal is written (`2.0`, not `2`); a bool; or a string.
Values are read, not moved, and rendering text has no effect of its own. `{{`
and `}}` are literal braces, and the escapes of a plain string apply. A plain
string keeps its braces as text: `"{name}"` is five characters, so no string
written before format strings changes meaning.

A value's layout follows a `:` in its hole, in the syntax Rust and Python
share: `{price:.2}` is a float with two digits after the point, `{count:5}`
right-aligns a number in five columns, `{id:05}` pads it with zeros after its
sign, `{name:<12}`, `{name:>12}`, and `{name:^12}` align left, right, and
centred, `{name:*^9}` fills with `*`, and `{mask:x}`, `X`, `b`, and `o` show an
integer in base 16, 16, 2, or 8 (`-ff` for -255). `e` is a float in scientific
notation; `f`, `d`, and `s` say a float, an integer, or text and change
nothing. Numbers align right by default and text left, a width counts
characters, and a wider value is never cut. A layout must fit its value, so
`{count:.2}` on an integer is the error `format_spec_type`, and a layout
outside the grammar is refused where it is written. The split is at the last
`:` outside brackets and strings, so a hole's expression may still contain a
labelled argument, `{f(x: 1):5}`. The layout is part of the program: it is in
the canonical form, and a format string without one has the canonical form it
always had.

A method call is the call it spells with the receiver first: `xs.push(x)` is
`push(xs, x)`, resolved by the same rules, so a built-in or any function whose
first parameter fits can be called either way, and calls chain left to right,
`origin.shifted(10).manhattan()`. A method call whose name reaches nothing
else — no local, built-in, constructor, capsule, or function — reaches the
built-in for the receiver's type if there is one, so `line.split(",")` is
`str_split(line, ",")` (see [the built-ins](builtins.md)); failing that, it
calls the trait method it names, so `model.generate(prompt)` dispatches to the
receiver's implementation of `Model`, exactly as `Model::generate(model,
prompt)` does. A
name that two traits require, or that is both a function and a trait's method,
is ambiguous in method form; the qualified call says which. `.name` without parentheses reads a
property — a struct field, or the `len` of a list, string, or map — and is not
a call.

The range postfix is half-open. It produces a borrowed slice; it is an
expression, not an assignment target. Either bound may be left out: `xs[.. 2]`
starts at `0`, and `xs[3 ..]` ends at `xs.len`. Leaving one out is shorthand
the parser expands, so the formatter writes `xs[0 .. 2]` and
`xs[3 .. xs.len]`, and the program says what it reads. Since the base is then
read twice, an open end takes only a place, a variable, a field, or an element
at a literal or a place (`rows[i][2 ..]`); `make()[1 ..]` or `xs[i + 1][1 ..]`
is refused, so bind the base with `let` first or write the end.

## Comments and Annotations

```text
line_comment ::= "#" text newline
review_annotation ::= "#@" annotation_name annotation_payload? newline
```

A comment starts at a `#` outside a string literal and runs to the end of the
line; a `#` inside one, `"x#y"` or `f"{n:#>6}"`, is text.

Comments are not part of the program. `fgx fmt` keeps each one with the line of
code it is about, in either view: above it, beside it, or at the end of a block
when it is indented deeper than what follows. A comment inside a line that goes
on over several, such as a long list, moves above it. `--no-comments` leaves
them out.

Review annotations are reserved.
