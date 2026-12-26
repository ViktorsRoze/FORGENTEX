# Forgentex Design Charter

The governing direction for the language, set on 2026-10-20. Every feature,
existing or proposed, is judged against it; where the language and the charter
disagree, the language is what changes.

## The position: between Zig and Rust

From **Zig**, visibility: no hidden control flow, no hidden allocation, no
hidden copies or conversions; what code costs and what it touches is written
where it happens.

From **Rust**, guarantees: memory safety checked before anything runs, where
the checking can be stated as explicit rules.

In one line: **Rust's guarantees where they can be checked, Zig's visibility
everywhere, and implicitness only where a file asks for it by name.**

## The rules

1. **Explicit by default.** Types, effects, ownership transfers, borrows,
   allocation, cleanup, conversions, and failure paths are written in the
   source. A reader, person or agent, never has to run the compiler in their
   head to know what a line does.

2. **Implicit only by declared opt-in.** Where leaving something out saves
   tokens, a file may opt into a named *elision* (see below). The elided form is
   a way of writing, not a different program: the compiler fills in exactly
   what was left out, the canonical form is always the explicit one, and any
   tool can show it. A file that elides says so in its own text.

3. **Some memory safety, by checked rules.** Safe code cannot express an
   out-of-bounds access, a dangling reference, a use after move, or a data
   race; the checker rejects them or the runtime traps. The machinery that
   enforces this stays as simple as the guarantee allows — rules a reader can
   apply, not inference a reader must trust. `unsafe` and foreign capsules are
   the escape hatches: explicit, local, and reviewed.

4. **Precision agents can carry.** The language may ask for detail that agents
   produce and read easily even where people find it tedious or dense —
   effects with parameters, capabilities, release obligations, contracts,
   higher-rank function types. People review that detail through tools
   (rendered pages, editor views), not by giving it up.

5. **Never redundant.** The same fact is never required twice. Tokens are
   saved by removing repetition, by tools that send less, and by opt-in
   elision — never by silently hiding information.

## Elision: being explicit about being implicit

A file opts into elisions by name, at its top:

```fgx
@elide(let_types)
```

Each elision kind has a precise rule for what may be left out and how the
compiler restores it, and is offered only after the corpus measures it saving
tokens (`tools/tokenizer/corpus.py`). `fgx fmt --explicit` writes the restored
form; review tools always show it. Candidate kinds, with their measured upper
bounds:

| Kind | What may be left out | Restored from | Upper bound |
| --- | --- | --- | --- |
| `let_types` | A `let` binding's type | The initializer's type, when it is concrete (not an untyped literal, not an empty list) | 6.2% of code written in Forgentex |
| `private_effects` | The `effects [...]` of a private function | The effects its body performs | 2.9% |
| `closure_types` | A closure parameter's type | The `Fn` type the closure is passed as | 0.2% |
| `sandbox_defaults` | `sandbox "fs.none"` and other deny-all lines | Deny-all, the default for an ungranted capability | ~3% of the corpus |
| `captures` | A closure's capture list | The variables its body uses, captured by value | Not measured; closures are rare in the corpus |

`let_types` is implemented: a file that declares it may write `let n = norm(p)`
when the initializer's type is concrete, and the parser puts the type back, so
every pass and the canonical form see the explicit program. `fgx fmt` writes a
file in the style it declares, `fgx fmt --explicit` writes everything, and
`fgx fmt --elide let_types` converts a file. Measured on the corpus's agent
views (`o200k_base`), a restored `let` saves about three tokens and the
declaration costs five, so a file gains from two such `let`s on: 15 of the 178
examples do, saving 4.8% of their agent tokens (up to 11.1% in one), while
declaring it in every file would cost 1.0% in all. It is offered as an
opt-in, file by file, for that reason. The other kinds remain candidates.

## Where the language stands

An audit of today's language against the rules. "Fits" needs no change; a
"decided" row records a choice made on 2026-10-20 (see below) and the work it
leaves.

| Area | Today | Zig | Rust | Verdict | Proposal |
| --- | --- | --- | --- | --- | --- |
| Local types | Required on every `let` | Inferred | Inferred | Fits, more explicit than both | Keep; `let_types` elision as an option |
| Effects | Declared per function and cell, checked | None | None | Fits; a defining feature | Keep; add parameters (paths, hosts); `private_effects` elision |
| Allocation | Visible as the `alloc` effect | Explicit allocator values | Implicit global allocator | Between, as intended | Keep; named allocators later |
| Cleanup of owned values | Inserted by the compiler at scope exit | Explicit `defer x.deinit()` | Implicit `Drop` | **Decided: stays automatic**, a deliberate exception to rule 1 | Keep; tools can show where cleanup runs |
| Borrows | `&` / `&mut` written at call sites; checked by a CFG borrow checker | Raw pointers, runtime checks | Borrow checker, lifetimes | Fits | Keep |
| Borrowing a struct | `&Report` and `&mut Report` parameters | Pointers | `&T` | Fits, since 2026-12-26 | Keep; see [lending](ownership_model.md#lending) |
| References inside structs | Refused, in a field, a variant, a tuple, and what a generic struct is filled in with | Pointers | Lifetime parameters | Fits, since 2026-12-26: **second-class references** — a reference lives in parameters, locals, and returns derived from parameters, never in a struct, so no lifetime syntax is needed | Keep; see [what a struct holds](ownership_model.md#what-a-struct-holds) |
| Closures | Capture free variables by value, inferred | No closures | Inferred capture modes | **Decided: explicit capture lists** | A closure names what it captures; the `captures` elision keeps today's form |
| Integer overflow | Traps at the declared width | Traps in safe builds; `+%` and `+|` | Panics in debug, wraps in release | Fits | Add explicit wrapping and saturating operators |
| Errors | `Result` and `?` | Error unions and `try` | `Result` and `?` | Fits | Keep |
| Method calls | Deterministic resolution; ambiguity is an error | Namespaced functions | Trait methods | Fits | Keep |
| Copies | `@copy` opt-in; `clone` explicit | Explicit | `Copy` and `clone` | Fits | Keep |
| Conversions | Explicit casts | Explicit | Explicit | Fits | Keep |
| Generics and traits | Bounded generics, explicit impls, higher-rank `Fn` types | `comptime` | Traits | Fits rule 4 | Keep |
| `unsafe`, assembly, capsules | Explicit zones with declared effects | Similar | Similar | Fits | Keep |

The memory-safety model in [memory_safety_model.md](memory_safety_model.md)
describes the language as it is today; the reference rows above change it.

## Decisions

Made on 2026-10-20, with the order of the work:

1. **Cleanup stays automatic.** Owned values are freed by code the compiler
   inserts at scope exit, as in Rust. It is the one place the language keeps
   control flow out of the source; tools can show where cleanup runs.
2. **References are second-class.** A reference may be a parameter, a local,
   or a return derived from a parameter, and never a struct field. Structs own
   their data or hold indices and handles, and no lifetime syntax is needed.
   Borrowing a struct (`&Report`) follows these rules.
3. **Closures name their captures.** A closure lists the variables it
   captures; a file that opts into the `captures` elision may leave the list
   out.
4. **Order.** The elision mechanism comes first (step 3 of
   [token_strategy.md](token_strategy.md)), since the inferred-capture form is
   itself an elision; then reference fields are rejected, `&T` for structs is
   added, and capture lists arrive.
