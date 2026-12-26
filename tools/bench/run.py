"""Time `fgx run`, and the same programs built with `fgx build --exe`, against
CPython.

    python tools/bench/run.py [path/to/fgx]

Each program in `programs/` is written twice, `name.fgx` and `name.py`. Both
are run three times and the best time is kept, less the time an empty program
takes, so the numbers are of running and not of starting. A built program must
print what the run printed. The numbers are for telling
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
    return min(times) * 1000, done.stdout


def built(fgx, source, folder):
    """The program as an executable, or `None` if it cannot be built here."""
    out = folder / f"{source.stem}{'.exe' if sys.platform == 'win32' else ''}"
    done = subprocess.run([fgx, "build", str(source), "--exe", "--out", str(out)], capture_output=True)
    if done.returncode:
        print(done.stderr.decode("utf-8", "replace").strip().splitlines()[0])
        return None
    return [str(out)]


def main():
    exe = "fgx.exe" if sys.platform == "win32" else "fgx"
    fgx = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target" / "release" / exe)
    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        (folder / "empty.fgx").write_text("fn main() -> i64:\n    return 0\n")
        (folder / "empty.py").write_text("")
        idle_fgx, _ = best([fgx, "run", str(folder / "empty.fgx")], 5)
        idle_python, _ = best([sys.executable, str(folder / "empty.py")], 5)
        empty = built(fgx, folder / "empty.fgx", folder)
        idle_built = best(empty, 5)[0] if empty else 0.0
        print(
            f"start-up: run {idle_fgx:.0f} ms, built {idle_built:.0f} ms, "
            f"python {idle_python:.0f} ms; taken off below"
        )
        for program in sorted((HERE / "programs").glob("*.fgx")):
            ours, said = best([fgx, "run", str(program)])
            theirs, _ = best([sys.executable, str(program.with_suffix(".py"))])
            ours, theirs = ours - idle_fgx, max(theirs - idle_python, 0.1)
            line = f"{program.stem:<8} python {theirs:8.1f} ms   run {ours:8.1f} ms {ours / theirs:6.1f}x"
            native = built(fgx, program, folder)
            if native:
                time_built, same = best(native)
                if same.replace(b"\r", b"") != said.replace(b"\r", b""):
                    raise SystemExit(f"{program.stem}: the built program printed something else")
                time_built = max(time_built - idle_built, 0.1)
                line += f"   built {time_built:8.1f} ms {time_built / theirs:7.3f}x"
            print(line)


if __name__ == "__main__":
    main()
