"""Fetch the PDF viewer the VS Code extension carries: Mozilla's pdf.js, at a
pinned version, checked against its published hash.

    python tools/vscode/fetch_pdfjs.py

The two files it needs go to tools/vscode/forgentex/vendor/pdfjs/, which git
ignores; the packaging scripts call this first. pdf.js is under the Apache
License 2.0, and its license goes with it.
"""

import base64
import hashlib
import pathlib
import shutil
import subprocess
import tarfile
import tempfile

VERSION = "6.5.438"
SHA512 = "vg8Pw1x+AFKy4AMDvhuWl5cOYV8d698UoEANoFFhc79hqXDnZQqnOXoxw3HG907WHOg1JYOvLhP756boddFxpA=="
FILES = {
    "package/build/pdf.min.mjs": "pdf.min.mjs",
    "package/build/pdf.worker.min.mjs": "pdf.worker.min.mjs",
    "package/LICENSE": "LICENSE.txt",
}
TARGET = pathlib.Path(__file__).resolve().parent / "forgentex" / "vendor" / "pdfjs"


def fetch() -> pathlib.Path:
    """The viewer's folder, filled if it does not hold this version yet."""
    stamp = TARGET / "VERSION.txt"
    present = all((TARGET / name).exists() for name in FILES.values())
    if present and stamp.exists() and stamp.read_text().strip() == VERSION:
        return TARGET
    npm = shutil.which("npm")
    if npm is None:
        raise SystemExit("npm is needed to fetch pdf.js; it comes with Node.js")
    with tempfile.TemporaryDirectory() as scratch:
        subprocess.run([npm, "pack", f"pdfjs-dist@{VERSION}", "--silent"], cwd=scratch, check=True, stdout=subprocess.DEVNULL)
        archive = pathlib.Path(scratch) / f"pdfjs-dist-{VERSION}.tgz"
        found = base64.b64encode(hashlib.sha512(archive.read_bytes()).digest()).decode()
        if found != SHA512:
            raise SystemExit(f"pdf.js {VERSION} is not the file that was pinned: sha512-{found}")
        TARGET.mkdir(parents=True, exist_ok=True)
        with tarfile.open(archive) as package:
            for member, name in FILES.items():
                (TARGET / name).write_bytes(package.extractfile(member).read())
    stamp.write_text(VERSION + "\n")
    return TARGET


if __name__ == "__main__":
    print(f"pdf.js {VERSION} is in {fetch()}")
