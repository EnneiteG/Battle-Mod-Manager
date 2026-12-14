"""Refresh the read-only fallback for offline GitHub entries: py bundle_docs.py <Mods>."""
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

root = Path(sys.argv[1])
files = sorted(p for pattern in ("*/README.md", "*/README.fr.md", "*/previews/*")
               for p in root.glob(pattern) if p.is_file() and not p.is_symlink()
               and p.suffix.lower() in {".md", ".jpg", ".jpeg", ".png"})
if not files:
    raise SystemExit("No mod documentation found")
with ZipFile(Path(__file__).parent / "assets/catalog-docs.zip", "w") as archive:
    for path in files:
        archive.writestr(ZipInfo(path.relative_to(root).as_posix()), path.read_bytes())
