# Forgentex Ownership Model

Stage 5 introduces the first ownership and borrowing rules for Forgentex. The
goal is not to be Rust-complete; the goal is to make unsafe memory behavior
visible and reject the most important classes of mistakes in the current demo
language.

## Value Categories

The checker classifies values into these categories:

- copy values: `bool`, primitive numbers, `str`, function values, slices, raw
  pointers, and structs marked `@copy`.
- owned values: other structs, arrays, and named generic values such as
  `Option[T]` and `Result[T,E]`.
- shared borrows: `&[T]`.
- mutable borrows: `&mut[T]`.
- raw pointers: `*constT` and `*mutT`.

Owned values move when they are passed to an owned parameter, returned by value,
assigned into another owned local, or stored into an owned struct field. A moved
local cannot be used again unless it is assigned a new value.

```forgentex
struct Packet:
    value: u8

fn bad(packet: Packet) -> u8:
    let moved: Packet = packet
    return packet.value      # use_after_move
```

Copy values can be read repeatedly.

A struct moves by default. Marked `@copy`, it is copied where it is used, as a
number is, so a function taking one does not consume it:

```forgentex
@copy
struct Point:
    x: i64
    label: str

fn twice(p: Point) -> i64:
    return norm(p) + norm(p)   # accepted: each call gets a copy
```

The mark is accepted only on a struct whose every field is copied — numbers,
bools, strings, function values, and other `@copy` structs — since a copy would
duplicate a field that moves, and would outlive what a borrowed field borrows
from. Copying is opt-in so that no struct changes meaning by gaining a field;
a struct that later gains a list loses the mark with a `copy_struct_field`
diagnostic rather than silently starting to move.

`clone(value)`, or `value.clone()`, copies anything else: the original is only
read, so it stays usable. A clone of a value that owns a list or a map makes
new ones, so it carries `alloc`; a clone of plain data does not.

A value needed after a call is lent to it, not cloned for it: see the next
section.

## Lending

```fgx
fn total(order: &Order) -> i64:
    return order.lines.map(|line: Line| line.cents).sum()

fn add(order: &mut Order, line: Line) -> void effects [alloc]:
    push(order.lines, line)

fn main() -> void effects [io.write, alloc]:
    let order: Order = Order(lines: [])
    add(order, Line(cents: 5))
    order.add(Line(cents: 7))
    println(total(order))
```

`&T` lends a parameter its argument to read, and `&mut T` to change where it
is. The caller keeps the value and passes it as it would any other. `T` is any
type: a struct, a `Map`, a `Vec`, a number.

- What is lent with `&T` cannot change, and neither form can be returned,
  stored, or passed on by value: pass `.clone()`, or lend it on.
- What is lent to `&mut T` is a place: a variable, a field, or an element. A
  change made before an early `return` or a `?` stays.
- A value lent to be changed is lent to one parameter alone, so
  `merge(a, a)` is refused; two separate fields of a struct are two values.
- Lending belongs to a parameter. A `&T` is not the type of a field, a local,
  or a result, so it cannot outlive the call and there are no lifetimes to
  write. A function with a `&mut` parameter is called by name and not passed
  as a value, and a trait's method may take `&Self` but not `&mut Self`.

A list's elements are also lent as a slice, `&[T]`, which a fixed array fits
too. In a native build `&T` is passed as a copy and `&mut T` as a slice of that
one value.

The v0.14 ownership increment tracks moves through owned struct fields. Moving
`pair.left` does not move `pair.right`, but it does leave `pair` partially moved
until `pair.left` is assigned again.

```forgentex
struct Pair:
    left: Packet
    right: Packet

fn ok(pair: Pair) -> u8:
    let left: Packet = pair.left
    return pair.right.value  # accepted

fn bad(pair: Pair) -> Pair:
    let left: Packet = pair.left
    return pair              # use_after_move: partially moved value
```

## Borrows

Slices are the v0 borrow surface:

```text
&[T]      shared borrow
&mut[T]   mutable borrow
```

Mutating an indexed value requires a mutable slice or mutable raw pointer target.
Safe code cannot mutate through `&[T]`.

An owned `Vec[T]` lends a shared `&[T]` view. Where a `&[T]` is expected — a
function parameter, a reviewed native capsule input, or a `v[start .. stop]`
projection — an owned vector is borrowed rather than moved, so the owner keeps
using it afterwards:

```forgentex
fn total(values: &[i32]) -> i32:
    return values[0] + values[1]

fn driver(owned: Vec[i32]) -> i32:
    let whole: i32 = total(owned)          # borrowed, not moved
    let window: i32 = total(owned[1 .. 3]) # bounded window of the same buffer
    return whole + window + owned[0]       # owner still holds it
```

This is deliberately one-directional and read-only. Passing the vector to a
`Vec[T]` parameter still moves it, and no `&mut [T]` is produced from an owned
vector: an exclusive loan of the owner is not implied by lending a shared view.

Calls are checked for obvious aliasing of mutable borrows. Passing the same root
value to two mutable-borrow parameters, or to a mutable and shared borrow in the
same call, is rejected.

```forgentex
fn fill(left: &mut [u8], right: &mut [u8]) -> void:
    return

fn bad(xs: &mut [u8]) -> void:
    fill(xs, xs)             # mutable_borrow_alias
```

The checker is intentionally conservative. Stage 27 resolves local borrow aliases
back to their original root before call alias checks, so `let alias: &mut [u8] =
xs; fill(xs, alias)` is rejected. It still does not prove that two slice
expressions describe disjoint memory.

The v0.17 ownership increment also treats local borrow aliases as lexical locks
for indexed writes. Writing through the original root while another live alias
points at that root is rejected until the alias is reassigned.

```forgentex
fn bad(xs: &mut [u8]) -> void:
    let alias: &mut [u8] = xs
    xs[0] = 1                # mutable_borrow_alias

fn ok(xs: &mut [u8]) -> void:
    let alias: &mut [u8] = xs
    alias[0] = 1             # accepted
```

## What a Struct Holds

A struct owns what is in it. A slice in a field would be a borrow that no
signature shows and that could outlive the list it was taken from, so it is
refused (`reference_not_a_parameter`), and so is one in an enum variant, in a
tuple, and in the types a generic struct is filled in with. A function type may
mention a slice, `read: Fn[&[u8], usize, u8]`, since it holds none.

There are two shapes to use instead. Hold the list, when the data belongs to
the struct:

```fgx
struct Recording:
    samples: Vec[i16]
    rate: u32
```

Or hold a position, and leave the data a parameter, when many readers look at
one list or the program is built natively:

```fgx
struct BitReader:
    at: usize


fn next_byte(reader: &mut BitReader, data: &[u8]) -> u8:
    let byte: u8 = data[reader.at]
    reader.at += 1
    return byte
```

Two fields may be lent at once, `fill(pair.left, pair.right)`, and one field
may not be lent twice.

## Reference Returns

V0 has no lifetime syntax. The checker infers one safe case: returning a borrow
that is directly tied to a function parameter or a local alias of a parameter.

```forgentex
fn same(xs: &[u8]) -> &[u8]:
    return xs                # accepted
```

The v0.15 ownership increment also summarizes simple borrow-return helpers, so
parameter-origin evidence can flow through direct calls.

```forgentex
fn also_same(xs: &[u8]) -> &[u8]:
    return same(xs)          # accepted
```

The v0.16 ownership increment can also join multiple proven parameter-origin
returns through simple conditional control flow.

```forgentex
fn choose(flag: bool, xs: &[u8], ys: &[u8]) -> &[u8]:
    if flag:
        return xs
    return ys

fn caller(flag: bool, xs: &[u8], ys: &[u8]) -> &[u8]:
    return choose(flag, xs, ys)  # accepted
```

Returning a reference from an unknown call, local temporary, field, index, or
complex control-flow origin is rejected because the lifetime is not proven.
Later stages can relax this with explicit lifetime parameters and deeper
interprocedural reasoning.

## Raw Pointers

Raw pointer values can appear in types, but raw pointer behavior is unsafe.

Safe functions reject:

- indexing a raw pointer, because indexing is a dereference.
- passing a raw pointer to another function.
- returning a raw pointer.

Use `unsafe fn` for review-only raw pointer behavior in v0.

```forgentex
fn bad(ptr: *const u8) -> u8:
    return ptr[0]            # raw_pointer_dereference_requires_unsafe

unsafe fn ok(ptr: *const u8) -> u8:
    return ptr[0]
```

## Deferred Work

These pieces are intentionally deferred:

- explicit borrow expressions such as `&x`: a call lends by its parameter.
- named lifetime parameters.
- proving disjoint slice ranges and other advanced alias proofs.
- full interprocedural lifetime inference.
- `Copy` and `Clone` as user-implementable traits; `@copy` and the `clone`
  built-in stand in for them.
- raw pointer alias validation beyond unsafe gating.
