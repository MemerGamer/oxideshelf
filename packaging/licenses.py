#!/usr/bin/env python3
"""Write the licence texts of everything inside the launcher binary to a file.

Usage: packaging/licenses.py OUTPUT   (run from the repository root)
"""
import json
import pathlib
import subprocess
import sys

TARGET = "x86_64-unknown-linux-gnu"
NAMES = ("license", "licence", "copying", "notice", "unlicense")


def shipped_packages():
    data = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]
        )
    )
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    packages = {package["id"]: package for package in data["packages"]}
    todo = [key for key, package in packages.items() if package["name"] == "oxideshelf"]
    seen = set()
    while todo:
        key = todo.pop()
        if key in seen:
            continue
        seen.add(key)
        for dependency in nodes[key]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                todo.append(dependency["pkg"])
    found = [packages[key] for key in seen if packages[key]["source"]]
    return sorted(found, key=lambda package: (package["name"], package["version"]))


def main():
    texts = {}
    order = []
    lines = ["The Oxideshelf launcher contains the following third-party software.", ""]
    for package in shipped_packages():
        lines.append(f"{package['name']} {package['version']}: {package['license']}")
        lines.append(f"  {package['repository'] or 'https://crates.io/crates/' + package['name']}")
        folder = pathlib.Path(package["manifest_path"]).parent
        for path in sorted(folder.iterdir()):
            if path.is_file() and path.name.lower().startswith(NAMES):
                text = path.read_text(encoding="utf-8", errors="replace").strip()
                if text not in texts:
                    texts[text] = []
                    order.append(text)
                texts[text].append(f"{package['name']} {package['version']}")
    font = pathlib.Path("crates/app/assets/fonts/OFL.txt").read_text(encoding="utf-8").strip()
    lines.append("Inter font: OFL-1.1")
    lines.append("  https://github.com/rsms/inter")
    texts[font] = ["Inter font"]
    order.append(font)
    for text in order:
        lines += ["", "=" * 80, "Used by: " + ", ".join(texts[text]), "", text]
    pathlib.Path(sys.argv[1]).write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
