# Asking an AI

`ask[T](prompt)` asks an AI and gives its answer as one of the program's own
types:

```fgx
struct Review:
    product: str
    stars: u8
    problems: Vec[(str, i64)]
    refund: Option[f64]


fn read_review(text: str) -> Result[Review, str] effects [ai, alloc]:
    return ask[Review](f"Read this review of a product:\n\n{text}")
```

The type is the instruction. Its fields are spelled out for the AI from the
declaration, so the prompt says only what the text is, and the names of fields
and variants are worth choosing well. The answer is read by the rules of
[`from_json`](outside_world.md#json): a number that does not fit its type or a
field that is missing is found here and not three functions later. An answer
that does not fit goes back once with the reason; if the next does not fit
either, the program gets an `Err` that says why.

| Call | Gives |
| --- | --- |
| `ask[T](prompt)` | `Result[T, str]` |
| `ask[str](prompt)` | the answer as it is, trimmed |
| `ask_all[T](prompts)` | `Vec[Result[T, str]]`, in order, asked four at a time |

Use an AI to read, sort, and word things, and the program to count and decide.
[examples/real/reviews](../examples/real/reviews) does that: an AI reads each
review, and the program adds up the problems.

## Who is asked

A function that asks declares `effects [ai]`, so its header says so. A run asks
nobody until it is told whom:

```powershell
fgx run main.fgx --allow ai:claude/opus
```

| Option | Means |
| --- | --- |
| `--allow ai:claude`, `ai:codex`, `ai:google` | Claude Code, Codex, or Google Antigravity, with its own choice of model |
| `--allow ai:claude/haiku` | the same, with a model |
| `--ai-program "ollama run llama3"` | any program that reads a prompt on its standard input and prints an answer |
| `--ai-budget 20000` | the tokens this run may use, both ways; 100,000 if not given |
| `--ai-replies FILE` | the file answers are kept in, and given again from |

Forgentex holds no key. It runs the program you are signed in to already, from
PATH or from where its VS Code extension installs it. That program is started
with its tools off, in an empty folder: it answers, and can do nothing else.

What the prompt holds is sent to that AI's provider, and the request counts
toward your plan. After a run, standard error says what was asked:
`asked claude (haiku) 4 times, 5227 tokens of 100000`. Codex and Antigravity
add about 12,000 tokens of their own to each request.

A run that has used its budget stops with `ai_budget_spent` before the next
request. A request under way is finished, so a run may end a little over.

## Replies that are kept

With `--ai-replies replies.json`, every answer is written to that file, and
what it holds is not asked again. So:

- **A second run costs nothing** and gives the same result. Only what changed
  is asked.
- **Tests ask nobody.** Without `--allow ai:…` only the file answers, and a
  prompt it does not hold stops the run with `ai_reply_missing`:

  ```powershell
  fgx test main.fgx --ai-replies replies.json
  ```

- **A changed type is noticed.** The answers are kept as they came and read
  again each time, so a field added to `Review` shows as an `Err` on the old
  answers. Delete those from the file to ask again.

The file is JSON, made to be read and committed: each reply has its type, its
prompt, the answer, who gave it, and the tokens it took. The same prompt asked
twice in one run has two replies.

In a VS Code notebook, put `ai:claude/opus` in the setting
`forgentex.notebookAllow`. Its replies are kept beside it, in
`name.fgx.replies.json`, because running a cell runs the cells before it too.
