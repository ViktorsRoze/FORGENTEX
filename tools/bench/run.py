"""Time the interpreter against CPython on the same small programs.

    python tools/bench/run.py [path/to/fgx]

Each program in `programs/` is written twice, `name.fgx` and `name.py`. Both
are run three times and the best time is kept, less the time an empty program
takes, so the numbers are of running and not of starting. They are for telling
a change apart from the one before it on one machine; a ratio of a few
milliseconds is rough. What to look for first is a program whose ratio grows
with its data: that is work repeated where it need not be.
"""

import pathlib
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def best(command, runs=3):
    times = []
    for _ in range(runs):
        start = time.perf_counter()
        done = subprocess.run(command, capture_output=True, timeout=60)
        times.append(time.perf_counter() - start)
        said = done.stdout + done.stderr
        if b"trap: " in said or b"Traceback" in said or b"failed to parse" in said:
            raise SystemExit(f"{command}: {said.decode('utf-8', 'replace').strip()}")
    return min(times) * 1000


def main():
    exe = "fgx.exe" if sys.platform == "win32" else "fgx"
    fgx = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target" / "release" / exe)
    with tempfile.TemporaryDirectory() as folder:
        empty = pathlib.Path(folder)
        (empty / "empty.fgx").write_text("fn main() -> i64:\n    return 0\n")
        (empty / "empty.py").write_text("")
        idle_fgx = best([fgx, "run", str(empty / "empty.fgx")], 5)
        idle_python = best([sys.executable, str(empty / "empty.py")], 5)
    print(f"start-up: fgx {idle_fgx:.0f} ms, python {idle_python:.0f} ms; taken off below")
    for program in sorted((HERE / "programs").glob("*.fgx")):
        ours = best([fgx, "run", str(program)]) - idle_fgx
        theirs = best([sys.executable, str(program.with_suffix(".py"))]) - idle_python
        ratio = ours / max(theirs, 0.1)
        print(f"{program.stem:<8} fgx {ours:8.1f} ms   python {theirs:8.1f} ms   {ratio:6.1f}x")


if __name__ == "__main__":
    main()
