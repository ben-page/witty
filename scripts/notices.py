"""Combine cargo-about JSON reports and bundled asset notices from the checkout root.

Exit 0 after writing, 1 for missing or stale crate notices, 2 for invalid inputs.
"""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import sys


def rows(path, columns):
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        fields = line.partition("#")[0].split()
        if fields:
            if len(fields) != columns:
                raise ValueError(f"{path}:{number}: expected {columns} fields")
            yield fields


def read_text(path):
    # Keep upstream line endings.
    text = path.read_bytes().decode("utf-8")
    if not text.strip():
        raise ValueError(f"{path}: empty licence")
    return text


def external_crate(package):
    source = package.get("source")
    if source is None:
        return None
    if not isinstance(source, str) or not source.strip():
        raise ValueError("invalid crate source")
    name, version = package["name"], package["version"]
    if not all(isinstance(s, str) and s.strip() for s in (name, version)):
        raise ValueError("invalid crate name or version")
    return name, version


def collect_reports(paths):
    texts = defaultdict(set)
    for path in paths:
        report = json.loads(path.read_bytes())
        if not isinstance(report["crates"], list) or not isinstance(report["licenses"], list):
            raise ValueError(f"{path}: expected cargo-about crates and licenses")
        # A crate missing from every used_by list must still require a notice.
        for entry in report["crates"]:
            if key := external_crate(entry["package"]):
                texts.setdefault(key, set())
        for licence in report["licenses"]:
            # A null path means cargo-about substituted a generic SPDX template.
            source = licence["source_path"]
            if source is not None and (not isinstance(source, str) or not source.strip()):
                raise ValueError(f"{path}: invalid licence source path")
            if not isinstance(licence["used_by"], list):
                raise ValueError(f"{path}: expected used_by list")
            text = licence["text"]
            if not isinstance(text, str) or not text.strip():
                raise ValueError(f"{path}: empty licence text")
            for use in licence["used_by"]:
                if key := external_crate(use["crate"]):
                    notices = texts[key]
                    if source is not None:
                        notices.add(text)
    return texts


def add_vendored(texts, manifest):
    errors = []
    seen = set()
    for name, version, folder in rows(manifest, 3):
        key = name, version
        if key in seen:
            raise ValueError(f"{manifest}: duplicate {name} {version}")
        seen.add(key)
        if key not in texts or texts[key]:
            errors.append(f"stale vendored entry for {name} {version}")
            continue
        for file in (manifest.parent / folder).glob("*"):
            if file.is_file() and file.name != "SOURCE":
                texts[key].add(read_text(file))
    for (name, version), notices in sorted(texts.items()):
        if not notices:
            errors.append(f"missing licence text for {name} {version}")
    return errors


def add_supplemental(texts, manifest):
    errors = []
    for name, version, file in rows(manifest, 3):
        key = name, version
        text = read_text(manifest.parent / file)
        if key not in texts or text in texts[key]:
            errors.append(f"stale supplemental entry for {name} {version}: {file}")
            continue
        texts[key].add(text)
    return errors


def render(title, texts, assets):
    groups = defaultdict(list)
    for (name, version), notices in sorted(texts.items()):
        for text in sorted(notices):
            groups[text].append(f"{name} {version}")

    blocks = [title]
    for text, packages in groups.items():
        blocks.append("\n".join(packages) + "\n\n" + text)
    for pattern, licence in rows(assets, 2):
        matches = sorted(file for file in Path().glob(pattern) if file.is_file())
        if not matches:
            raise ValueError(f"{assets}: no assets match {pattern}")
        text = read_text(Path(licence))
        for file in matches:
            blocks.append(f"{file}\n\n{text}")
    return "\n\n".join(blocks) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--title", required=True)
    parser.add_argument("--vendored", type=Path, required=True,
                        help="crate licence manifest with supplemental.txt alongside it")
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("reports", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        texts = collect_reports(args.reports)
        # Check the crate's own licence before adding nested notices.
        errors = add_vendored(texts, args.vendored)
        errors.extend(add_supplemental(texts, args.vendored.with_name("supplemental.txt")))
        if errors:
            for error in errors:
                print(f"notices: {error}", file=sys.stderr)
            return 1
        args.out.write_text(render(args.title, texts, args.assets), encoding="utf-8")
    except (OSError, ValueError, KeyError, TypeError, AttributeError, NotImplementedError) as exc:
        parser.error(str(exc))
    return 0


if __name__ == "__main__":
    sys.exit(main())
