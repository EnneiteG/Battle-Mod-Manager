use crate::updates::https_get;
use eframe::egui;
use powerbattle_engine::{Manager, Preview};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs::File,
    io::Write,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use url::Url;
use zip::{ZipWriter, write::SimpleFileOptions};

const REPO: &str = "EnneiteG/Jedi-Power-Battles-Mods";
const MAX_TREE: u64 = 8 * 1024 * 1024;
const MAX_FILE: u64 = 100 * 1024 * 1024;
const MAX_PACK: u64 = 512 * 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Deserialize)]
struct Object {
    sha: String,
}
#[derive(Deserialize)]
struct Branch {
    object: Object,
}
#[derive(Deserialize)]
struct Tree {
    tree: Vec<Entry>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Snapshot {
    commit: String,
    #[serde(flatten)]
    data: Tree,
}

fn snapshot() -> Result<Snapshot> {
    Ok(serde_json::from_slice(include_bytes!("../assets/catalog-index.json"))?)
}

pub fn bundled_catalog() -> Result<Vec<Pack>> {
    let saved = snapshot()?;
    if !oid(&saved.commit) {
        return Err("Invalid bundled catalog".into());
    }
    index(&saved.commit, saved.data)
}

#[derive(Clone, Deserialize)]
struct Entry {
    path: String,
    mode: String,
    sha: String,
    size: Option<u64>,
}

#[derive(Clone)]
pub struct Pack {
    pub name: String,
    folder: String,
    pub revision: String,
    pub size: u64,
    commit: String,
    files: Vec<Entry>,
    docs: BTreeMap<String, Entry>,
}

// Fetching the index never needs the game profile lock. A slow or unreachable
// GitHub must not block opening a game, local operations or closing the app.
pub struct CatalogRequest(Receiver<std::result::Result<Vec<Pack>, String>>);

impl CatalogRequest {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(list("").map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        Self(rx)
    }

    pub fn take(&self) -> Option<std::result::Result<Vec<Pack>, String>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("GitHub: connection interrupted / connexion interrompue".into())),
        }
    }
}

#[derive(Clone, Default)]
pub struct Progress {
    done: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
}

impl Progress {
    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

fn oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn api(path: &str, accept: &str, limit: u64, token: &str) -> Result<Vec<u8>> {
    https_get(
        &format!("https://api.github.com/repos/{REPO}/{path}"),
        limit,
        90,
        None,
        Some(accept),
        token,
    )
}

pub fn list(token: &str) -> Result<Vec<Pack>> {
    let json = "application/vnd.github+json";
    let branch: Branch =
        serde_json::from_slice(&api("git/ref/heads/main", json, 64 * 1024, token)?)?;
    let commit = branch.object.sha;
    if !oid(&commit) {
        return Err("Invalid commit / Commit invalide".into());
    }
    // Avoid a second API call when the published tree is already embedded.
    if let Ok(saved) = snapshot() && saved.commit == commit {
        return index(&commit, saved.data);
    }
    let tree = api(
        &format!("git/trees/{commit}?recursive=1"),
        json,
        MAX_TREE,
        token,
    )?;
    index(&commit, serde_json::from_slice(&tree)?)
}

fn index(commit: &str, data: Tree) -> Result<Vec<Pack>> {
    if data.truncated {
        return Err("Incomplete catalog / Catalogue incomplet".into());
    }
    let mut packs = BTreeMap::new();
    for e in &data.tree {
        if e.mode == "040000" && !e.path.starts_with('.') && !e.path.contains('/') && oid(&e.sha) {
            packs.insert(
                e.path.clone(),
                Pack {
                    name: e.path.clone(),
                    folder: e.path.clone(),
                    revision: e.sha.clone(),
                    commit: commit.into(),
                    files: vec![],
                    docs: BTreeMap::new(),
                    size: 0,
                },
            );
        }
    }
    // Hash only installable root entries, in Git tree order. Adding a README
    // shouldn't trigger an update for players who already have the same mod.
    let mut roots = BTreeMap::<String, Vec<u8>>::new();
    for mut e in data.tree {
        let Some((name, path)) = e.path.split_once('/') else {
            continue;
        };
        let Some(pack) = packs.get_mut(name) else {
            continue;
        };
        if matches!(path, "README.md" | "README.fr.md") || path.starts_with("previews/") {
            if matches!(e.mode.as_str(), "100644" | "100755") && oid(&e.sha)
                && e.size.is_some_and(|s| s <= 4 * 1024 * 1024) {
                let key = path.to_owned();
                e.path.clone_from(&key);
                pack.docs.insert(key, e);
            }
            continue;
        }
        if matches!(path, "res" | "files" | "powerbattle-patch.json") && oid(&e.sha) {
            let root = roots.entry(name.into()).or_default();
            root.extend(format!("{} {path}\0", e.mode.trim_start_matches('0')).as_bytes());
            for i in (0..40).step_by(2) {
                root.push(u8::from_str_radix(&e.sha[i..i+2],16)?);
            }
        }
        if e.mode == "040000"
            || !(path == "powerbattle-patch.json"
                || path.starts_with("files/")
                || path.starts_with("res/"))
        {
            continue;
        }
        let size = e.size.ok_or("Missing file size")?;
        if !matches!(e.mode.as_str(), "100644" | "100755")
            || !oid(&e.sha)
            || path.contains('\\')
            || path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == "..")
            || size > MAX_FILE
            || pack.size + size > MAX_PACK
            || pack.files.len() >= 4_000
        {
            return Err(format!("Unsupported pack / Pack non pris en charge : {name}").into());
        }
        pack.size += size;
        e.path = path.into();
        pack.files.push(e);
    }
    for (name, root) in roots {
        let mut hash = Sha1::new();
        hash.update(format!("tree {}\0", root.len()));
        hash.update(root);
        packs.get_mut(&name).unwrap().revision = format!("{:x}", hash.finalize());
    }
    Ok(packs
        .into_values()
        .filter(|p| !p.files.is_empty())
        .collect())
}

impl Pack {
    pub fn document(&self, path: &str, limit: u64) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.docs.get(path) else { return Ok(None) };
        if file.size.unwrap() > limit { return Err("File too large / Fichier trop volumineux".into()); }
        self.bytes(file, "").map(Some)
    }

    pub fn count(&self) -> usize {
        self.files.len()
    }

    fn bytes(&self, file: &Entry, token: &str) -> Result<Vec<u8>> {
        let size = file.size.unwrap();
        let bytes = if token.is_empty() {
            // Pinned raw URLs keep large public packs outside the REST API rate limit.
            let mut url = Url::parse(&format!(
                "https://raw.githubusercontent.com/{REPO}/{}",
                self.commit
            ))?;
            url.path_segments_mut()
                .unwrap()
                .push(&self.folder)
                .extend(file.path.split('/'));
            https_get(url.as_str(), size.max(1), 90, None, None, "")?
        } else {
            api(
                &format!("git/blobs/{}", file.sha),
                "application/vnd.github.raw+json",
                size.max(1),
                token,
            )?
        };
        let mut hash = Sha1::new();
        hash.update(format!("blob {size}\0"));
        hash.update(&bytes);
        if bytes.len() as u64 != size || format!("{:x}", hash.finalize()) != file.sha {
            return Err(format!(
                "File verification failed / Fichier non conforme : {}",
                file.path
            )
            .into());
        }
        Ok(bytes)
    }

    pub fn preview(
        &self,
        manager: &Manager,
        token: &str,
        progress: &Progress,
        ctx: &egui::Context,
    ) -> Result<Preview> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("download.zip");
        let mut zip = ZipWriter::new(File::create(&path)?);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut names = BTreeSet::new();
        for file in &self.files {
            if progress.cancelled() {
                return Err("Cancelled / Annulé".into());
            }
            if !names.insert(file.path.to_lowercase()) {
                return Err("Duplicate file / Fichier en double".into());
            }
            zip.start_file(&file.path, options)?;
            zip.write_all(&self.bytes(file, token)?)?;
            progress.done.fetch_add(1, Ordering::Relaxed);
            ctx.request_repaint();
        }
        drop(zip.finish()?);
        if progress.cancelled() {
            return Err("Cancelled / Annulé".into());
        }
        // The same ZIP path validation, destination checks and object store as manual import.
        let mut preview = manager.preview(path, Some(""))?;
        preview.name.clone_from(&self.name);
        Ok(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree(path: &str, mode: &str) -> Tree {
        let id = "1".repeat(40);
        serde_json::from_value(json!({"truncated":false, "tree":[
            {"mode":"040000", "path":"Pack", "sha":id},
            {"mode":"040000", "path":".github", "sha":id},
            {"mode":"040000", "path":"docs", "sha":id},
            {"mode":"100644", "path":"docs/about.md","sha":id,"size":12},
            {"mode":mode,"path":path,"sha":id,"size":12}]}))
        .unwrap()
    }

    #[test]
    fn bundled_catalog_has_pinned_downloads_and_documentation() {
        let packs = bundled_catalog().unwrap();
        assert!(packs.len() >= 10);
        for pack in packs {
            assert!(oid(&pack.commit) && oid(&pack.revision));
            assert!(pack.count() > 0 && pack.size > 0);
            assert!(pack.files.iter().all(|e| oid(&e.sha)));
            assert!(pack.docs.contains_key("README.md"));
        }
    }

    #[test]
    fn adding_documentation_preserves_the_original_git_revision_and_size() {
        let mut data = tree("Pack/res/example", "100644");
        data.tree.push(Entry { path: "Pack/res".into(), mode: "040000".into(),
            sha: "cf802dccc11de121e60576da29f317ead5d4a859".into(), size: None });
        for path in ["Pack/README.fr.md", "Pack/README.md", "Pack/previews/example.png"] {
            data.tree.push(Entry { path: path.into(), mode: "100644".into(),
                sha: "2".repeat(40), size: Some(123) });
        }
        let packs = index("test", data).unwrap();
        let pack = &packs[0];
        assert_eq!(pack.revision, "9d34a8ff34a2529aee25a7cf0c9ec33fbb1ed80a");
        assert_eq!(pack.docs.len(), 3);
        assert_eq!((pack.count(), pack.size), (1, 12));
    }

    #[test]
    fn discovers_pack_roots_and_rejects_unsafe_or_incomplete_trees() {
        let packs = index("test", tree("Pack/res/model/a", "100644")).unwrap();
        assert_eq!(packs.len(), 1);
        assert_eq!(
            (&packs[0].name, packs[0].count(), packs[0].size),
            (&"Pack".to_owned(), 1, 12)
        );
        assert!(index("test", tree("Pack/res/../escape", "100644")).is_err());
        assert!(index("test", tree("Pack/res/link", "120000")).is_err());
        let mut incomplete = tree("Pack/powerbattle-patch.json", "100644");
        incomplete.truncated = true;
        assert!(index("test", incomplete).is_err());
    }

    #[test]
    #[ignore = "uses the live GitHub catalog and network; optionally set BMM_TEST_GITHUB_TOKEN"]
    fn live_catalog_install_and_uninstall() {
        let token = std::env::var("BMM_TEST_GITHUB_TOKEN").unwrap_or_default();
        let packs = list(&token).unwrap();
        let pack = packs
            .iter()
            .find(|p| p.name == "UI - Character Select Background")
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("game");
        let file = root.join("res/front/NewUI/BlueBackground.png");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"original").unwrap();
        let mut manager = Manager::open(tmp.path().join("home"), root).unwrap();
        let ctx = egui::Context::default();
        let progress = Progress::default();
        let preview = pack.preview(&manager, &token, &progress, &ctx).unwrap();
        assert_eq!(progress.done(), pack.count());
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        manager
            .save_github_mod(&pack.name, preview.spec, &pack.revision)
            .unwrap();
        assert!(manager.state().active.is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        manager.apply([&pack.name]).unwrap();
        assert_eq!(
            manager.state().mods[&pack.name].github_revision(),
            Some(pack.revision.as_str())
        );
        assert_eq!(std::fs::metadata(&file).unwrap().len(), pack.size);
        manager.remove(&pack.name).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        let fix = packs
            .iter()
            .find(|p| p.name == "Fixes - Gameplay and Audio")
            .unwrap();
        let preview = fix
            .preview(&manager, &token, &Progress::default(), &ctx)
            .unwrap();
        assert!(preview.spec.patches.contains_key("game.exe"));
        assert!(
            manager
                .install_github_mod(&fix.name, preview.spec, &fix.revision)
                .is_err()
        );
        assert!(!manager.state().mods.contains_key(&fix.name));
        assert!(
            !manager
                .root()
                .join("res/sound/sfx/final/ruins/vggrun.wav")
                .exists()
        );
        println!(
            "{} packs visible; background restored; incompatible fix left game unchanged.",
            packs.len()
        );
    }
}
