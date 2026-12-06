"""Regenerates THIRD_PARTY_LICENSES.md and assets/third_party.tsv: every library compiled into
the Windows .exe, its license, and the license texts its authors ship.

Run from the app folder: python tools/third_party_licenses.py
"""
import glob, hashlib, json, os, subprocess

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"], cwd=root))
pkgs = {p["id"]: p for p in meta["packages"]}
# only what is really built into the program (normal dependencies, not build tools)
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
me = meta["resolve"]["root"]
seen, stack = set(), [me]
while stack:
    i = stack.pop()
    for d in nodes[i]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]) and d["pkg"] not in seen:
            seen.add(d["pkg"])
            stack.append(d["pkg"])
crates = sorted((pkgs[i] for i in seen), key=lambda p: (p["name"].lower(), p["version"]))

MIT = """MIT License

Copyright (c) {who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""

texts = {}  # hash -> (title, text, [crates])
rows = []
for p in crates:
    d = os.path.dirname(p["manifest_path"])
    files = []
    for pat in ("LICENSE*", "LICENCE*", "COPYING*", "NOTICE*", "license*", "UNLICENSE*"):
        files += glob.glob(os.path.join(d, pat))
    files += glob.glob(os.path.join(d, "fonts", "*.txt"))  # licenses of bundled fonts (egui)
    files = sorted({f for f in files if os.path.isfile(f)})
    keys = []
    for f in files:
        t = open(f, encoding="utf-8", errors="replace").read().strip().replace("\r\n", "\n")
        h = hashlib.sha1(t.encode()).hexdigest()[:10]
        texts.setdefault(h, [os.path.basename(f), t, []])[2].append(f'{p["name"]} {p["version"]}')
        keys.append(h)
    if not files and "MIT" in (p.get("license") or ""):
        # some packages (egui's, for one) leave the license file out of the package: the standard
        # MIT text with their authors stands in for it
        who_ = ", ".join(a.split("<")[0].strip() for a in (p.get("authors") or [])) or f'os autores de {p["name"]}'
        t = MIT.format(who=who_)
        h = hashlib.sha1(t.encode()).hexdigest()[:10]
        texts.setdefault(h, ["LICENSE-MIT (texto padrão; o pacote não traz o arquivo)", t, []])[2].append(f'{p["name"]} {p["version"]}')
        keys.append(h)
    lic = p.get("license") or "ver texto"
    repo = p.get("repository") or ""
    authors = ", ".join(a.split("<")[0].strip() for a in (p.get("authors") or []))
    rows.append((p["name"], p["version"], lic, repo, authors, keys))

with open(os.path.join(root, "assets", "third_party.tsv"), "w", encoding="utf-8", newline="\n") as f:
    for n, v, l, r, a, _ in rows:
        f.write(f"{n}\t{v}\t{l}\t{r}\n")

out = ["# Licenças de terceiros", "",
       "O Open Optimizer é distribuído sob **MIT OR Apache-2.0** (veja `LICENSE-MIT` e `LICENSE-APACHE`).",
       f"O programa inclui as {len(rows)} bibliotecas de código aberto abaixo. Cada uma continua sob a licença dos seus autores;",
       "os textos completos, como eles os publicam, estão no fim deste arquivo.", "",
       "| Biblioteca | Versão | Licença | Autores |", "|---|---|---|---|"]
for n, v, l, r, a, _ in rows:
    name = f"[{n}]({r})" if r else n
    out.append(f"| {name} | {v} | {l} | {a.replace('|', '/')} |")
out += ["", "As fontes Segoe UI usadas na interface vêm do próprio Windows e não são distribuídas com o programa.", "", "## Textos das licenças", ""]
for h, (title, t, who) in sorted(texts.items(), key=lambda kv: kv[1][2][0].lower()):
    out += [f"### {title} — {', '.join(who)}", "", "```", t, "```", ""]
with open(os.path.join(root, "THIRD_PARTY_LICENSES.md"), "w", encoding="utf-8", newline="\n") as f:
    f.write("\n".join(out))
print(len(rows), "bibliotecas,", len(texts), "textos de licença distintos")
missing = [n for n, v, l, r, a, k in rows if not k]
print("sem arquivo de licença:", missing)
