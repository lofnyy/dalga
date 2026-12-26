#!/usr/bin/env python3
"""Dağıtılan dosyaların içine derlenen kütüphanelerin lisanslarını yazar: lisanslar.py > LISANSLAR.txt"""
import json, pathlib, subprocess, sys

HEDEFLER = ["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"]
komut = ["cargo", "metadata", "--format-version", "1", "--locked"]
for h in HEDEFLER: komut += ["--filter-platform", h]
veri = json.loads(subprocess.check_output(komut, cwd=pathlib.Path(__file__).parent))
paketler = {p["id"]: p for p in veri["packages"]}
dugumler = {n["id"]: n for n in veri["resolve"]["nodes"]}
bizim = set(veri["workspace_members"])

# Yalnızca programın içine girenler: test, derleme ve makro kütüphaneleri dağıtılmaz.
icinde, sira = set(), list(bizim)
while sira:
    k = sira.pop()
    if k in icinde or any("proc-macro" in t["kind"] for t in paketler[k]["targets"]): continue
    icinde.add(k)
    sira += [d["pkg"] for d in dugumler[k]["deps"] if any(t["kind"] is None for t in d["dep_kinds"])]

metinler, eksik = {}, []
for p in sorted((paketler[k] for k in icinde - bizim), key=lambda p: p["name"]):
    klasor = pathlib.Path(p["manifest_path"]).parent
    d = sorted(f for f in klasor.iterdir() if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "copyright", "unlicense")))
    # "MIT ya da Apache" diyen kütüphaneyi MIT ile kullanıyoruz.
    if " OR " in (p["license"] or "").replace("/", " OR ") and "MIT" in p["license"]: d = [f for f in d if "mit" in f.name.lower()] or d
    if not d: eksik.append(p)
    ad = f'{p["name"]} {p["version"]} ({p["license"]}) {p["repository"] or ""}'.rstrip()
    for f in d: metinler.setdefault(f.read_text("utf-8", "replace").replace("\r\n", "\n").strip(), []).append(ad)

sys.stdout.reconfigure(encoding="utf-8", newline="\n")
print("The following open-source libraries are compiled into the files that Dalga distributes.\n"
      "They also contain the Rust standard library (MIT or Apache-2.0): https://www.rust-lang.org/policies/licenses\n")
for p in eksik: print(f'{p["name"]} {p["version"]}: {p["license"]}, {p["repository"]} (its package has no separate license file)')
for metin, adlar in sorted(metinler.items(), key=lambda m: m[1]):
    print("\n" + "=" * 100 + "\n" + "\n".join(dict.fromkeys(adlar)) + "\n" + "-" * 100 + "\n" + metin)
