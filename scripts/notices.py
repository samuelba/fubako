#!/usr/bin/env python3
"""Prints the notices of everything that is built into Fubako: its icons, the syntaxes and themes
of the preview, and the crates. scripts/package.sh puts them beside the program."""

import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NOTICE = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.IGNORECASE)


def run(*command: str) -> str:
    return subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def crates() -> list[dict]:
    """The crates that end up in the program, not those that only build or test it."""
    machine = next(line[6:] for line in run("rustc", "-vV").splitlines() if line.startswith("host: "))
    metadata = json.loads(
        run("cargo", "metadata", "--format-version=1", "--locked", f"--filter-platform={machine}")
    )
    packages = {package["id"]: package for package in metadata["packages"]}
    uses = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}
    program = next(id for id, package in packages.items() if package["name"] == "fubako")
    found, following = {program}, [program]
    while following:
        for used in uses[following.pop()]:
            normal = any(kind["kind"] is None for kind in used["dep_kinds"])
            if normal and used["pkg"] not in found:
                found.add(used["pkg"])
                following.append(used["pkg"])
    others = (packages[id] for id in found if packages[id]["source"])
    return sorted(others, key=lambda package: (package["name"], package["version"]))


def main() -> None:
    print("Fubako is under the MIT license, see LICENSE. It is built with the following.\n")
    print("# Icons\n")
    print((ROOT / "assets/icons/LICENSE.txt").read_text())
    print("# Syntaxes and themes\n")
    print(run("cargo", "run", "--quiet", "--release", "--locked", "-p", "fubako-core", "--example", "notices"))
    print("# Crates\n")
    texts = defaultdict(list)
    for package in crates():
        name = f"{package['name']} {package['version']}"
        source = package["repository"] or f"https://crates.io/crates/{package['name']}"
        print(f"- {name} ({package['license'] or 'see below'}): {source}")
        folder = Path(package["manifest_path"]).parent
        for file in sorted(folder.iterdir()):
            if file.is_file() and NOTICE.search(file.name) and file.suffix != ".rs":
                texts[file.read_text(errors="replace").strip()].append(name)
    for text, names in texts.items():
        print(f"\n## {', '.join(dict.fromkeys(names))}\n\n{text}")


if __name__ == "__main__":
    main()
