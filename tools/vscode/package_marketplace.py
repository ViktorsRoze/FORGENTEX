"""Package the Forgentex VS Code extension for the Marketplace and Open VSX,
with Microsoft's own packager, vsce, which writes the full manifest they read.

    python tools/vscode/package_marketplace.py

It needs Node.js; npx downloads the pinned vsce on the first run. Nothing is
published: the .vsix lands in target/vscode/marketplace, to upload by hand
(docs/vscode_extension.md, "Publishing").
"""

import json
import pathlib
import shutil
import subprocess
import sys
import zipfile

import fetch_pdfjs

ROOT = pathlib.Path(__file__).resolve().parent
SOURCE = ROOT / "forgentex"
REPO = ROOT.parent.parent
VSCE = "@vscode/vsce@4.1.1"


def main():
    npx = shutil.which("npx")
    if npx is None:
        sys.exit("npx not found: install Node.js to package for the Marketplace")
    fetch_pdfjs.fetch()
    package = json.loads((SOURCE / "package.json").read_text(encoding="utf-8"))
    out_dir = REPO / "target" / "vscode" / "marketplace"
    out_dir.mkdir(parents=True, exist_ok=True)
    target = out_dir / f"{package['name']}-{package['version']}.vsix"
    # The extension has no npm dependencies, so vsce need not look for any.
    command = [npx, "--yes", VSCE, "package", "--no-dependencies", "--out", str(target)]
    code = subprocess.run(command, cwd=SOURCE, stdin=subprocess.DEVNULL).returncode
    if code != 0:
        sys.exit(code)
    with zipfile.ZipFile(target) as archive:
        tests = [name for name in archive.namelist() if name.startswith("extension/test/")]
        whole = "extension/vendor/pdfjs/pdf.min.mjs" in archive.namelist()
    if not whole:
        sys.exit("the package lacks its PDF viewer, vendor/pdfjs")
    if tests:
        sys.exit(f"the package holds test files: {', '.join(tests)}")
    print(f"ready to upload: {target.relative_to(REPO).as_posix()}")


if __name__ == "__main__":
    main()
