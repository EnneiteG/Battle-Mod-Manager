use powerbattle_engine::{Error, Manager, PreviewKind, Profile};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

struct TestLibrary {
    tmp: TempDir,
    game: PathBuf,
    home: PathBuf,
}

impl TestLibrary {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        let home = tmp.path().join("home");
        fs::create_dir(&game).unwrap();
        Self { tmp, game, home }
    }

    fn open(&self) -> Manager {
        Manager::open(&self.home, &self.game).unwrap()
    }

    fn pack(&self, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let dir = self.tmp.path().join(name);
        for (rel, bytes) in files {
            put(dir.join(rel), bytes);
        }
        dir
    }

    fn zip(&self, name: &str, files: &[(&str, &[u8])], compression: CompressionMethod) -> PathBuf {
        let archive = self.tmp.path().join(name);
        let mut zip = ZipWriter::new(File::create(&archive).unwrap());
        let options = SimpleFileOptions::default().compression_method(compression);
        for (name, data) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
        archive
    }

    fn db(&self) -> PathBuf {
        fs::read_dir(self.home.join("installations"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }
}

fn put(path: impl AsRef<Path>, data: &[u8]) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn sha(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

#[cfg(windows)]
#[test]
fn persists_files_beyond_win32_max_path() {
    let library = TestLibrary::new();
    let home = library.home.join("p".repeat(200));
    let payload = library.pack("payload", &[("files/res/example.bin", b"mod")]);
    let watched = library.tmp.path().join("watched");
    fs::create_dir(&watched).unwrap();
    let mut manager = Manager::open(&home, &library.game).unwrap();
    manager.watch(&watched).unwrap();
    let preview = manager.preview(payload, None).unwrap();
    manager.register("example", preview.spec, false).unwrap();
    assert_eq!(manager.apply(["example"]).unwrap(), 1);
    drop(manager);
    let manager = Manager::open(&home, &library.game).unwrap();
    assert_eq!(manager.state().active, ["example"]);
    assert_eq!(
        fs::read(library.game.join("res/example.bin")).unwrap(),
        b"mod"
    );
}

#[test]
fn github_download_survives_restart_without_activation_and_removes_cleanly() {
    let lib = TestLibrary::new();
    let path = lib.game.join("res/sample");
    put(&path, b"original");
    let mut manager = lib.open();
    let source = lib.pack("download", &[("res/sample", b"downloaded")]);
    let spec = manager.preview(&source, None).unwrap().spec;
    let tree = "a".repeat(40);
    manager.register("Local", spec.clone(), false).unwrap();
    assert!(manager.save_github_mod("local", spec.clone(), &tree).is_err());
    manager.save_github_mod("Online", spec.clone(), &tree).unwrap();
    drop(manager);
    fs::remove_dir_all(source).unwrap();
    let mut manager = lib.open();
    assert_eq!(manager.state().mods["Online"].github_revision(), Some(tree.as_str()));
    assert!(manager.state().active.is_empty());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    manager.remove("Online").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"original");
    manager.save_github_mod("Online", spec.clone(), &tree).unwrap();
    manager.apply(["Online"]).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"downloaded");
    assert!(manager.save_github_mod("Online", spec, &"b".repeat(40)).is_err());
    manager.remove("Online").unwrap();
    assert!(!manager.state().mods.contains_key("Online"));
    assert!(manager.state().mods.contains_key("Local"));
    assert_eq!(fs::read(&path).unwrap(), b"original");
}

#[test]
fn github_update_is_atomic_and_does_not_take_over_local_imports() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let file = library.game.join("res/sample");
    put(&file, b"original");
    let one = library.pack("download1", &[("res/sample", b"v1")]);
    let two = library.pack("download2", &[("res/sample", b"v2")]);
    let v1 = manager.preview(one, None).unwrap().spec;
    let v2 = manager.preview(two, None).unwrap().spec;
    let first = "a".repeat(40);
    let second = "b".repeat(40);
    manager.register("Manual", v1.clone(), false).unwrap();
    assert!(manager.install_github_mod("manual", v2.clone(), &second).is_err());
    manager.install_github_mod("Online", v1, &first).unwrap();
    put(&file, b"user edit");
    assert!(manager.install_github_mod("Online", v2.clone(), &second).is_err());
    assert_eq!(manager.state().mods["Online"].github_revision(), Some(first.as_str()));
    assert_eq!(fs::read(&file).unwrap(), b"user edit");
    put(&file, b"v1");
    manager.install_github_mod("Online", v2, &second).unwrap();
    drop(manager);
    let mut manager = library.open();
    let watched = library.pack("watched/Online", &[("res/sample", b"other")]);
    manager.watch(watched.parent().unwrap()).unwrap();
    manager.refresh_repositories().unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"v2");
    assert_eq!(manager.state().mods["Online"].github_revision(), Some(second.as_str()));
    manager.remove("Online").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"original");
}

#[test]
fn zip_preview_update_inactive_then_active_and_restore() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let original = library.game.join("res/sound/sample");
    put(&original, b"\x00original\xff");
    put(library.game.join("unrelated"), b"keep");
    let v1 = library.zip(
        "download.zip",
        &[("wrapper/files/sample", b"v1")],
        CompressionMethod::Deflated,
    );
    let preview = manager.preview(&v1, Some("res/sound")).unwrap();
    assert_eq!(preview.name, "download");
    assert_eq!(preview.entries[0].kind, PreviewKind::Replace);
    manager.register("voice", preview.spec, false).unwrap();
    let v2 = library.zip(
        "v2.zip",
        &[
            ("wrapper/res/sound/sample", b"v2"),
            ("wrapper/res/sound/old-addition", b"old"),
        ],
        CompressionMethod::Bzip2,
    );
    let preview = manager.preview(&v2, None).unwrap();
    manager.register("voice", preview.spec, true).unwrap();
    assert_eq!(fs::read(&original).unwrap(), b"\x00original\xff");
    assert_eq!(manager.apply(["voice"]).unwrap(), 2);
    assert_eq!(fs::read(&original).unwrap(), b"v2");
    let v3 = library.pack(
        "v3",
        &[
            ("res/sound/sample", b"v3"),
            ("res/sound/new-addition", b"new"),
        ],
    );
    let preview = manager.preview(&v3, None).unwrap();
    manager.register("voice", preview.spec, true).unwrap();
    assert_eq!(fs::read(&original).unwrap(), b"v3");
    assert!(!original.with_file_name("old-addition").exists());
    fs::read(original.with_file_name("new-addition")).unwrap();
    drop(manager);
    let mut manager = library.open();
    assert_eq!(manager.state().active, ["voice"]);
    assert_eq!(manager.remove("voice").unwrap(), 2);
    assert_eq!(fs::read(&original).unwrap(), b"\x00original\xff");
    assert!(!original.with_file_name("new-addition").exists());
    assert_eq!(fs::read(library.game.join("unrelated")).unwrap(), b"keep");
}

#[test]
fn conflicts_and_external_changes_do_not_touch_files() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    manager
        .add(library.pack("one", &[("asset", b"1")]))
        .unwrap();
    manager
        .add(library.pack("two", &[("asset", b"2")]))
        .unwrap();
    manager
        .add(library.pack("same", &[("asset", b"1")]))
        .unwrap();
    manager
        .add(library.pack("nested", &[("asset/inside", b"nested")]))
        .unwrap();
    assert!(matches!(
        manager.apply(["one", "two"]),
        Err(Error::Conflicts(_))
    ));
    assert!(matches!(
        manager.apply(["one", "nested"]),
        Err(Error::Conflicts(_))
    ));
    let asset = library.game.join("asset");
    assert!(!asset.exists());
    assert_eq!(manager.apply(["one", "same"]).unwrap(), 1);
    put(&asset, b"outside");
    assert!(manager.apply(std::iter::empty::<&str>()).is_err());
    assert_eq!(fs::read(&asset).unwrap(), b"outside");
    assert_eq!(manager.state().active, ["one", "same"]);
    assert!(!library.db().join("pending.json").exists());
}

#[test]
fn linked_pair_survives_reopen_toggle_and_rejects_an_unknown_revision() {
    let lib = TestLibrary::new();
    put(lib.game.join("asset"), b"abcd");
    let patch = |result: &[u8], writes: serde_json::Value| json!({
        "base_sha256": sha(b"abcd"), "result_sha256": sha(result), "writes": writes,
    });
    let store = |name: &str, data: serde_json::Value| {
        lib.pack(name, &[("powerbattle-patch.json", &serde_json::to_vec(
            &json!({"format": 1, "targets": {"asset": data}})
        ).unwrap())])
    };
    let mut council = patch(b"xbcd", json!([[0, "78"]]));
    council["paired"] = json!({sha(b"ybcd"): patch(b"xycd", json!([[0, "7879"]]))});
    let mut manager = lib.open();
    manager.add(store("Council", council)).unwrap();
    manager.add(store("Fixes", patch(b"ybcd", json!([[0, "79"]])))).unwrap();
    manager.add(store("Sprites", patch(b"abc!", json!([[3, "21"]])))).unwrap();
    for (names, expected) in [
        (vec!["Fixes"], "ybcd"), (vec!["Sprites","Fixes","Council"], "xyc!"),
        (vec!["Council"], "xbcd"), (vec!["Council","Fixes"], "xycd"), (vec![], "abcd"),
    ] {
        assert!(manager.conflicts(&names).is_empty());
        manager.apply(names).unwrap();
        assert_eq!(fs::read(lib.game.join("asset")).unwrap(), expected.as_bytes());
        drop(manager);
        manager = lib.open();
    }
    manager.add(store("Other revision", patch(b"zbcd", json!([[0, "7a"]])))).unwrap();
    assert!(matches!(manager.apply(["Council", "Other revision"]), Err(Error::Conflicts(_))));
    assert_eq!(fs::read(lib.game.join("asset")).unwrap(), b"abcd");
}

#[test]
fn confirmed_uninstall_keeps_external_edits_and_releases_the_files() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    put(library.game.join("font"), b"original");
    put(library.game.join("menu"), b"original menu");
    manager.add(library.pack("Interface", &[
        ("font", b"mod font"), ("menu", b"mod menu"), ("extra", b"added"), ("missing", b"mod"),
    ])).unwrap();
    manager.apply(["Interface"]).unwrap();
    put(library.game.join("font"), b"my font");
    let none = Vec::<String>::new();
    let Err(Error::ModifiedOnUninstall(first)) = manager.apply(&none) else { panic!("expected confirmation") };
    assert_eq!(first, ["font".to_string()].into());
    fs::remove_file(library.game.join("missing")).unwrap();
    let Err(Error::ModifiedOnUninstall(all)) = manager.apply_preserving(&none, &first) else { panic!("expected new confirmation") };
    assert_eq!(all, ["font".to_string(), "missing".to_string()].into());
    assert_eq!(manager.state().active, ["Interface"]);
    assert_eq!(fs::read(library.game.join("menu")).unwrap(), b"mod menu");
    assert!(!library.db().join("pending.json").exists());
    assert_eq!(manager.apply_preserving(&none, &all).unwrap(), 2);
    drop(manager);
    let mut manager = library.open();
    assert!(manager.state().active.is_empty() && manager.state().last.is_empty());
    assert!(manager.state().mods.contains_key("Interface"));
    assert_eq!(fs::read(library.game.join("font")).unwrap(), b"my font");
    assert_eq!(fs::read(library.game.join("menu")).unwrap(), b"original menu");
    assert!(!library.game.join("missing").exists() && !library.game.join("extra").exists());
    manager.apply(["Interface"]).unwrap();
    manager.apply(&none).unwrap();
    assert_eq!(fs::read(library.game.join("font")).unwrap(), b"my font");
}

#[test]
fn confirmation_cannot_skip_a_file_still_owned_by_another_mod() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    for name in ["one", "two"] {
        manager.add(library.pack(name, &[("font", b"same")])).unwrap();
    }
    manager.apply(["one", "two"]).unwrap();
    put(library.game.join("font"), b"outside");
    let keep = ["font".to_string()].into();
    assert!(matches!(manager.remove_preserving("one", &keep), Err(Error::Invalid(..))));
    assert_eq!(manager.state().active, ["one", "two"]);
    put(library.game.join("font"), b"same");
    manager.remove("two").unwrap();
    put(library.game.join("font"), b"outside");
    assert!(matches!(manager.remove("one"), Err(Error::ModifiedOnUninstall(_))));
    manager.remove_preserving("one", &keep).unwrap();
    assert!(manager.state().mods.is_empty());
    assert_eq!(fs::read(library.game.join("font")).unwrap(), b"outside");
}

#[test]
fn infers_complete_suffix_and_allows_ambiguous_path_to_be_remapped() {
    let library = TestLibrary::new();
    let manager = library.open();
    put(library.game.join("res/model/hero/body"), b"base");
    let pack = library.pack(
        "skin",
        &[
            ("skin/hero/body", b"modified"),
            ("README.md", b"documentation"),
        ],
    );
    let preview = manager.preview(&pack, None).unwrap();
    assert_eq!(preview.prefix, "res/model/");
    assert_eq!(preview.entries[0].path, "res/model/hero/body");
    assert_eq!(preview.entries.len(), 1);
    put(library.game.join("res/other/hero/body"), b"base");
    assert!(matches!(
        manager.preview(&pack, None),
        Err(Error::AmbiguousDestination)
    ));
    let preview = manager.preview(&pack, Some("res/other")).unwrap();
    assert_eq!(preview.entries[0].path, "res/other/hero/body");
}

#[test]
fn imports_lzma_archive_written_by_python_zipfile() {
    // Recorded from Python 3.11 zipfile.ZipFile with ZIP_LZMA and the default
    // properties. This exercises the ZIP flavor of LZMA without needing Python.
    let bytes = hex::decode(concat!(
        "504b03043f0002000e00000021005387279b210000000d000000180000007772",
        "61707065642f66696c65732f73616d706c652e62696e090405005d0000800000",
        "00140e2fbfe5269572bd7ee6bcf77a1014a6fff8fda000504b01023f003f0002",
        "000e00000021005387279b210000000d00000018000000000000000000000080",
        "0100000000777261707065642f66696c65732f73616d706c652e62696e504b05",
        "06000000000100010046000000570000000000",
    ))
    .unwrap();
    let library = TestLibrary::new();
    let archive = library.tmp.path().join("lzma.zip");
    put(&archive, &bytes);
    let mut manager = library.open();
    manager.add(&archive).unwrap();
    manager.apply(["lzma"]).unwrap();
    assert_eq!(
        fs::read(library.game.join("sample.bin")).unwrap(),
        b"\x00LZMA sample\xff"
    );
}

#[test]
fn rejects_traversal_links_duplicate_targets_and_bad_zip_crc() {
    let library = TestLibrary::new();
    let manager = library.open();
    let escape = library.zip(
        "escape.zip",
        &[("../escape", b"x")],
        CompressionMethod::Stored,
    );
    assert!(manager.preview(escape, None).is_err());
    assert!(!library.tmp.path().join("escape").exists());
    let reserved = library.zip(
        "reserved.zip",
        &[("files/CoM¹.txt", b"x")],
        CompressionMethod::Stored,
    );
    assert!(manager.preview(reserved, None).is_err());
    let duplicate = library.zip(
        "duplicate.zip",
        &[("a", b"x"), ("A", b"x")],
        CompressionMethod::Stored,
    );
    assert!(manager.preview(duplicate, None).is_err());
    let duplicate = library.tmp.path().join("exact-duplicate.zip");
    let mut zip = rawzip::ZipArchiveWriter::new(File::create(&duplicate).unwrap());
    for data in [b"first".as_slice(), b"second"] {
        let (mut entry, config) = zip.new_file("same").start().unwrap();
        let mut writer = config.wrap(&mut entry);
        writer.write_all(data).unwrap();
        let (_, descriptor) = writer.finish().unwrap();
        entry.finish(descriptor).unwrap();
    }
    zip.finish().unwrap();
    assert!(manager.preview(duplicate, None).is_err());
    let symlink = library.tmp.path().join("link.zip");
    let mut zip = ZipWriter::new(File::create(&symlink).unwrap());
    zip.add_symlink("alias", "../outside", SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    assert!(manager.preview(symlink, None).is_err());
    let damaged = library.zip(
        "damaged.zip",
        &[("asset", b"synthetic CRC content")],
        CompressionMethod::Stored,
    );
    let mut bytes = fs::read(&damaged).unwrap();
    let offset = bytes
        .windows(b"synthetic CRC content".len())
        .position(|slice| slice == b"synthetic CRC content")
        .unwrap();
    bytes[offset] ^= 0xff;
    put(&damaged, &bytes);
    assert!(manager.preview(damaged, None).is_err());
    assert!(manager.state().mods.is_empty());
}

#[test]
fn damaged_backup_blocks_restoration_before_any_game_write() {
    let library = TestLibrary::new();
    let old = library.game.join("old");
    let extra = library.game.join("extra");
    put(&old, b"personal");
    let mut manager = library.open();
    manager
        .add(library.pack("pack", &[("extra", b"bonus"), ("old", b"new")]))
        .unwrap();
    manager.apply(["pack"]).unwrap();
    put(
        library.home.join("objects").join(sha(b"personal")),
        b"damaged",
    );
    assert!(manager.remove("pack").is_err());
    assert_eq!(manager.state().active, ["pack"]);
    assert_eq!(fs::read(&old).unwrap(), b"new");
    assert_eq!(fs::read(&extra).unwrap(), b"bonus");
    assert!(!library.db().join("pending.json").exists());
}

#[test]
fn declarative_patches_compose_and_preserve_original_bytes() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let asset = library.game.join("payload");
    put(&asset, b"abcdef");
    let write = |name, offset, value, result: &[u8]| {
        let manifest = json!({
            "format": 1,
            "targets": { "payload": {
                "base_sha256": sha(b"abcdef"),
                "result_sha256": sha(result),
                "writes": [[offset, value]],
            } }
        });
        library.pack(
            name,
            &[("powerbattle-patch.json", manifest.to_string().as_bytes())],
        )
    };
    manager.add(write("A", 0, "58 59", b"XYcdef")).unwrap();
    manager.add(write("B", 5, "21 3f", b"abcde!?")).unwrap();
    manager.add(write("Both", 1, "5a", b"aZcdef")).unwrap();
    manager.add(write("Corrupt", 0, "58", b"wrong")).unwrap();
    assert!(matches!(
        manager.apply(["A", "Both"]),
        Err(Error::Conflicts(_))
    ));
    assert!(manager.apply(["Corrupt"]).is_err());
    assert_eq!(fs::read(&asset).unwrap(), b"abcdef");
    assert_eq!(manager.apply(["A", "B"]).unwrap(), 1);
    assert_eq!(fs::read(&asset).unwrap(), b"XYcde!?");
    assert_eq!(manager.apply(["B"]).unwrap(), 1);
    assert_eq!(fs::read(&asset).unwrap(), b"abcde!?");
    manager.apply(std::iter::empty::<&str>()).unwrap();
    assert_eq!(fs::read(&asset).unwrap(), b"abcdef");
}

#[test]
fn documentation_is_excluded_from_folder_and_wrapped_zip_payloads() {
    let lib = TestLibrary::new();
    let manager = lib.open();
    let folder = lib.pack("Info", &[("README.md", b"english"), ("README.fr.md", b"fr"),
        ("previews/example.jpg", b"preview"), ("res/sample.bin", b"payload")]);
    let zip = lib.zip("Info.zip", &[("Info/README.md", b"english"), ("Info/README.fr.md", b"fr"),
        ("Info/previews/example.jpg", b"preview"), ("Info/res/sample.bin", b"payload")], CompressionMethod::Stored);
    for path in [folder, zip] {
        let preview = manager.preview(&path, None).unwrap();
        assert_eq!(preview.spec.targets().collect::<Vec<_>>(), ["res/sample.bin"]);
        assert!(preview.spec.import_source().is_some());
    }
}

#[test]
fn watched_catalog_never_installs_or_readds_removed_mods() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let parent = library.tmp.path().join("downloads");
    let a = parent.join("A/files/one");
    put(&a, b"a");
    put(parent.join("A/readme.md"), b"docs");
    manager.watch(&parent).unwrap();
    assert_eq!(manager.scan_repositories().unwrap().added, ["A"]);
    assert!(!library.game.join("one").exists());
    manager.apply(["A"]).unwrap();
    assert!(!library.game.join("readme.md").exists());
    let archive = library.zip("B.zip", &[("two", b"b")], CompressionMethod::Stored);
    fs::rename(&archive, parent.join("B.zip")).unwrap();
    drop(manager);
    let mut manager = library.open();
    assert_eq!(manager.scan_repositories().unwrap().added, ["B"]);
    assert_eq!(manager.state().active, ["A"]);
    assert!(!library.game.join("two").exists());
    manager.remove("B").unwrap();
    assert!(manager.scan_repositories().unwrap().added.is_empty());
    assert_eq!(fs::read(library.game.join("one")).unwrap(), b"a");
}

#[test]
fn unwatch_resets_only_that_directory_even_when_offline() {
    let lib = TestLibrary::new();
    let mut manager = lib.open();
    let parent = lib.tmp.path().join("watched");
    let other = lib.tmp.path().join("other");
    put(parent.join("Active/files/one"), b"active");
    put(parent.join("Hidden/files/two"), b"folder");
    put(other.join("Ignored/files/three"), b"other");
    put(other.join("Kept/files/five"), b"kept");
    put(parent.join("Inactive/files/six"), b"inactive");
    let archive = lib.zip("Pack.zip", &[("four", b"zip")], CompressionMethod::Stored);
    fs::rename(archive, parent.join("Pack.zip")).unwrap();
    manager.watch(&parent).unwrap();
    manager.watch(&other).unwrap();
    manager.scan_repositories().unwrap();
    manager.apply(["Active"]).unwrap();
    for name in ["Hidden", "Ignored"] {
        manager.remove(name).unwrap();
    }
    let offline = lib.tmp.path().join("offline");
    fs::rename(&parent, &offline).unwrap();
    manager.unwatch(&parent).unwrap();
    assert!(!manager.state().mods.contains_key("Inactive"));
    assert!(!manager.state().mods.contains_key("Pack"));
    assert!(manager.state().mods.contains_key("Kept"));
    drop(manager);
    fs::rename(&offline, &parent).unwrap();
    let mut manager = lib.open();
    let scan = manager.refresh_repositories().unwrap();
    assert_eq!(scan.watched_directories, [other]);
    assert!(scan.added.is_empty());
    assert_eq!(manager.state().active, ["Active"]);
    assert_eq!(fs::read(lib.game.join("one")).unwrap(), b"active");
    manager.watch(&parent).unwrap();
    let mut added = manager.scan_repositories().unwrap().added;
    added.sort();
    assert_eq!(added, ["Hidden", "Inactive", "Pack"]);
    assert_eq!(manager.state().active, ["Active"]);
    assert!(!lib.game.join("two").exists());
    assert!(!lib.game.join("four").exists());
    assert!(manager.scan_repositories().unwrap().added.is_empty());
}

#[test]
fn refresh_prunes_only_absent_inactive_mods_and_rediscovers_returning_sources() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let parent = library.tmp.path().join("watched");
    for name in ["Active", "Gone", "Manual"] {
        put(parent.join(name).join("files/one"), b"a");
    }
    manager.add(library.pack("Manual", &[("two", b"b")])).unwrap();
    manager.watch(&parent).unwrap();
    manager.scan_repositories().unwrap();
    manager.apply(["Active"]).unwrap();
    // Older catalogues only know the filenames seen in each watched directory.
    drop(manager);
    let file = library.db().join("state.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    state["mods"]["Gone"].as_object_mut().unwrap().remove("import_source");
    fs::write(file, serde_json::to_vec(&state).unwrap()).unwrap();
    let mut manager = library.open();
    let offline = parent.with_file_name("offline");
    fs::rename(&parent, &offline).unwrap();
    let scan = manager.refresh_repositories().unwrap();
    assert_eq!(scan.watched_directories, [parent.clone()]);
    assert!(scan.removed.is_empty());
    assert_eq!(scan.errors.len(), 1);
    fs::create_dir(&parent).unwrap();
    let scan = manager.scan_repositories().unwrap();
    assert_eq!(scan.watched_directories, [parent.clone()]);
    assert!(scan.removed.is_empty());
    let scan = manager.refresh_repositories().unwrap();
    assert_eq!(scan.removed, ["Gone"]);
    assert_eq!(scan.missing_active, ["Active".to_string()].into());
    assert!(manager.state().mods.contains_key("Manual"));
    assert_eq!(manager.state().active, ["Active"]);
    assert_eq!(fs::read(library.game.join("one")).unwrap(), b"a");
    manager.apply(Vec::<String>::new()).unwrap();
    assert!(!library.game.join("one").exists());
    fs::rename(offline.join("Gone"), parent.join("Gone")).unwrap();
    let scan = manager.refresh_repositories().unwrap();
    assert_eq!(scan.added, ["Gone"]);
    assert_eq!(scan.removed, ["Active"]);
    assert!(manager.refresh_repositories().unwrap().removed.is_empty());
}

#[test]
fn refresh_updates_installed_packs_together_and_reloads_an_inactive_zip() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let parent = library.tmp.path().join("watched");
    for name in ["Interface", "Shared"] {
        put(parent.join(name).join("files/font"), b"old font");
    }
    let zip = library.zip("watched/Extra.zip", &[("extra", b"v1")], CompressionMethod::Stored);
    manager.watch(&parent).unwrap();
    manager.refresh_repositories().unwrap();
    manager.apply(["Interface", "Shared"]).unwrap();
    put(parent.join("Interface/files/font"), b"corrected font");
    put(parent.join("Shared/files/font"), b"corrected font");
    library.zip("watched/Extra.zip", &[("new", b"v2")], CompressionMethod::Stored);
    // Simulate an existing profile without source or destination metadata.
    drop(manager);
    let file = library.db().join("state.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for spec in state["mods"].as_object_mut().unwrap().values_mut() {
        spec.as_object_mut().unwrap().remove("import_source");
        spec.as_object_mut().unwrap().remove("import_destination");
    }
    put(file, &serde_json::to_vec(&state).unwrap());
    let mut manager = library.open();
    let scan = manager.refresh_repositories().unwrap();
    assert!(scan.errors.is_empty());
    assert!(scan.updated.is_empty());
    assert_eq!(scan.proposals.keys().map(String::as_str).collect::<Vec<_>>(), ["Extra", "Interface", "Shared"]);
    assert_eq!(fs::read(library.game.join("font")).unwrap(), b"old font");
    manager.approve_updates(scan.proposals).unwrap();
    assert_eq!(fs::read(library.game.join("font")).unwrap(), b"corrected font");
    assert!(!library.game.join("new").exists());
    assert!(manager.refresh_repositories().unwrap().updated.is_empty());
    fs::remove_file(zip).unwrap();
    manager.apply(["Extra"]).unwrap();
    assert_eq!(fs::read(library.game.join("new")).unwrap(), b"v2");
    assert!(!library.game.join("extra").exists());
}

#[test]
fn refresh_preserves_remapping_and_retries_after_external_edit() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let parent = library.tmp.path().join("watched");
    let source = parent.join("Download");
    put(source.join("files/font"), b"v1");
    fs::create_dir(library.game.join("custom")).unwrap();
    let preview = manager.preview(&source, Some("custom")).unwrap();
    manager.register("Interface", preview.spec, false).unwrap();
    manager.watch(&parent).unwrap();
    manager.apply(["Interface"]).unwrap();
    let installed = library.game.join("custom/font");
    put(&installed, b"manual");
    put(source.join("files/font"), b"corrected");
    let scan = manager.refresh_repositories().unwrap();
    assert!(manager.approve_updates(scan.proposals).is_err());
    assert!(scan.updated.is_empty() && scan.added.is_empty());
    assert_eq!(fs::read(&installed).unwrap(), b"manual");
    put(&installed, b"v1");
    let proposals = manager.refresh_repositories().unwrap().proposals;
    put(source.join("files/font"), b"not reviewed");
    manager.approve_updates(proposals).unwrap();
    assert_eq!(fs::read(installed).unwrap(), b"corrected");
    assert!(!library.game.join("font").exists());
}

#[test]
fn source_change_requires_approval_even_for_inactive_mods() {
    let lib = TestLibrary::new();
    let mut m = lib.open();
    let old = lib.pack("first/Pack", &[("files/test", b"v1")]);
    let new = lib.pack("second/Pack", &[("files/test", b"v2")]);
    m.watch(old.parent().unwrap()).unwrap();
    m.scan_repositories().unwrap();
    m.watch(new.parent().unwrap()).unwrap();
    fs::remove_dir_all(&old).unwrap();
    let scan = m.refresh_repositories().unwrap();
    assert_eq!(m.state().mods["Pack"].import_source(), Some(old.as_path()));
    assert_eq!(scan.proposals["Pack"].import_source(), Some(new.as_path()));
    m.approve_updates(scan.proposals).unwrap();
    assert_eq!(m.state().mods["Pack"].import_source(), Some(new.as_path()));
    assert!(!lib.game.join("test").exists());
}

#[test]
fn only_catalog_origin_exempts_executable_targets() {
    let lib = TestLibrary::new();
    let mut m = lib.open();
    let dir = lib.pack("Pack", &[("files/Mod.DLL", b"fixture"), ("files/icon.png", b"img")]);
    let spec = m.preview(dir, None).unwrap().spec;
    assert_eq!(spec.sensitive_targets().collect::<Vec<_>>(), ["mod.dll"]);
    m.save_github_mod("Pack", spec, &"1".repeat(40)).unwrap();
    assert!(m.state().mods["Pack"].sensitive_targets().next().is_none());
}

#[test]
fn oversized_manifest_is_rejected_before_parsing() {
    let lib = TestLibrary::new();
    let m = lib.open();
    let dir = lib.pack("Pack", &[("files/icon", b"ok")]);
    File::create(dir.join("powerbattle-patch.json")).unwrap().set_len(8 * 1024 * 1024 + 1).unwrap();
    assert!(m.preview(dir, None).unwrap_err().to_string().contains("too large"));
    assert!(!lib.home.join("objects").exists());
}

#[test]
fn cleanup_protects_all_installations_and_blocks_on_pending_journal() {
    let lib = TestLibrary::new();
    let profile = Profile::open(&lib.home).unwrap();
    let mut m = profile.manager(&lib.game).unwrap();
    put(lib.game.join("one"), b"original");
    m.add(lib.pack("Pack", &[("files/one", b"active")])).unwrap();
    m.apply(["Pack"]).unwrap();
    let journal = lib.db().join("pending.json");
    let other = lib.tmp.path().join("second-installation");
    fs::create_dir(&other).unwrap();
    let mut second = profile.manager(&other).unwrap();
    second.add(lib.pack("Other", &[("files/two", b"other")])).unwrap();
    second.add(lib.pack("Unused", &[("files/three", b"unused")])).unwrap();
    second.remove("Unused").unwrap();
    put(&journal, b"{}");
    assert!(profile.clean_unused().is_err());
    fs::remove_file(journal).unwrap();
    assert_eq!(profile.clean_unused().unwrap(), 6);
    assert_eq!(profile.clean_unused().unwrap(), 0);
    m.remove("Pack").unwrap();
    assert_eq!(fs::read(lib.game.join("one")).unwrap(), b"original");
    second.apply(["Other"]).unwrap();
    assert_eq!(fs::read(other.join("two")).unwrap(), b"other");
}

#[test]
fn refresh_keeps_a_mod_until_its_last_watched_source_disappears() {
    let library = TestLibrary::new();
    let mut manager = library.open();
    let parent = library.tmp.path().join("watched");
    put(parent.join("Example/files/one"), b"a");
    let other = library.tmp.path().join("other");
    fs::create_dir(&other).unwrap();
    let zip = library.zip("example.ZIP", &[("one", b"a")], CompressionMethod::Stored);
    fs::rename(zip, other.join("example.ZIP")).unwrap();
    manager.watch(&parent).unwrap();
    manager.watch(&other).unwrap();
    assert_eq!(manager.refresh_repositories().unwrap().added.len(), 1);
    fs::remove_dir_all(parent.join("Example")).unwrap();
    assert!(manager.refresh_repositories().unwrap().removed.is_empty());
    fs::remove_file(other.join("example.ZIP")).unwrap();
    assert_eq!(manager.refresh_repositories().unwrap().removed.len(), 1);
    assert!(manager.state().mods.is_empty());
}

#[test]
fn profile_keeps_preferences_catalogues_and_exclusive_access() {
    let library = TestLibrary::new();
    let profile = Profile::open(&library.home).unwrap();
    assert!(matches!(Profile::open(&library.home), Err(Error::Locked)));
    assert!(profile.preferences().unwrap().ignored_manager_version.is_none());
    profile.ignore_manager_version("0.2.0".into()).unwrap();
    profile.set_language("fr").unwrap();
    profile.set_last_game(&library.game).unwrap();
    let mut manager = profile.manager(&library.game).unwrap();
    let mut stale = profile.manager(&library.game).unwrap();
    manager
        .add(library.pack("one", &[("asset", b"1")]))
        .unwrap();
    assert!(stale.add(library.pack("two", &[("asset", b"2")])).is_err());
    let game2 = library.tmp.path().join("second game");
    fs::create_dir(&game2).unwrap();
    let another = profile.manager(&game2).unwrap();
    assert!(another.state().mods.is_empty());
    drop(profile);
    assert!(matches!(Profile::open(&library.home), Err(Error::Locked)));
    drop((manager, stale, another));
    let profile = Profile::open(&library.home).unwrap();
    assert_eq!(profile.preferences().unwrap().language, "fr");
    assert_eq!(profile.preferences().unwrap().ignored_manager_version.as_deref(), Some("0.2.0"));
    assert_eq!(
        profile.last_game().unwrap().unwrap(),
        profile.manager(&library.game).unwrap().root()
    );
}

#[test]
fn journal_recovers_or_preserves_unexpected_external_change() {
    let library = TestLibrary::new();
    let extra = library.game.join("extra");
    let old = library.game.join("old");
    put(&old, b"original");
    let mut manager = library.open();
    manager
        .add(library.pack("pack", &[("extra", b"added"), ("old", b"new")]))
        .unwrap();
    drop(manager);
    put(
        library.home.join("objects").join(sha(b"original")),
        b"original",
    );
    put(&extra, b"added");
    put(&old, b"outside");
    let journal = library.db().join("pending.json");
    let data = json!({
        "id": "1234567890abcdef1234567890abcdef",
        "changes": { "extra": [null, sha(b"added")], "old": [sha(b"original"), sha(b"new")] }
    });
    put(&journal, data.to_string().as_bytes());
    assert!(Manager::open(&library.home, &library.game).is_err());
    assert_eq!(fs::read(&old).unwrap(), b"outside");
    assert_eq!(fs::read(&extra).unwrap(), b"added");
    assert!(journal.exists());
    put(&old, b"new");
    let manager = library.open();
    assert!(manager.state().active.is_empty());
    assert_eq!(fs::read(&old).unwrap(), b"original");
    assert!(!extra.exists());
    assert!(!journal.exists());
}

#[cfg(windows)]
#[test]
fn windows_write_failure_rolls_back_earlier_replacement() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    let library = TestLibrary::new();
    let old = library.game.join("old");
    put(&old, b"personal");
    let blocked = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&old)
        .unwrap();
    let mut manager = library.open();
    manager
        .add(library.pack("pack", &[("extra", b"bonus"), ("old", b"new")]))
        .unwrap();
    assert!(manager.apply(["pack"]).is_err());
    assert!(!library.game.join("extra").exists());
    assert_eq!(fs::read(&old).unwrap(), b"personal");
    assert!(!library.db().join("pending.json").exists());
    drop((blocked, manager));
    let mut manager = library.open();
    assert!(manager.state().active.is_empty());
    assert_eq!(manager.apply(["pack"]).unwrap(), 2);
}
