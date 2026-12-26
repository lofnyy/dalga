#!/usr/bin/env python3
"""Prints the licenses of the libraries that are compiled into the distributed files: licenses.py > LICENSES.txt"""
import json, pathlib, subprocess, sys

TARGETS = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"]
command = ["cargo", "metadata", "--format-version", "1", "--locked"]
for t in TARGETS: command += ["--filter-platform", t]
data = json.loads(subprocess.check_output(command, cwd=pathlib.Path(__file__).parent))
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
ours = set(data["workspace_members"])

# Only what ends up in the programs: libraries for tests, builds and macros aren't distributed.
used, queue = set(), list(ours)
while queue:
    k = queue.pop()
    if k in used or any("proc-macro" in t["kind"] for t in packages[k]["targets"]): continue
    used.add(k)
    queue += [d["pkg"] for d in nodes[k]["deps"] if any(t["kind"] is None for t in d["dep_kinds"])]

texts, missing = {}, []
for p in sorted((packages[k] for k in used - ours), key=lambda p: p["name"]):
    folder = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "copyright", "unlicense")))
    # Where the choice is "MIT or Apache", we use the library under MIT.
    if " OR " in (p["license"] or "").replace("/", " OR ") and "MIT" in p["license"]: files = [f for f in files if "mit" in f.name.lower()] or files
    if not files: missing.append(p)
    name = f'{p["name"]} {p["version"]} ({p["license"]}) {p["repository"] or ""}'.rstrip()
    for f in files: texts.setdefault(f.read_text("utf-8", "replace").replace("\r\n", "\n").strip(), []).append(name)

sys.stdout.reconfigure(encoding="utf-8", newline="\n")
print("The following open-source libraries are compiled into the files that SwarmPatch distributes.\n"
      "They also contain the Rust standard library (MIT or Apache-2.0): https://www.rust-lang.org/policies/licenses\n")
for p in missing: print(f'{p["name"]} {p["version"]}: {p["license"]}, {p["repository"]} (its package has no separate license file)')
for text, names in sorted(texts.items(), key=lambda m: m[1]):
    print("\n" + "=" * 100 + "\n" + "\n".join(dict.fromkeys(names)) + "\n" + "-" * 100 + "\n" + text)
