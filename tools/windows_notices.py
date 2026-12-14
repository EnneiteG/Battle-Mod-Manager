"""Refresh Windows notices from the locked, locally built Cargo dependencies."""
from pathlib import Path
import os
import subprocess

root = Path(__file__).resolve().parents[1]
output = root / "THIRD-PARTY-NOTICES.txt"
old = output.read_text(encoding="utf-8-sig")
# Upstream license texts obtained separately for packages missing them on crates.io.
supplement = old[old.index("emilk/egui ? LICENSE-APACHE"):]
registry = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/src"
tree = subprocess.check_output([
    "cargo", "tree", "--locked", "--offline", "--prefix", "none",
    "--target", "x86_64-pc-windows-msvc", "--manifest-path", "rust/gui/Cargo.toml",
    "--format", "{p} {l}",
], cwd=root, text=True)
packages = sorted({
    line.replace(" (*)", "").replace(" v", "-", 1).replace(" ", ": ", 1)
    for line in tree.splitlines() if not line.startswith("powerbattle-")
})
groups = {}
for package in packages:
    name = package.split(":", 1)[0]
    directory = next(registry.glob(f"index.crates.io-*/{name}"))
    files = sorted(directory.glob("LICENSE*"))
    if name.startswith("epaint_default_fonts-"):
        files.extend(directory / "fonts" / f for f in ("OFL.txt", "UFL.txt"))
    for path in files:
        if path.is_file() and path.name != "LICENSE-GPLv2":  # self_cell: Apache-2.0 option
            text = path.read_text(encoding="utf-8-sig").strip()
            groups.setdefault(text, []).append(path.relative_to(directory.parent).as_posix())

sections = [old.splitlines()[0], "\n".join(packages)]
for text, sources in groups.items():
    sections.extend(("\n".join(sources), text))
sections.append(supplement.strip())
result = "\n\n".join(sections)
output.write_text("\n".join(line.rstrip() for line in result.splitlines()) + "\n",
                  encoding="utf-8", newline="\n")
