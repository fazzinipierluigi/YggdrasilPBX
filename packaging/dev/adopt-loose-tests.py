#!/usr/bin/env python3
"""Porta nel binario unico tests/it/ i file di test scritti col vecchio layout.

Uso: packaging/dev/adopt-loose-tests.py [radice del checkout]

Serve dopo il merge di develop in un branch nato prima del binario unico per
crate (o quando un file nuovo finisce per sbaglio in tests/):
- sposta ogni tests/<nome>.rs (salvo i binari separati elencati in
  SEPARATE_BINARIES di tests/it/main.rs) in tests/it/ e lo dichiara come
  modulo in main.rs;
- `mod common;` (e gli altri moduli condivisi) diventano `use crate::...;`,
  i percorsi di include_str!, include_bytes! e #[path] salgono di un livello;
- gli snapshot insta in tests/snapshots/ o senza prefisso in
  tests/it/snapshots/ prendono il prefisso `it__` del modulo.
Il test `every_test_file_is_compiled` di ogni crate controlla il risultato.
"""
import pathlib
import re
import subprocess
import sys

root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()
SHARED = ("common", "services_fake", "dialplan")


def git_mv(src: pathlib.Path, dst: pathlib.Path):
    dst.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "mv", "-f", str(src), str(dst)], cwd=root, check=True)


def adopt(crate: pathlib.Path):
    tests = crate / "tests"
    main = tests / "it" / "main.rs"
    if not main.is_file():
        return
    text = main.read_text()
    m = re.search(r"const SEPARATE_BINARIES: &\[&str\] = &\[(.*?)\];", text, re.S)
    separate = set(re.findall(r'"([^"]+)"', m.group(1))) if m else set()
    moved = []
    for f in sorted(tests.glob("*.rs")):
        if f.stem in separate:
            continue
        dst = tests / "it" / f.name
        git_mv(f, dst)
        body = dst.read_text()
        body = re.sub(r"^mod (%s);" % "|".join(SHARED), r"use crate::\1;", body, flags=re.M)
        body = re.sub(r'(include_str!|include_bytes!)\("', r'\1("../', body)
        body = re.sub(r'#\[path = "', '#[path = "../', body)
        body = body.replace('"/tests/snapshots', '"/tests/it/snapshots')
        dst.write_text(body)
        moved.append(f.stem)
    if moved:
        lines = text.split("\n")
        mods = [i for i, l in enumerate(lines) if re.fullmatch(r"mod [a-z0-9_]+;", l)]
        names = sorted({lines[i][4:-1] for i in mods} | set(moved))
        shared = [n for n in names if n in SHARED]
        rest = [n for n in names if n not in SHARED]
        new = [f"mod {n};" for n in shared + rest]
        lines[mods[0] : mods[-1] + 1] = new
        main.write_text("\n".join(lines))
    snaps = []
    for d in (tests / "snapshots", tests / "it" / "snapshots"):
        for s in sorted(d.glob("*.snap")) if d.is_dir() else []:
            if s.name.startswith("it__"):
                continue
            dst = tests / "it" / "snapshots" / f"it__{s.name}"
            git_mv(s, dst)
            body = dst.read_text()
            body = re.sub(r"^source: (.*?)/tests/(?!it/)", r"source: \1/tests/it/", body, count=1, flags=re.M)
            dst.write_text(body)
            snaps.append(s.name)
    if moved or snaps:
        print(f"{crate.relative_to(root)}: moduli {moved}, snapshot {len(snaps)}")


for crate in sorted((root / "crates").iterdir()):
    adopt(crate)
