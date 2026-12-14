use crate::catalog::{self, Conflict, ModSpec, State, unknown_mod};
use crate::fs::{self, AtPath, casefold, invalid, text};
use crate::{Profile, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{read_dir, symlink_metadata};
use std::path::{Path, PathBuf};

type Repositories = BTreeMap<String, Vec<String>>;

#[derive(Default)]
struct RepositoryInventory {
    directories: BTreeSet<String>,
    paths: BTreeMap<String, PathBuf>,
    by_name: BTreeMap<String, PathBuf>,
    missing: BTreeSet<String>,
    offline: BTreeSet<String>,
}

enum ModSource<'a> {
    Present(&'a Path),
    Missing,
    UntrackedOrOffline,
}

impl RepositoryInventory {
    fn source(&self, name: &str, spec: &ModSpec) -> ModSource<'_> {
        if spec.github_revision().is_some() {
            return ModSource::UntrackedOrOffline;
        }
        let key = casefold(name);
        let zip = format!("{key}.zip");
        if let Some(original) = &spec.import_source {
            if let Some(path) = self.paths.get(&casefold(original)) {
                return ModSource::Present(path);
            }
            // A same-named mod must not replace a manual import from outside
            // the watched directories, or one from an inaccessible directory.
            if !Path::new(original).parent().and_then(Path::to_str)
                .is_some_and(|p| self.directories.contains(&casefold(p))) {
                return ModSource::UntrackedOrOffline;
            }
        } else if !self.by_name.contains_key(&key) && !self.missing.contains(&key) && !self.missing.contains(&zip) {
            return ModSource::UntrackedOrOffline;
        }
        if let Some(path) = self.by_name.get(&key) {
            ModSource::Present(path)
        } else if self.offline.contains(&key) || self.offline.contains(&zip) {
            ModSource::UntrackedOrOffline
        } else {
            ModSource::Missing
        }
    }
}

#[derive(Debug)]
pub struct Manager {
    pub(crate) profile: Profile,
    pub(crate) root: PathBuf,
    pub(crate) installation: String,
    pub(crate) state: State,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub proposals: BTreeMap<String, ModSpec>,
    /// Watched parents, including empty and temporarily inaccessible directories.
    pub watched_directories: Vec<PathBuf>,
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    pub missing_active: BTreeSet<String>,
    pub errors: Vec<ScanError>,
}

#[derive(Debug)]
pub struct ScanError {
    pub source: PathBuf,
    pub error: crate::Error,
}

impl ScanError {
    pub fn localized(&self, french: bool) -> String {
        format!(
            "{} : {}",
            self.source.display(),
            self.error.localized(french)
        )
    }
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} : {}", self.source.display(), self.error)
    }
}

impl Manager {
    pub fn open(home: impl AsRef<Path>, root: impl AsRef<Path>) -> Result<Self> {
        Profile::open(home)?.manager(root)
    }

    pub(crate) fn from_profile(profile: Profile, root: &Path) -> Result<Self> {
        let _operation = profile.operation();
        let root = fs::canonical(root)?;
        if !root.is_dir() || fs::overlaps(profile.home(), &root)? {
            return Err(invalid(
                "Choose a game folder separate from the library.",
                "Choisir un dossier de jeu distinct de la bibliothèque.",
            ));
        }
        let key = fs::digest(fs::normcase(&root)?.as_bytes());
        let mut manager = Self {
            profile: profile.clone(),
            root,
            installation: format!("installations/{key}"),
            state: State::default(),
        };
        manager.state = manager.load_state()?;
        manager.recover()?;
        Ok(manager)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub(crate) fn path(&self, file: &str) -> Result<PathBuf> {
        self.profile.path(&format!("{}/{file}", self.installation))
    }

    pub(crate) fn check_separate(&self, source: &Path) -> Result<()> {
        if fs::overlaps(source, self.root())? || fs::overlaps(source, self.profile.home())? {
            return Err(invalid(
                "Choose a mod folder separate from the game and library.",
                "Choisir un dossier de mods séparé du jeu et des sauvegardes.",
            ));
        }
        Ok(())
    }

    pub(crate) fn load_state(&self) -> Result<State> {
        let state: Option<State> = fs::json(&self.path("state.json")?)?;
        let Some(state) = state else {
            let mut state = State::default();
            state.root = text(&self.root)?.to_owned();
            return Ok(state);
        };
        if fs::normcase(Path::new(&state.root))? != fs::normcase(&self.root)? {
            return Err(invalid(
                "The saved installation does not match the selected game folder.",
                "L’installation enregistrée ne correspond pas au dossier de jeu choisi.",
            ));
        }
        for path in state.base.keys().chain(state.last.keys()) {
            catalog::target(path)?;
        }
        for hash in state.base.values().flatten().chain(state.last.values()) {
            catalog::object_id(hash)?;
        }
        if let Some(name) = state
            .active
            .iter()
            .find(|name| !state.mods.contains_key(*name))
        {
            return Err(unknown_mod(name));
        }
        if let Some(path) = state
            .last
            .keys()
            .find(|path| !state.base.contains_key(*path))
        {
            return Err(invalid(
                format!("Missing original file record: {path}"),
                format!("État initial manquant pour le fichier : {path}"),
            ));
        }
        Ok(state)
    }

    pub(crate) fn check_current(&self) -> Result<()> {
        if self.load_state()? != self.state
            || self.path("pending.json")?.try_exists().at(self.root())?
        {
            return Err(invalid(
                "The state changed: reopen the mod manager.",
                "L’état a changé : rouvrir le gestionnaire.",
            ));
        }
        Ok(())
    }

    pub fn add(&mut self, source: impl AsRef<Path>) -> Result<String> {
        let preview = self.preview(source, None)?;
        self.register(&preview.name, preview.spec, false)?;
        Ok(preview.name)
    }

    pub fn register(&mut self, name: &str, spec: ModSpec, update: bool) -> Result<()> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.register_inner(name, spec, update)
    }

    fn register_inner(&mut self, name: &str, spec: ModSpec, update: bool) -> Result<()> {
        self.check_current()?;
        if update && !self.state.mods.contains_key(name) {
            return Err(unknown_mod(name));
        }
        if !update
            && self
                .state
                .mods
                .keys()
                .any(|existing| casefold(existing) == casefold(name))
        {
            return Err(invalid(
                "This name already exists. Use Update.",
                "Ce nom existe déjà. Utiliser Mettre à jour.",
            ));
        }
        spec.validate()?;
        let mut state = self.state.clone();
        state.mods.insert(name.into(), spec);
        if state.active.iter().any(|active| active == name) {
            self.apply_state(state)?;
        } else {
            self.commit(state)?;
        }
        Ok(())
    }

    fn github_spec(&self, name: &str, mut spec: ModSpec, tree: &str) -> Result<ModSpec> {
        if tree.len() != 40 || !tree.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("Invalid Git revision.", "Révision Git invalide."));
        }
        for (existing, old) in &self.state.mods {
            if casefold(existing) == casefold(name) && (existing != name || old.github_revision().is_none()) {
                return Err(invalid("A local mod already uses this name.", "Un mod local porte déjà ce nom."));
            }
        }
        spec.import_source = None;
        spec.import_destination = None;
        spec.github_tree = Some(tree.to_owned());
        Ok(spec)
    }

    /// Keep a verified download available offline without touching the game.
    pub fn save_github_mod(&mut self, name: &str, spec: ModSpec, tree: &str) -> Result<()> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        if self.state.active.iter().any(|n| n == name) {
            return Err(invalid("Confirm the update of this active mod.", "Confirmez la mise à jour de ce mod actif."));
        }
        let spec = self.github_spec(name, spec, tree)?;
        self.register_inner(name, spec, self.state.mods.contains_key(name))
    }

    /// Register the preview and activate it in a single recoverable installation.
    pub fn install_github_mod(&mut self, name: &str, spec: ModSpec, tree: &str) -> Result<usize> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let spec = self.github_spec(name, spec, tree)?;
        let mut state = self.state.clone();
        state.mods.insert(name.to_owned(), spec);
        if !state.active.iter().any(|n| n == name) {
            state.active.push(name.to_owned());
            state.active.sort();
        }
        self.apply_state(state)
    }

    pub fn conflicts<T: AsRef<str>>(
        &self,
        selection: impl IntoIterator<Item = T>,
    ) -> Vec<Conflict> {
        let selection = selection
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect();
        catalog::conflicts(&catalog::resolve_pairs(&self.state.mods, &selection), &selection)
    }

    pub fn apply<T: AsRef<str>>(
        &mut self,
        selection: impl IntoIterator<Item = T>,
    ) -> Result<usize> {
        self.apply_preserving(selection, &BTreeSet::new())
    }

    pub fn apply_preserving<T: AsRef<str>>(
        &mut self,
        selection: impl IntoIterator<Item = T>,
        keep_modified: &BTreeSet<String>,
    ) -> Result<usize> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let mut state = self.state.clone();
        state.active = selection
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.apply_state_preserving(state, keep_modified)
    }

    pub fn remove(&mut self, name: &str) -> Result<usize> {
        self.remove_preserving(name, &BTreeSet::new())
    }

    pub fn remove_preserving(&mut self, name: &str, keep_modified: &BTreeSet<String>) -> Result<usize> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let mut state = self.state.clone();
        state.mods.remove(name).ok_or_else(|| unknown_mod(name))?;
        state.active.retain(|active| active != name);
        self.apply_state_preserving(state, keep_modified)
    }

    pub fn watch(&mut self, parent: impl AsRef<Path>) -> Result<()> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let parent = fs::canonical(parent.as_ref())?;
        self.check_separate(&parent)?;
        if !parent.is_dir() {
            return Err(fs::unsafe_path(&parent));
        }
        let file = self.path("repositories.json")?;
        let mut repositories: Repositories = fs::json(&file)?.unwrap_or_default();
        let key = text(&parent)?;
        if !repositories.contains_key(key) {
            repositories.insert(key.to_owned(), Vec::new());
            fs::save(&file, &repositories)?;
        }
        Ok(())
    }

    /// Forget the directory and its seen entries, even if it is now offline.
    /// Use the saved key, without resolving or touching the source directory.
    pub fn unwatch(&mut self, parent: &Path) -> Result<()> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let file = self.path("repositories.json")?;
        let mut repositories: Repositories = fs::json(&file)?.unwrap_or_default();
        let key = text(parent)?;
        let Some(seen) = repositories.remove(key) else { return Ok(()) };
        let directory = casefold(key);
        let mut state = self.state.clone();
        state.mods.retain(|name, spec| {
            state.active.contains(name) || spec.github_revision().is_some()
                || !spec.import_source().and_then(Path::parent).and_then(Path::to_str)
                    .is_some_and(|source| casefold(source) == directory)
        });
        fs::save(&file, &repositories)?;
        if state.mods.len() != self.state.mods.len() && let Err(error) = self.commit(state) {
            repositories.insert(key.to_owned(), seen);
            fs::save(&file, &repositories)?;
            return Err(error);
        }
        Ok(())
    }

    pub fn scan_repositories(&mut self) -> Result<ScanResult> {
        self.scan(false)
    }

    pub fn refresh_repositories(&mut self) -> Result<ScanResult> {
        self.scan(true)
    }

    fn scan(&mut self, refresh: bool) -> Result<ScanResult> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let file = self.path("repositories.json")?;
        let mut repositories: Repositories = fs::json(&file)?.unwrap_or_default();
        let mut result = ScanResult::default();
        let mut changed = false;
        let mut known: BTreeSet<_> = self.state.mods.keys().map(|name| casefold(name)).collect();
        let mut inventory = RepositoryInventory::default();
        let imported: BTreeSet<_> = self.state.mods.values()
            .filter_map(|spec| spec.import_source.as_deref().map(casefold)).collect();
        for (dirname, seen) in &mut repositories {
            let parent = Path::new(dirname);
            result.watched_directories.push(parent.to_owned());
            let children = match self.repository_children(parent) {
                Ok(children) => children,
                Err(error) => {
                    // This directory may still supply a mod missing from another one.
                    inventory.offline.extend(seen.iter().cloned());
                    result.errors.push(ScanError {
                        source: parent.into(),
                        error,
                    });
                    continue;
                }
            };
            if refresh {
                let entries: BTreeSet<_> = children.iter().map(|(_, key, _)| key).collect();
                inventory.missing.extend(seen.iter().filter(|key| !entries.contains(key)).cloned());
                inventory.directories.insert(casefold(dirname));
            }
            for (path, key, name) in children {
                let name_key = casefold(&name);
                let path_key = casefold(text(&path)?);
                if refresh {
                    inventory.paths.insert(path_key.clone(), path.clone());
                    inventory.by_name.entry(name_key.clone()).or_insert_with(|| path.clone());
                }
                if seen.contains(&key) {
                    continue;
                }
                if !known.contains(&name_key) && !imported.contains(&path_key) {
                    match self.preview(&path, None).and_then(|p| self.register_inner(&name, p.spec, false)) {
                        Ok(()) => {
                            known.insert(name_key);
                            result.added.push(name);
                        }
                        Err(error) => {
                            result.errors.push(ScanError { source: path, error });
                            continue;
                        }
                    }
                }
                seen.push(key);
                changed = true;
            }
        }
        if refresh {
            self.refresh_contents(&inventory, &mut result)?;
            // Forget a vanished source once the catalogue entry is gone, so a
            // restored folder/ZIP is discoverable again. Keep active entries tracked.
            known = self.state.mods.keys().map(|name| casefold(name)).collect();
            for (dirname, seen) in &mut repositories {
                if !inventory.directories.contains(&casefold(dirname)) {
                    continue;
                }
                let before = seen.len();
                seen.retain(|key| !inventory.missing.contains(key)
                    || inventory.paths.contains_key(&casefold(&Path::new(dirname).join(key).to_string_lossy()))
                    || known.contains(key) || key.strip_suffix(".zip").is_some_and(|stem| known.contains(stem)));
                changed |= before != seen.len();
            }
        }
        if changed {
            fs::save(&file, &repositories)?;
        }
        Ok(result)
    }

    fn refresh_contents(&mut self, inventory: &RepositoryInventory, result: &mut ScanResult) -> Result<()> {
        let mut state = self.state.clone();
        for (name, spec) in &self.state.mods {
            if result.added.contains(name) {
                continue;
            }
            let source = match inventory.source(name, spec) {
                ModSource::Present(path) => path,
                ModSource::Missing => {
                    if state.active.contains(name) {
                        result.missing_active.insert(name.clone());
                    } else {
                        state.mods.remove(name);
                        result.removed.push(name.clone());
                    }
                    continue;
                }
                ModSource::UntrackedOrOffline => continue,
            };
            let next = match self.preview_import(source, spec.import_destination.as_deref(), Some(spec)) {
                Ok(preview) => preview.spec,
                Err(error) => {
                    result.errors.push(ScanError { source: source.to_owned(), error });
                    continue;
                }
            };
            let changed = spec.files != next.files || spec.patches != next.patches;
            let moved = spec.import_source != next.import_source;
            if !changed && (!moved || spec.import_source.is_none()) {
                continue;
            }
            if moved || state.active.contains(name) {
                result.proposals.insert(name.clone(), next);
                continue;
            }
            result.updated.push(name.clone());
            state.mods.insert(name.clone(), next);
        }
        if state != self.state {
            self.commit(state)?;
        }
        Ok(())
    }

    /// Apply exactly the reviewed snapshots, including shared targets, in one transaction.
    pub fn approve_updates(&mut self, updates: BTreeMap<String, ModSpec>) -> Result<()> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let mut state = self.state.clone();
        let mut installed = false;
        for (name, spec) in updates {
            let old = state.mods.get(&name).ok_or_else(|| unknown_mod(&name))?;
            if old.github_revision().is_some() || spec.github_revision().is_some() || spec.import_source().is_none() {
                return Err(invalid("Expected a local update.", "Mise à jour locale attendue."));
            }
            spec.validate()?;
            installed |= state.active.contains(&name);
            state.mods.insert(name, spec);
        }
        if installed { self.apply_state(state).map(|_| ()) } else { self.commit(state) }
    }

    fn repository_children(&self, parent: &Path) -> Result<Vec<(PathBuf, String, String)>> {
        let parent = fs::canonical(parent)?;
        self.check_separate(&parent)?;
        let mut children = Vec::new();
        for entry in read_dir(&parent).at(&parent)? {
            let path = entry.at(&parent)?.path();
            let filename = path.file_name().and_then(|s| s.to_str()).ok_or_else(|| fs::unsafe_path(&path))?;
            if filename.starts_with('.') {
                continue;
            }
            let meta = symlink_metadata(&path).at(&path)?;
            if fs::is_link(&meta) {
                continue;
            }
            let key = casefold(filename);
            let name = if meta.is_dir() {
                filename
            } else if meta.is_file() && key.ends_with(".zip") {
                path.file_stem().and_then(|s| s.to_str()).ok_or_else(|| fs::unsafe_path(&path))?
            } else {
                continue;
            }.to_owned();
            children.push((path, key, name));
        }
        children.sort();
        Ok(children)
    }

}
