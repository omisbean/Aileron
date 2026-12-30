"""Writes THIRD-PARTY.txt: whose work is inside aileron.exe, and their licenses. Run it after changing Cargo.toml.

    python3 tools/licenses.py
"""
import json, pathlib, re, subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-gnu"

run = lambda *a: subprocess.run(["cargo", *a], cwd=ROOT, check=True, capture_output=True, text=True).stdout
used = set(run("tree", "--locked", "--target", TARGET, "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}").splitlines())
used = {tuple(line.split(" ")[:2]) for line in used if line}
meta = json.loads(run("metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET))

# The same text often comes with many packages, so each is printed once.
texts, missing = {}, []
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if (p["name"], "v" + p["version"]) not in used or p["name"] == "aileron":
        continue
    name = f'{p["name"]} {p["version"]} ({p["license"]})'
    files = sorted(f for f in pathlib.Path(p["manifest_path"]).parent.iterdir() if re.match(r"(?i)(licen[cs]e|copying|notice|unlicense)", f.name) and f.is_file())
    # Where there is a choice, the shorter MIT text is enough.
    mit = [f for f in files if "MIT" in f.name.upper()]
    if not files:
        missing.append(f'{name}, {p["repository"] or "https://crates.io/crates/" + p["name"]}')
    for f in mit if mit and " AND " not in p["license"] else files:
        text = "\n".join(line.rstrip() for line in f.read_text(errors="replace").strip().splitlines())
        texts.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(name)

own = [("Lato, and the digits made from it", "assets/Lato-OFL.txt"), ("Phosphor icons", "assets/Phosphor-LICENSE.txt"), ("The shaders, from egui-directx11", "assets/shaders/LICENSE.txt")]
parts = ["Aileron itself is under the license in LICENSE. The program also contains the work of others, listed here with their licenses."]
parts += [f"{who}\n\n{(ROOT / f).read_text().strip()}" for who, f in own]
parts += ["The Rust standard library (MIT OR Apache-2.0), https://github.com/rust-lang/rust"]
if missing:
    # Their texts, fetched by hand from where they are developed.
    parts += ["These packages come without a license text, so theirs is from where they are developed:\n\n" + "\n".join(missing) + "\n\n" + (ROOT / "tools/missing-licenses.txt").read_text().strip()]
parts += ["\n".join(dict.fromkeys(names)) + "\n\n" + text for text, names in sorted(texts.values(), key=lambda t: t[1][0])]
(ROOT / "THIRD-PARTY.txt").write_text(("\n\n" + "-" * 80 + "\n\n").join(parts) + "\n")
print(f"{len(used) - 1} packages, {len(texts)} license texts, {len(missing)} without a text")
