"""Windows transition fixtures. No reads from the user's real profile."""

import argparse
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import portable_mods as python_engine


RUNS = Path(__file__).resolve().parent / ".runs"
ADDED = "res/added.bin"
REPLACED = "res/replaced.bin"
OTHER = "res/other.bin"
UNMANAGED = "res/unmanaged.bin"
WATCHED = "res/watched.bin"
ORIGINAL = bytes.fromhex("00 ff 42 61 73 65 0d 0a 80")
V1 = {ADDED: b"\x00added-v1\xff", REPLACED: b"\xffreplacement-v1\x00"}
V2 = {ADDED: b"\x00added-v2\xfe", REPLACED: b"\xfereplacement-v2\x00"}
OTHER_BYTES = b"\x80other-mod\x00"
UNMANAGED_BYTES = b"\x00unmanaged\xfd"
WATCHED_BYTES = b"\x00watched-zip\xff"
EXTERNAL_BYTES = b"\x00external-edit\xff"
CRASH_EXIT = 73
ACTIVE = ["Primary", "Survivor"]
CATALOG = ["Detected", *ACTIVE]


def plain(path):
    """Reject symlinks and junctions in a fixture path, whether present or not."""
    for member in (*reversed(path.parents), path):
        try:
            attributes = member.lstat().st_file_attributes
        except FileNotFoundError:
            continue
        if attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError(f"Reparse point: {member}")
    return path


def layout(run):
    run = Path(os.path.abspath(run))
    if run.parent != RUNS or not run.name.startswith("transition-"):
        raise ValueError(f"Fixture must be a direct child of {RUNS}")
    plain(run)
    if not run.is_dir():
        raise ValueError(f"Missing fixture: {run}")
    game = plain(run / "jeu fictif É")
    local = plain(run / "Local")
    home = plain(local / "PowerBattle Mod Manager")
    return game, local, home


def installation(game, home):
    key = hashlib.sha256(os.path.normcase(str(game.resolve(strict=True))).encode()).hexdigest()
    return plain(home / "installations" / key)


def contents(path):
    path = plain(path)
    return path.read_bytes() if path.exists() else None


def read_json(path):
    return json.loads(plain(path).read_text(encoding="utf-8"))


def write_payload(root, payload):
    for relative, data in payload.items():
        path = plain(root / relative)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def isolated_environment(run, local):
    scratch = plain(run / "scratch")
    return {**os.environ, "LOCALAPPDATA": str(local), "TMP": str(scratch), "TEMP": str(scratch)}


def prepare(run):
    game, local, home = layout(run)
    plain(run / "scratch").mkdir()
    write_payload(game, {REPLACED: ORIGINAL, UNMANAGED: UNMANAGED_BYTES})
    write_payload(run / "Primary" / "files", V1)
    write_payload(run / "update-payload" / "files", V2)
    write_payload(run / "Survivor" / "files", {OTHER: OTHER_BYTES})
    downloads = run / "downloads"
    downloads.mkdir()
    with ZipFile(downloads / "Detected.zip", "w") as archive:
        archive.writestr(f"wrapper/files/{WATCHED}", WATCHED_BYTES)


def seed(run):
    game, _, home = layout(run)
    downloads = run / "downloads"
    manager = python_engine.Manager(home, game)
    assert manager.add(run / "Primary") == "Primary"
    assert manager.add(run / "Survivor") == "Survivor"
    manager.watch(downloads)
    with patch.object(tempfile, "tempdir", str(run / "scratch")):
        assert manager.scan_repositories() == (["Detected"], [])
    assert contents(game / ADDED) is None
    assert contents(game / REPLACED) == ORIGINAL
    assert manager.apply(ACTIVE) == 3

    # Same serialization as mod_app.open_game and mod_app.set_language.
    python_engine.save(home / "last-game.json", str(manager.root))
    python_engine.save(home / "preferences.json", {"language": "fr"})


def seed_application(run):
    """Drive the original Tk callbacks; only provide fixed picker responses."""
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk

    import mod_app

    game, _, _ = layout(run)
    picker = [str(path) for path in (game, run / "Primary", run / "Survivor", run / "downloads")]

    def widgets(root):
        for child in root.winfo_children():
            yield child
            yield from widgets(child)

    def button(root, kind, text):
        return next(widget for widget in widgets(root)
                    if isinstance(widget, kind) and widget.cget("text") == text)

    def review(root, dialog):
        accept = button(dialog, ttk.Button, "Ajouter à la liste")
        assert not accept.instate(["disabled"])
        accept.invoke()

    def actions(root):
        try:
            gear = next(widget for widget in widgets(root) if isinstance(widget, ttk.Menubutton))
            root.nametowidget(gear.cget("menu")).invoke(2)
            for label in ("Choisir le dossier du jeu…", "Ajouter un dossier de mod…",
                          "Ajouter un dossier de mod…", "Ajouter un répertoire de mods…"):
                button(root, ttk.Button, label).invoke()
            for name in ACTIVE:
                button(root, ttk.Checkbutton, name).invoke()
            button(root, ttk.Button, "Appliquer la sélection").invoke()
            assert not picker
        finally:
            root.destroy()

    def unexpected_dialog(title, text, **kwargs):
        raise AssertionError(f"{title}: {text}")

    with (patch.object(tk.Tk, "mainloop", actions),
          patch.object(tk.Tk, "wait_window", review),
          patch.object(filedialog, "askdirectory", side_effect=lambda **_: picker.pop(0)),
          patch.object(messagebox, "showerror", side_effect=unexpected_dialog),
          patch.object(messagebox, "showinfo", side_effect=unexpected_dialog)):
        mod_app.main()


def interrupt_python(run, case):
    game, _, home = layout(run)
    verify(run, "seed")
    manager = python_engine.Manager(home, game)
    _, spec, _ = manager.preview(run / "update-payload")
    actual_write = python_engine.write

    def write_then_exit(path, data):
        actual_write(path, data)
        if (case == "interrupted" and path == game / ADDED
                or case == "committed" and path == manager.statefile):
            os._exit(CRASH_EXIT)

    # Exit the process in the real transaction, bypassing Manager.apply's finally.
    with patch.object(python_engine, "write", write_then_exit):
        manager.register("Primary", spec, update=True)
    raise AssertionError("Expected Python transaction to be interrupted")


def verify(run, stage):
    game, _, home = layout(run)
    db = installation(game, home)
    state_file = db / "state.json"
    state = read_json(state_file)
    seed_state = contents(run / "seed-state.json")
    assert state["root"] == str(game.resolve(strict=True)), state["root"]
    assert read_json(home / "last-game.json") == state["root"]
    assert read_json(home / "preferences.json")["language"] == "fr"
    assert read_json(db / "repositories.json") == {
        str((run / "downloads").resolve(strict=True)): ["detected.zip"]
    }

    primary = V2 if stage in ("committed", "updated") else V1
    installed = list(ACTIVE)
    catalog = list(CATALOG)
    last = {OTHER: hashlib.sha256(OTHER_BYTES).hexdigest()}
    if stage == "removed":
        installed.remove("Primary")
        catalog.remove("Primary")
        image = {REPLACED: ORIGINAL, ADDED: None}
    else:
        image = dict(primary)
        last.update({path: hashlib.sha256(data).hexdigest() for path, data in primary.items()})

    if stage == "interrupted":
        image[ADDED] = V2[ADDED]
    if stage == "external":
        image[REPLACED] = EXTERNAL_BYTES
    image.update({OTHER: OTHER_BYTES, UNMANAGED: UNMANAGED_BYTES, WATCHED: None})
    for relative, expected in image.items():
        observed = contents(game / relative)
        assert observed == expected, (relative, expected, observed)

    assert sorted(state["active"]) == installed, state["active"]
    assert sorted(state["mods"]) == catalog, state["mods"]
    assert state["last"] == last, state["last"]
    if stage in ("seed", "interrupted", "external"):
        assert contents(state_file) == seed_state, "Committed state changed"

    original_hash = hashlib.sha256(ORIGINAL).hexdigest()
    assert state["base"][REPLACED] == original_hash
    assert state["base"][ADDED] is None
    assert contents(home / "objects" / original_hash) == ORIGINAL
    payloads = {"Survivor": {OTHER: OTHER_BYTES}, "Detected": {WATCHED: WATCHED_BYTES}}
    if "Primary" in catalog:
        payloads["Primary"] = primary
    for name, payload in payloads.items():
        files = state["mods"][name]["files"]
        assert set(files) == set(payload)
        assert state["mods"][name]["patches"] == {}
        for relative, data in payload.items():
            fingerprint = hashlib.sha256(data).hexdigest()
            assert files[relative] == fingerprint, (name, relative)
            assert contents(home / "objects" / fingerprint) == data

    journal = db / "pending.json"
    if stage in ("interrupted", "committed"):
        pending = read_json(journal)
        assert (pending["id"] == state["transaction"]) == (stage == "committed")
        assert pending["changes"] == {
            path: [hashlib.sha256(version[path]).hexdigest() for version in (V1, V2)]
            for path in V1
        }
        for path, versions in pending["changes"].items():
            for version, fingerprint in zip((V1, V2), versions):
                assert contents(home / "objects" / fingerprint) == version[path]
    else:
        assert contents(journal) is None, "Pending transaction remains"


@contextmanager
def deny_replacement(path):
    """Permit reads/writes; deny the delete-sharing needed by atomic replacement."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    open_file = kernel.CreateFileW
    open_file.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                          wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    open_file.restype = wintypes.HANDLE
    close = kernel.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    close.restype = wintypes.BOOL
    generic_read, share_read_write, open_existing, normal = 0x80000000, 3, 3, 0x80
    handle = open_file(str(plain(path)), generic_read, share_read_write, None,
                       open_existing, normal, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        yield
    finally:
        close(handle)


def main():
    if os.name != "nt" or not __debug__:
        raise SystemExit("Run under Windows Python without -O.")
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    new = commands.add_parser("new")
    new.add_argument("case", choices=("seed", "app", "interrupted", "committed"), default="seed", nargs="?")
    for command in ("check", "launch", "check-lock", "block-write", "external-edit", "_interrupt", "_app"):
        sub = commands.add_parser(command)
        sub.add_argument("run", type=Path)
        if command in ("check", "_interrupt"):
            choices = ("interrupted", "committed")
            if command == "check":
                choices += ("seed", "updated", "removed", "external")
            sub.add_argument("stage", choices=choices)
        if command == "launch":
            sub.add_argument("exe", type=Path)
        if command == "check-lock":
            sub.add_argument("status", choices=("held", "free"))
    args = parser.parse_args()

    if args.command == "new":
        plain(RUNS).mkdir(exist_ok=True)
        run = Path(tempfile.mkdtemp(prefix="transition-", dir=RUNS))
        prepare(run)
        game, local, home = layout(run)
        if args.case == "app":
            subprocess.run([sys.executable, "-B", __file__, "_app", str(run)],
                           env=isolated_environment(run, local), check=True)
        else:
            seed(run)
        (run / "seed-state.json").write_bytes((installation(game, home) / "state.json").read_bytes())
        if args.case in ("interrupted", "committed"):
            child = subprocess.run(
                [sys.executable, "-B", __file__, "_interrupt", str(run), args.case],
                env=isolated_environment(run, local),
            )
            assert child.returncode == CRASH_EXIT, child.returncode
        verify(run, "seed" if args.case == "app" else args.case)
        print(run)
        return

    run = Path(os.path.abspath(args.run))
    game, local, home = layout(run)
    if args.command == "check":
        verify(run, args.stage)
        print(f"OK: {args.stage}")
    elif args.command == "external-edit":
        verify(run, "seed")
        write_payload(game, {REPLACED: EXTERNAL_BYTES})
        verify(run, "external")
        print("OK: external")
    elif args.command == "block-write":
        verify(run, "seed")
        with deny_replacement(game / REPLACED):
            input(f"Blocking atomic replacement of {REPLACED}. Press Enter to release. ")
    elif args.command == "_interrupt":
        interrupt_python(run, args.stage)
    elif args.command == "_app":
        if os.environ.get("LOCALAPPDATA") != str(local) or home.exists():
            raise ValueError("The original application requires a fresh isolated test profile.")
        seed_application(run)
    elif args.command == "check-lock":
        import errno
        import msvcrt

        with plain(home / "app.lock").open("a+b") as guard:
            try:
                msvcrt.locking(guard.fileno(), msvcrt.LK_NBLCK, 1)
            except OSError as error:
                if error.errno != errno.EACCES or args.status != "held":
                    raise
            else:
                assert args.status == "free", "Python's profile lock is not held"
        print(f"OK: lock {args.status}")
    elif args.command == "launch":
        db = installation(game, home)
        downloads = plain(run / "downloads")
        assert read_json(home / "last-game.json") == str(game.resolve(strict=True))
        assert read_json(db / "state.json")["root"] == str(game.resolve(strict=True))
        assert set(read_json(db / "repositories.json")) == {str(downloads.resolve(strict=True))}
        exe = args.exe.resolve(strict=True)
        return subprocess.run([str(exe)], cwd=game, env=isolated_environment(run, local)).returncode


if __name__ == "__main__":
    sys.exit(main())
