#!/usr/bin/env python3
"""Erzeugt die Lizenzhinweise der Rust-Bibliotheken, die im fertigen Programm stecken.

Aufruf (vor `cargo deb`):  python3 tools/lizenzen.py

Schreibt nach target/lizenzen/:
  RUST-BIBLIOTHEKEN.txt                 Hinweise aller Abhängigkeiten laut Cargo.lock
  RUST-STANDARDBIBLIOTHEK.html.gz       Hinweis der verwendeten Rust-Version
Bricht ab, wenn eine Bibliothek keinen Lizenztext mitliefert (dann den Text aus deren Repository als
tools/lizenztexte/NAME.txt ablegen) oder eine Lizenz nicht in KNOWN steht (dann Vereinbarkeit mit der GPL prüfen).
"""
import gzip, json, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target/lizenzen"
EXTRA = ROOT / "tools/lizenztexte"
TARGETS = ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu")
# Mit der GPL-3.0 vereinbare Lizenzen
KNOWN = {"MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "0BSD", "ISC", "Zlib", "Unlicense", "Unicode-3.0"}
FILES = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense)([-_.].*)?$", re.I)


def run(*cmd):
    return subprocess.run(cmd, cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def linked():
    """Name und Version aller Bibliotheken, die ins Programm gelinkt werden (ohne Makros, Build- und Testhilfen)"""
    found = set()
    for t in TARGETS:
        tree = run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", t, "--prefix", "none", "-f", "{p}")
        found |= {(w[0], w[1].removeprefix("v")) for w in (line.split() for line in tree.splitlines()) if w}
    return found


def texts(name, folder):
    files = sorted(f for f in folder.rglob("*") if f.is_file() and f.suffix != ".rs" and FILES.match(f.name))
    result = [f.read_text(encoding="utf-8", errors="replace") for f in files]
    if not result and (EXTRA / f"{name}.txt").exists():
        result = [(EXTRA / f"{name}.txt").read_text(encoding="utf-8")]
    # Wo auch MIT, BSD o. Ä. zur Wahl steht, ist der lange Apache-Text entbehrlich.
    short = [t for t in result if not ("Apache License" in t and "TERMS AND CONDITIONS" in t)]
    return [t.replace("\r\n", "\n").strip("\n") for t in (short if any(is_licence(t) for t in short) else result)]


def is_licence(text):
    """Vollständiger Lizenztext, nicht nur ein Verweis wie in manchen COPYRIGHT-Dateien"""
    return re.search(r"Permission is hereby granted|Redistribution and use in source|Permission to use, copy|"
                     r"This software is provided 'as-is'|released into the public domain", " ".join(text.split())) is not None


def main():
    crates = {(p["name"], p["version"]): p for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]}
    groups, listing, errors = {}, [], []
    for key in sorted(linked()):
        p = crates[key]
        if p["source"] is None:  # das Programm selbst
            continue
        label, licence = " ".join(key), p["license"] or ""
        unknown = set(re.split(r"\s+(?:OR|AND|WITH)\s+|/", re.sub(r"[()]", "", licence))) - KNOWN
        if unknown:
            errors.append(f"{label}: Lizenz prüfen: {licence or 'keine Angabe'}")
        found = texts(key[0], Path(p["manifest_path"]).parent)
        if not found:
            errors.append(f"{label}: kein Lizenztext")
        listing.append(f"{label}  ({licence})  {p['repository'] or ''}".rstrip())
        for t in found:
            # Gleiche Texte erscheinen nur einmal, auch wenn der Umbruch abweicht.
            users = groups.setdefault(" ".join(t.split()), (t, []))[1]
            if label not in users:
                users.append(label)
    if errors:
        sys.exit("\n".join(errors))

    line = "=" * 100
    out = ["Hinweise zu den Rust-Bibliotheken in erechnung", "",
           "Erzeugt durch tools/lizenzen.py. Bei mehreren zur Wahl gestellten Lizenzen fehlt der Text der Apache-Lizenz,",
           "wenn ein anderer genügt; er steht in Apache-2.0.txt.", "", *listing]
    for text, users in groups.values():
        out += ["", line, *users, line, "", text]
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "RUST-BIBLIOTHEKEN.txt").write_text("\n".join(out) + "\n", encoding="utf-8")

    std = Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/COPYRIGHT-library.html"
    (OUT / "RUST-STANDARDBIBLIOTHEK.html.gz").write_bytes(gzip.compress(std.read_bytes(), mtime=0))
    print(f"{len(listing)} Bibliotheken, {len(groups)} verschiedene Texte -> {OUT}")


main()
