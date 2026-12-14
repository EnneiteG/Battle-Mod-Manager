# Battle Mod Manager

English · [Français](README.fr.md)

A Windows mod manager by **EnneiteG** for the 2025 remaster of *Star Wars
Episode I: Jedi Power Battles*. Install mods from a folder or ZIP, switch
between them, and restore the files they replaced. You can use it with a mod
exported from [BMDBattle](https://github.com/EnneiteG/BMDBattle), the Blender
extension for editing the game’s models, or with a mod made by someone else.

## Run on Windows

1. Download **`Battle-Mod-Manager.exe`** from
   [Releases](https://github.com/EnneiteG/Battle-Mod-Manager/releases) and run it.
   This standalone Windows x64 executable needs no Python, Blender or Rust installation.
2. Choose your **game installation folder**. Under **Local mods**, click **Add a mod…**, choose a folder or ZIP, and
   review where its files will go. Use **Change destination…** to select another
   directory inside the game. Adding it to the list doesn’t install it.
3. Close the game, check the mods you want, then click **Install**.
   A green check marks an active mod; an empty circle marks an inactive one.
   If two mods conflict, the manager shows the affected files.
4. To uninstall a mod, check its box and click **Uninstall**. Unchecked mods
   keep their current state. Replaced files are restored
   to their previous state; files added by the mod are removed. The trash
   icon removes the library entry. If the mod is active,
   you also need to confirm that you want to uninstall it.
   If matching files were already present before activation, the manager
   doesn't rewrite them and leaves them in place when you deactivate the mod.

For a BMDBattle export, select the folder **containing** `res`, not `res`
itself. To install a newer version, use **Update…**. If the mod is already
active, confirming the update applies it immediately, so close the game first.

**Add mod directory…** lets you select a parent folder and imports its mods and newly detected folders and ZIPs into the
list without activating them. Under **Local mods**, **Watched directories** lists
the paths for this installation, including unavailable folders. Hover to see a full
path, click **Copy** to copy it, or click the heading to collapse the list.
The trash icon next to **Copy** stops watching the directory and removes its
inactive mods from the list without deleting
files or uninstalling mods. Adding it again rediscovers mods removed from the
list without activating them.

The **Language** menu switches between English
and French. The manager remembers the language and last game and stores its mod
library and backups in `%LOCALAPPDATA%\PowerBattle Mod Manager\`.

If a file was manually changed or deleted, uninstall lists its path.
**Keep changes and uninstall** leaves the listed paths untouched, uninstalls
the other files and marks the mod inactive. **Cancel** leaves it active.
Files still used by another active mod remain protected.

At startup and on **Refresh list**, the manager reloads folders and ZIPs from
watched directories. Updates to active mods and changes of source require confirmation.
**Cancel** keeps current versions and sources. **Refresh list** offers the changes again.
New and inactive mods are not installed. If a source disappears,
an inactive mod is removed from the list; an active mod can still be uninstalled
and displays a **Warning** label with a tooltip. Entries from inaccessible
directories are kept.

Local executable, library and script targets trigger a warning before installation.
Only verified GitHub catalog downloads are exempt, regardless of a local mod's name.
Imports are limited to 1 GiB of content, 50,000 entries and an 8 MiB manifest.
Windows disk space checks include a 64 MiB reserve.

Under **Local mods**, **Clean storage…** removes unused objects from the shared
cache. Backups and mods across all installations are retained. Cleanup is blocked
while recovery is pending.

## Install from the GitHub catalog

1. The **GitHub** tab lists packs from the `main` branch of the [mod repository](https://github.com/EnneiteG/Jedi-Power-Battles-Mods) on startup, even before you choose a game folder. Git and GitHub CLI are not required.
2. Choose the game folder and click **Download…**. The manager verifies and saves the mod without changing the game. When ready, close the game and click **Install** on the mod’s row.
3. The mod stays under **GitHub**, even offline. **Uninstall** keeps the download. The trash icon removes it from your library and asks you to confirm uninstallation if active. The catalog entry remains available while the mod is published.
4. Click **Refresh catalog** to check for updates. For active mods, review the files and confirm with **Apply update**. **View local** indicates a local import with the same name, which will not be overwritten.

Drag header dividers to resize columns. Double-click to reset the widths. Hover over a truncated name to see it in full.

The public catalog requires no GitHub account.

## Mod details

Click a name under **GitHub** or **Local mods** to open a resizable panel on the right. Click an image to enlarge it. Only the checkbox selects a mod for installation or removal.

Starting with 0.1.9, put `README.md` and optionally `README.fr.md` at the root of the folder or ZIP alongside `res/` or `files/`. The manager prefers your selected language and falls back to the other. Keep local sources accessible. GitHub details are available before downloading the mod, with bundled copies of known entries as a fallback.

The panel supports `#` headings, `##` subheadings, `-` bullets and images on their own lines, e.g. `![Council chamber](previews/council.jpg)`. Place up to four PNG or JPEG files directly in `previews/` (4 MiB each, up to 4096 pixels per side). Root README files (UTF-8, up to 128 KiB) and `previews/` are excluded from installation.

## Update the manager

The installed version is shown in the bottom-right corner. On startup the
manager checks GitHub for a newer stable release in the background. Click
**Check for updates** next to **Language** to check manually, including for
a version you previously skipped.

When an update is available, choose **Update and restart**, **Remind me later**
(next launch), or **Skip this version**. After confirmation, the manager
verifies the download’s SHA-256 digest, replaces the portable executable in
place, and restarts. No installer is needed. If the folder isn’t writable,
open the release page and replace the executable manually with the manager
closed. Your profile and mods are preserved.

## Switch between versions

The Windows builds share the existing profile format. Close one before opening
the other. The original executable, **`PowerBattle-Mod-Manager.exe`** is the legacy Python build. You can also run the Python source below. No conversion is needed
for the profile scenarios described in the [validation report](BILAN-RUST.fr.md).

## Build, run and test from source

Run these commands from the repository root in PowerShell, with the
stable Rust MSVC x64 toolchain and Visual Studio C++ Build Tools with a Windows
SDK. `rust-toolchain.toml` selects Rust 1.99.1 via rustup. The target directory isolates the
build outputs; `crt-static` links the C runtime into the executable.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.test-tmp/rust-gui-target'
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --locked --release --target x86_64-pc-windows-msvc --manifest-path rust/gui/Cargo.toml
$exe = Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc/release/Battle-Mod-Manager.exe'
& $exe
```

In another PowerShell, run the engine tests. The GUI scripts require an
interactive Windows desktop, and the transition script also requires Python
3.11 with Tkinter. For these scripts, `$exe` can be the absolute path to the
built or delivered Rust executable. The optional transition test requires a copy of the historical Python
executable `PowerBattle-Mod-Manager.exe` in `dist/`.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD '.test-tmp/rust-validation-engine'
cargo test --locked --manifest-path rust/engine/Cargo.toml
$exe = (Resolve-Path '.test-tmp/rust-gui-target/x86_64-pc-windows-msvc/release/Battle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-smoke.ps1 $exe
$reference = (Resolve-Path 'dist/PowerBattle-Mod-Manager.exe').Path
powershell -NoProfile -File rust/compat/gui-transition.ps1 $exe $reference
```

The scripts create isolated profiles and synthetic game directories. See
[profile format and test procedures](rust/compat/README.md).

### Pre-release dependency checks

Run these checks manually before tagging. Vulnerabilities and yanked versions fail the check.
Review maintenance warnings too, including those for other platforms.

```powershell
cargo install cargo-audit --version 0.23.0 --locked
cargo audit --deny yanked --file rust/engine/Cargo.lock
cargo audit --deny yanked --file rust/gui/Cargo.lock
```

### Python reference

```powershell
py -3.11 -B tools/mod_app.py
py -3.11 -B -m unittest discover -s tests -v
```
