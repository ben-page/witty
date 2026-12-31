"""Collect the notices of the Wayland protocol files that locked crates generate code from.

A binding crate's own licence need not match the labels in its protocol files (ADR-0062). With --write,
refresh wayland/<crate>.txt in the licence folder; without it, check those files and their supplemental.txt rows.
Run from the checkout root.

Exit 0 when current or written, 1 for missing or stale notices, 2 for invalid inputs.
"""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys


def binding_crates():
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1",
         "--filter-platform", "x86_64-unknown-linux-gnu"],
        check=True, stdout=subprocess.PIPE).stdout)
    for package in metadata["packages"]:
        if package["source"] and any(d["name"] == "wayland-scanner" for d in package["dependencies"]):
            yield package["name"], package["version"], package["license"], Path(package["manifest_path"]).parent


def protocol_files(root):
    """The protocol files the crate's source names, relative to the crate."""
    names = set()
    for source in (root / "src").rglob("*.rs"):
        names.update(re.findall(r'"([^"\n]+\.xml)"', source.read_text(encoding="utf-8")))
    return sorted(Path(name) for name in names if (root / name).is_file())


def notice(name, version, root, files):
    blocks = [f"The Wayland bindings in this crate are generated from the protocol files listed here. The files\n"
              f"are in the crate's source, https://crates.io/crates/{name}/{version}. Each file's notice follows its name."]
    for file in files:
        found = re.search(r"<copyright>(.*?)</copyright>", (root / file).read_text(encoding="utf-8"), re.S)
        text = found[1].strip() if found else "(The file has no notice.)"
        text = text.removeprefix("<![CDATA[").removesuffix("]]>")
        lines = [line.strip() for line in text.strip().splitlines()]
        blocks.append("\n".join([str(file), *(f"  {line}".rstrip() for line in lines)]))
    return "\n\n".join(blocks) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--licenses", type=Path, default=Path("packaging/licenses"))
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    errors = []
    try:
        rows = {tuple(line.split()) for line in (args.licenses / "supplemental.txt").read_text().splitlines()}
        crates = 0
        for name, version, licence, root in binding_crates():
            files = protocol_files(root)
            if not files:
                continue
            crates += 1
            text = notice(name, version, root, files)
            path = args.licenses / "wayland" / f"{name}.txt"
            if args.write:
                path.parent.mkdir(exist_ok=True)
                path.write_text(text, encoding="utf-8")
            elif not path.is_file() or path.read_text(encoding="utf-8") != text:
                errors.append(f"{path} does not match {name} {version}: run scripts/protocol-notices.py --write")
            # A label names a licence without giving its text. The crate's own licence file already has one.
            labels = set(re.findall(r"SPDX-License-Identifier: (\S+)", text)) - {licence}
            for file in [path.name, *(f"{label}.txt" for label in sorted(labels))]:
                if (name, version, f"wayland/{file}") not in rows:
                    errors.append(f"supplemental.txt lacks: {name} {version} wayland/{file}")
        if not crates:
            raise ValueError("no crate with Wayland protocol files is locked")
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))
    for error in errors:
        print(f"protocol-notices: {error}", file=sys.stderr)
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
