"""Package the Forgentex VS Code extension as a .vsix, with the standard
library only, so it installs with `code --install-extension` and no npm.

    python tools/vscode/package_vsix.py
    code --install-extension target/vscode/forgentex-vscode-<version>.vsix

A .vsix is a zip: the extension's files under `extension/`, a manifest that
names the package, and the content types of what it holds. The tests stay out
of the package; everything else in tools/vscode/forgentex goes in.

This package is for installing locally. For the Marketplace and Open VSX,
package_marketplace.py builds one with Microsoft's vsce.
"""

import json
import pathlib
import zipfile
from xml.sax.saxutils import escape

import fetch_pdfjs

ROOT = pathlib.Path(__file__).resolve().parent
SOURCE = ROOT / "forgentex"
REPO = ROOT.parent.parent
LEFT_OUT = {"test", ".vscode", ".vscodeignore"}


def files():
    for path in sorted(SOURCE.rglob("*")):
        relative = path.relative_to(SOURCE)
        if path.is_file() and relative.parts[0] not in LEFT_OUT:
            yield path, relative.as_posix()


def manifest(package):
    categories = ",".join(package.get("categories", []))
    icon = package.get("icon")
    icon_meta = f"\n    <Icon>extension/{escape(icon)}</Icon>" if icon else ""
    icon_asset = (
        f'\n    <Asset Type="Microsoft.VisualStudio.Services.Icons.Default" Path="extension/{escape(icon)}" Addressable="true" />'
        if icon
        else ""
    )
    return f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">
  <Metadata>
    <Identity Language="en-US" Id="{escape(package["name"])}" Version="{escape(package["version"])}" Publisher="{escape(package["publisher"])}" />
    <DisplayName>{escape(package.get("displayName", package["name"]))}</DisplayName>
    <Description xml:space="preserve">{escape(package.get("description", ""))}</Description>
    <Categories>{escape(categories)}</Categories>
    <GalleryFlags>Public</GalleryFlags>{icon_meta}
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{escape(package["engines"]["vscode"])}" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionDependencies" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionPack" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />
      <Property Id="Microsoft.VisualStudio.Code.LocalizedLanguages" Value="" />
      <Property Id="Microsoft.VisualStudio.Services.GitHubFlavoredMarkdown" Value="true" />
    </Properties>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code" />
  </Installation>
  <Dependencies />
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />
    <Asset Type="Microsoft.VisualStudio.Services.Content.Details" Path="extension/README.md" Addressable="true" />{icon_asset}
  </Assets>
</PackageManifest>
"""


CONTENT_TYPES = {
    ".json": "application/json",
    ".js": "application/javascript",
    ".mjs": "application/javascript",
    ".md": "text/markdown",
    ".png": "image/png",
    ".txt": "text/plain",
    ".vsixmanifest": "text/xml",
}


def content_types(suffixes):
    defaults = "\n".join(
        f'  <Default Extension="{suffix}" ContentType="{CONTENT_TYPES.get(suffix, "application/octet-stream")}" />'
        for suffix in sorted(suffixes)
    )
    return (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">\n'
        f"{defaults}\n</Types>\n"
    )


def main():
    fetch_pdfjs.fetch()
    package = json.loads((SOURCE / "package.json").read_text(encoding="utf-8"))
    out_dir = REPO / "target" / "vscode"
    out_dir.mkdir(parents=True, exist_ok=True)
    target = out_dir / f"{package['name']}-{package['version']}.vsix"
    entries = list(files())
    suffixes = {pathlib.PurePosixPath(name).suffix for _, name in entries} | {".vsixmanifest"}
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("[Content_Types].xml", content_types(suffixes))
        archive.writestr("extension.vsixmanifest", manifest(package))
        for path, name in entries:
            archive.write(path, f"extension/{name}")
    print(f"{target.relative_to(REPO).as_posix()}: {len(entries)} files")


if __name__ == "__main__":
    main()
