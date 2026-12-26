# Forgentex Type System v1

Stage 4 makes the demo language meaningfully statically typed while keeping the
surface small enough for the first compiler/tooling loop.

## Type Environments

The checker builds explicit environments before checking function bodies:

- modules: currently a single `root` module placeholder.
- imports: reserved for Stage 8 module imports.
- structs: names mapped to field declarations.
- functions: names mapped to parameter and return signatures.
- locals: parameters, loop variables, assembly outputs, and typed `let` bindings.

Function parameters and returns are always explicit. Local `let` bindings also
require explicit types in v1; literal inference is used only to validate whether
a literal can flow into that explicit destination.

## Type Forms

Canonical agent spelling is the source of truth for structural equality.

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
(T,E)
vec[T,N]
mask[N]
[T;N]
&[T]
&mut[T]
*constT
*mutT
```

`Option[T]`, `Result[T,E]`, `vec[T,N]`, `mask[N]`, `Hash[Blake3]`,
`Signature[Ed25519]`, `SecretKey[Ed25519]`, `PublicKey[Ed25519]`, and
`TokenAmount[MockLedger]` are represented as named generic types. The v1
checker can parse, format, compare, pass, return, and store them, but does not
yet implement pattern matching or enum constructors.

Stage 13 adds special type rules for portable `simd_*` intrinsics so vector
element types, lane counts, masks, load/store sources, and mutable store
destinations can be checked statically.

Stage 17 adds `str` for deterministic I/O and networking demos. The type is
first-class for parameters, returns, literals, JSON inputs, and `Result`
payloads, but the standard string operation surface remains intentionally tiny.

Stage 18 adds secret-aware rules for `SecretKey[...]`: safe code can pass a
secret to approved signing and public-key derivation APIs, but logging,
serialization/export, and copying produce `secret_leak` diagnostics unless the
function is explicitly unsafe.

Arrays have fixed length syntax `[T; N]` in `.fgx` and `[T;N]` in `.fgai`.
Indexing arrays, slices, and pointers returns their element type.

## Literal Rules

Integer literals start as `$int` until checked against an explicit destination
type. They may flow into integer and floating numeric destinations when the
destination accepts the value.

Floating literals start as `$float` and may flow only into `f32` or `f64`
destinations without an explicit cast.

A literal has the type of its place, and so has arithmetic on nothing but
literals. `let half: f64 = 1 / 2` is `0.5`, `area(3)` gives a float parameter
`3.0`, and in `[1, 2.5]` and `max(3, 2.5)` the whole number is a float too.

A `let` in an inner block that uses a name from outside it makes a variable of
its own. The outer one, which may have another type, is as it was when the
block ends.

Integer literals are range checked for:

```text
u8 u16 u32 u64 usize
i8 i16 i32 i64 isize
```

Unsigned destinations reject negative literals. For `usize`, v1 uses a portable
unsigned 64-bit range until target-aware pointer widths arrive in Stage 11.

## Cast and Arithmetic Rules

Numeric casts are explicit expressions such as `u8(value)` or `f32(sample)`.
Arithmetic between two concrete numeric types requires matching types. Mixed
concrete arithmetic such as `i16 + i32` is rejected until one side is explicitly
cast.

A conversion to an integer keeps the number or stops the program: `u8(n)` with
300 in `n` is `trap: integer_overflow: 300 does not fit u8`, in the interpreter
and in native code. A float loses its fraction first, so `i64(2.9)` is 2, and
one that is not a number fits nothing. To keep only the low bits, say so:
`u8(n & 0xFF)`.

Literals are still flexible:

```text
i32 + 1    // ok
f32 + 1    // ok
i32 + 1.0  // rejected without a cast
```

## Struct Constructors and Fields

Struct construction uses positional arguments in v1:

```text
struct Byte:
    value: u8

fn make() -> Byte:
    return Byte(255)
```

The checker validates constructor arity and each argument against the matching
field type. Field access validates that the base is a known struct and that the
requested field exists.

Named field initialization is intentionally deferred; the checker documents this
by treating positional constructor order as the v1 initialization rule.

### Generic structs

A struct may take types, and is filled in with them where it is used:

```fgx
struct Pair[A, B]:
    first: A
    second: B


fn swap[A, B](pair: Pair[A, B]) -> Pair[B, A]:
    return Pair(pair.second, pair.first)
```

The constructor takes the types from its arguments, so it is `Pair(1, "a")` and
never `Pair[i64, str](1, "a")`; where they do not say, as in `Stack([])`, the
place it goes to does. Written as a type it always has them:
`struct_type_arguments` otherwise. A struct takes any type, without a bound; a
function that needs one asks for it, `fn largest[T: Ord](s: &Stack[T]) -> T`.

### Tuples

A tuple is several values as one, `(1, "a")`, of the type `(i64, str)`. It is
for a result with two or three parts and for pairs in a list; when the parts
want names, use a struct. A part is read by its position, `pair.0`, or every
part is bound at once:

```fgx
let (low, high): (i64, i64) = spread(scores)
for (name, score) in points.entries():
    println(f"{name}: {score}")
if let Some((score, name)) = best:
    println(name)
```

`_` stands for a part that is not used. The names bind every part: another
number of them is `tuple_binding_arity`. `names.zip(ages)` and `map.entries()`
give lists of pairs. A tuple holds values, so a slice in one is refused.

A tuple is a struct every program has, with fields named `0`, `1`, and so on,
and follows a struct's rules. It is copied where it is used when all its parts
are, and moves when one of them does; a `@copy` generic struct is judged the
same way, by what it is filled in with.

### Variants with several values

An enum variant may hold several values, `Rect(i64, i64)`. It is made with one
argument for each, `Shape::Rect(2, 3)`, and taken apart with one name for each,
`case Shape::Rect(w, h):`. It holds a tuple of them, so `Shape::Rect(size)`
takes one that is made already.

A native build makes a struct for each tuple and each way a generic struct is
filled in, `Tuple2_i64_bool` and `Pair_i64_str`.

## Diagnostics

All type-system diagnostics include a stable code, node ID, message, suggested
patch kind, and expected/found types when they are useful for repair.

Machine-readable output is available through:

```powershell
fgx check examples/media/audio_mix.fgx --json
```

Stable diagnostic codes are listed in
[diagnostics.md](diagnostics.md).
