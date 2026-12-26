"""Measure the token cost of both views of every example, with real BPE.

    tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py
    tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --levers
    tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --check tools/tokenizer/baseline.json
    tools/tokenizer/.venv/Scripts/python tools/tokenizer/corpus.py --write-baseline tools/tokenizer/baseline.json

Each `.fgx` file under `examples/` is formatted by `fgx fmt --to fgx` (the human
view) and `fgx fmt --to fgai` (the agent view), and both texts are counted with
`o200k_base` and `cl100k_base`. Comments are left out: they cost the same in
either view. The counts cover the text alone, with no request framing, so they compare the views with each other, not the cost of a
request.

`--levers` also estimates what a change *could* save before it is built, by
rewriting the agent text and counting again. Those rows are text transforms,
labelled as upper bounds: they show where tokens go, not what a feature saved.
A saving is claimed only from a measurement of the real formatter's output.

`--check` is the ratchet CI runs: no file's agent/human ratio may grow, and
neither may the corpus's, against the committed baseline. A file new since the
baseline is reported, not failed. `--write-baseline` records the current state
once a change has been measured and accepted.
"""

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENCODINGS = ("o200k_base", "cl100k_base")
SCHEMA = "forgentex.token_corpus.v1"
# A ratio may move by rounding alone when a file is edited; this is far below
# any change worth calling a regression.
EPSILON = 0.0005


def encoders():
    os.environ.setdefault("TIKTOKEN_CACHE_DIR", str(ROOT / "tools" / "tokenizer" / ".cache"))
    import tiktoken

    return {name: tiktoken.get_encoding(name) for name in ENCODINGS}


def count(encoder, text):
    return len(encoder.encode(text, disallowed_special=()))


def view(fgx, path, surface):
    done = subprocess.run(
        [fgx, "fmt", str(path), "--to", surface, "--no-comments"],
        capture_output=True,
        cwd=ROOT,
    )
    if done.returncode != 0:
        return None, done.stderr.decode("utf-8", "replace").strip().splitlines()[:1]
    return done.stdout.decode("utf-8").replace("\r\n", "\n"), None


# Upper-bound levers: rewrites of the agent text, never claimed as savings.
LET_TYPE = re.compile(r"^(\s*LET (?:mut )?[A-Za-z_][A-Za-z0-9_]*): [^=\n]+?( =)", re.M)
CLOSURE_PARAM_TYPE = re.compile(r"\|([^|\n]*)\|")
BLANK_RUNS = re.compile(r"\n{2,}")


def drop_closure_types(match):
    params = [part.split(":", 1)[0].strip() for part in match.group(1).split(",")]
    return "|" + ", ".join(params) + "|"


LEVERS = {
    "let_types": ("every `LET name: T =` written `LET name =`", lambda text: LET_TYPE.sub(r"\1\2", text)),
    "closure_param_types": ("every `|x: T|` written `|x|`", lambda text: CLOSURE_PARAM_TYPE.sub(drop_closure_types, text)),
    "blank_lines": ("no blank lines", lambda text: BLANK_RUNS.sub("\n", text)),
}


def measure(fgx, levers):
    enc = encoders()
    files, skipped = [], []
    for path in sorted((ROOT / "examples").rglob("*.fgx")):
        rel = path.relative_to(ROOT).as_posix()
        human, error = view(fgx, path, "fgx")
        agent, agent_error = view(fgx, path, "fgai") if human is not None else (None, None)
        if human is None or agent is None:
            skipped.append({"file": rel, "reason": " ".join(error or agent_error or ["unformattable"])})
            continue
        row = {"file": rel, "human": {}, "agent": {}}
        for name, encoder in enc.items():
            row["human"][name] = count(encoder, human)
            row["agent"][name] = count(encoder, agent)
        if levers:
            row["levers"] = {
                key: count(enc["o200k_base"], rewrite(agent)) for key, (_, rewrite) in LEVERS.items()
            }
        files.append(row)
    totals = {
        side: {name: sum(row[side][name] for row in files) for name in ENCODINGS} for side in ("human", "agent")
    }
    report = {"schema": SCHEMA, "encodings": list(ENCODINGS), "files": files, "skipped": skipped, "totals": totals}
    if levers:
        report["lever_totals"] = {key: sum(row["levers"][key] for row in files) for key in LEVERS}
    return report


def ratio(row, name="o200k_base"):
    return row["agent"][name] / row["human"][name] if row["human"][name] else 1.0


def print_report(report, levers):
    files = report["files"]
    totals = report["totals"]
    print(f"{len(files)} files measured, {len(report['skipped'])} skipped (not formattable on their own)\n")
    for name in ENCODINGS:
        human, agent = totals["human"][name], totals["agent"][name]
        print(f"{name}: human {human:,} -> agent {agent:,}  ({(agent - human) / human:+.1%})")
    larger = [row for row in files if row["agent"]["o200k_base"] > row["human"]["o200k_base"]]
    smaller = [row for row in files if row["agent"]["o200k_base"] < row["human"]["o200k_base"]]
    print(f"\nagent view smaller in {len(smaller)} files, larger in {len(larger)}, equal in {len(files) - len(smaller) - len(larger)} (o200k)")
    ranked = sorted(files, key=ratio)
    print("\nmost in the agent view's favour (o200k, human -> agent):")
    for row in ranked[:6]:
        print(f"  {ratio(row):.3f}  {row['human']['o200k_base']:>6,} -> {row['agent']['o200k_base']:>6,}  {row['file']}")
    print("most against it:")
    for row in ranked[-6:][::-1]:
        print(f"  {ratio(row):.3f}  {row['human']['o200k_base']:>6,} -> {row['agent']['o200k_base']:>6,}  {row['file']}")
    if levers:
        agent = totals["agent"]["o200k_base"]
        print("\nupper bounds, by rewriting the agent text (o200k; not savings until built and measured):")
        for key, (label, _) in LEVERS.items():
            after = report["lever_totals"][key]
            print(f"  {key:<20} {agent:,} -> {after:,}  ({(after - agent) / agent:+.1%})  {label}")


def check(report, baseline_path):
    baseline = json.loads(Path(baseline_path).read_text(encoding="utf-8"))
    before = {row["file"]: row for row in baseline["files"]}
    failures, new = [], []
    for row in report["files"]:
        old = before.get(row["file"])
        if old is None:
            new.append(row["file"])
            continue
        for name in ENCODINGS:
            if ratio(row, name) > ratio(old, name) + EPSILON:
                failures.append(
                    f"{row['file']}: agent/human {ratio(old, name):.4f} -> {ratio(row, name):.4f} ({name})"
                )
    for name in ENCODINGS:
        now = report["totals"]["agent"][name] / report["totals"]["human"][name]
        then = baseline["totals"]["agent"][name] / baseline["totals"]["human"][name]
        if now > then + EPSILON:
            failures.append(f"corpus: agent/human {then:.4f} -> {now:.4f} ({name})")
    for file in new:
        print(f"new since the baseline: {file}")
    if failures:
        print("the agent view grew relative to the human view:")
        for failure in failures:
            print(f"  {failure}")
        return 1
    print(f"token ratchet holds: {len(report['files'])} files, no agent/human ratio grew")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    default_fgx = ROOT / "target" / "debug" / ("fgx.exe" if os.name == "nt" else "fgx")
    parser.add_argument("--fgx", default=str(default_fgx))
    parser.add_argument("--json", help="write the full report here")
    parser.add_argument("--levers", action="store_true")
    parser.add_argument("--check", metavar="BASELINE")
    parser.add_argument("--write-baseline", metavar="BASELINE")
    args = parser.parse_args()

    report = measure(args.fgx, args.levers)
    if args.json:
        Path(args.json).write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if args.write_baseline:
        kept = {"schema": SCHEMA, "encodings": report["encodings"], "files": [
            {"file": row["file"], "human": row["human"], "agent": row["agent"]} for row in report["files"]
        ], "totals": report["totals"]}
        Path(args.write_baseline).write_text(json.dumps(kept, indent=1) + "\n", encoding="utf-8")
    if args.check:
        sys.exit(check(report, args.check))
    print_report(report, args.levers)


if __name__ == "__main__":
    main()
