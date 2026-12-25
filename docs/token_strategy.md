# Token Strategy

How Forgentex saves an agent's tokens, in the order the work is done, and what
each step was measured to be worth. The measurements behind it are in
[token_efficiency_findings.md](token_efficiency_findings.md); the instrument is
`tools/tokenizer/corpus.py` (see `tools/tokenizer/README.md`).

## What the measurements changed

Spelling is nearly spent as a lever. Measured with real byte-pair encoders over
every example, almost every keyword costs one token however it is spelled, and
the agent view as a whole is within about 1% of the human view. Half the agent
view is verbatim foreign code, data, and prose that no syntax can shorten.

Three facts about agent work matter more than spelling:

1. **Every turn re-sends the conversation.** What a tool returns stays in
   context for every later turn, so its cost is multiplied by the turns that
   remain. A 150-token report read twenty more times costs 3,000 tokens.
2. **Output costs several times more than input**, and reasoning is output.
   Code an agent does not have to write saves more than code it does not have
   to read.
3. **Failed attempts multiply everything.** One fewer repair loop is worth
   more than any compression.

## Principles

1. **Write each fact once.** The language is explicit by default
   ([design_charter.md](design_charter.md)), so savings here never come from
   hiding information: repetition is removed, code is derived from a
   declaration when the source asks for it by name (parsers, serializers,
   conversions), tables replace repeated statements, and a file that wants
   implicit forms opts into named elisions (inferred `let` types, private
   effects, deny-all defaults) that the compiler restores to the explicit form.
2. **Never resend what the agent already has.** Reads that return only the
   nodes changed since the session last saw them, signatures before bodies,
   agents referring to each other's code by node hash, context in a stable
   order so prompt caching applies.
3. **Send operations, not text.** Refactoring verbs in semantic patches,
   structural rewrite rules, fixes applied by reference.
4. **Answer small, since an answer stays in context.** Terse diagnostics,
   budgets with handles for the rest, changes since the last run, smallest
   counterexamples, one call per intention.
5. **Speak the tokenizer's language.** Names that cost few tokens, spellings
   chosen by measurement, machine identities (hashes, digests) kept out of the
   agent view.
6. **Fewer attempts.** Edits checked as they are applied, and a benchmark of
   tokens per successful task.

No change is called a saving until the corpus or a task measurement shows it.
Upper bounds from rewriting text decide what to build; they are not results.

## The plan

| Step | What | Principle | Measured | Status |
| ---: | --- | --- | --- | --- |
| 1 | Terse diagnostics: one line each, with the types the message lacks, in `check` and every refusal | 4 | Fourteen typical mistakes: 885 tokens as JSON, 284 as lines | Done |
| 2 | `fgx read --session`: a file once, then only the items that changed, exactly as on disk | 2 | **Measured:** three re-reads after small edits cost 666 tokens instead of 1,640 in `examples/agent/triage.fgx`, and 485 instead of 1,838 in the example notebook (`o200k_base`) | Done |
| 3 | Opt-in elision, starting with `@elide(let_types)`: a file that asks may leave out what the compiler restores; explicit stays the default and the canonical form | 1 | **Measured:** a restored `let` saves about 3 tokens and the declaration costs 5; the 15 examples (of 178) with two or more such `let`s save 4.8% of their agent tokens, up to 11.1%, while declaring it everywhere would cost 1.0% (`o200k_base`). Other kinds: 147 `sandbox "fs.none"` lines, about 3% of the corpus | Done (`let_types`) |
| 4 | Derived parsers and serializers from struct declarations | 1 | The agent example's hand-written parser: 182 tokens; a derived one-liner: 30 (sketch) | Planned |
| 5 | Refactoring verbs in semantic patches | 3 | One line instead of one edit per call site | Planned |
| 6 | Tokens per successful task, against Python and TypeScript | 6 | — | Planned |

Further ideas, unordered: signatures-first reads; agents exchanging node
hashes instead of code; cache-stable context packets; structural rewrite rules;
fixes applied by reference once `suggested_patches` are concrete patches;
`--budget` with handles; results reported as changes since the last run;
shrunk counterexamples; patch, check, and test in one call; a lint for names
that cost four or more tokens (7.7% of the tokens in code written in
Forgentex), and built-ins resolved by argument type so their names drop type
suffixes; the four agent spellings measured cheaper as words (`sandbox`,
`end`, `bind`, `share`); hashes moved to a lock file; holes; pattern mining
for repeated code; tests as example tables; a one-line `.fgai` match arm for a
single statement, `None => BR`, since each arm is a braced block today and
`examples/programs/number_lines.fgx` costs 1.15 times its human view once it
takes an `Option` apart with `match`.
