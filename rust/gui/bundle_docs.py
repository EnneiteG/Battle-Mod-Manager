"""Refresh the read-only fallback for offline GitHub entries: py bundle_docs.py <Mods>."""
from pathlib import Path
import json
import subprocess
import sys
from zipfile import ZipFile, ZipInfo

root = Path(sys.argv[1])
files = sorted(p for pattern in ("*/README.md", "*/README.fr.md", "*/previews/*")
               for p in root.glob(pattern) if p.is_file() and not p.is_symlink()
               and p.suffix.lower() in {".md", ".jpg", ".jpeg", ".png"})
if not files:
    raise SystemExit("No mod documentation found")
# Pin fallback downloads to a commit and the same blob hashes as GitHub's tree API.
commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
entries = subprocess.check_output(["git", "ls-tree", "-r", "-t", "-l", "-z", commit], cwd=root)
tree = []
for line in entries.decode("utf-8").split("\0"):
    if not line:
        continue
    meta, path = line.split("\t", 1)
    mode, kind, sha, size = meta.split()
    tree.append(dict(path=path, mode=mode, sha=sha, size=None if size == "-" else int(size)))
snapshot = dict(commit=commit, tree=tree, truncated=False)
(Path(__file__).parent / "assets/catalog-index.json").write_text(
    json.dumps(snapshot, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
with ZipFile(Path(__file__).parent / "assets/catalog-docs.zip", "w") as archive:
    for path in files:
        archive.writestr(ZipInfo(path.relative_to(root).as_posix()), path.read_bytes())
