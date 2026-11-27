# Measuring token cost

Forgentex makes claims about token cost only from a real byte-pair encoder,
never from the built-in `heuristic-v1` estimator, which has pointed the wrong
way before (see `docs/token_efficiency_findings.md`). These tools count with
`tiktoken` (`o200k_base` and `cl100k_base`) from an isolated virtual
environment, so nothing outside this folder is installed or changed.

## Setup, once

```sh
python -m venv tools/tokenizer/.venv            # Python 3.9 or newer
tools/tokenizer/.venv/Scripts/python -m pip install -r tools/tokenizer/requirements.txt
```

(`.venv/bin/python` outside Windows.) The encoders' vocabularies download on
first use into `tools/tokenizer/.cache`, and `tiktoken` checks each file
against its known hash. Both folders are ignored by git.

## The corpus: both views of every example

```sh
cargo build
tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py            # summary
tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --levers   # + upper bounds
tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --json report.json
```

Each `.fgx` file under `examples/` is formatted as its human view
(`fgx fmt --to fgx`) and its agent view (`fgx fmt --to fgai`), and both texts
are counted. `--levers` estimates what a change could save before it is built,
by rewriting the agent text: an upper bound to decide what to build, not a
saving to report.

## The ratchet

```sh
tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --check tools/tokenizer/baseline.json
```

CI runs this after the tests. It fails if any example's agent/human token
ratio grew, or the corpus's did, against `baseline.json`; an example new since
the baseline is reported, not failed. A change that makes the agent view
cheaper should record the new state, so the ratchet keeps it:

```sh
tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --write-baseline tools/tokenizer/baseline.json
```

A change that makes it dearer on purpose needs the same, and a sentence in its
commit saying why.

## One text at a time

`tiktoken_count.py` counts standard input, for `fgx token-report
--bpe-command`:

```sh
fgx token-report examples/hello.fgx --bpe-command tools/tokenizer/.venv/Scripts/python \
    --bpe-arg tools/tokenizer/tiktoken_count.py --bpe-arg o200k_base --bpe-name tiktoken:o200k_base
```
