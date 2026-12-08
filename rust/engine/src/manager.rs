use crate::catalog::{self, Conflict, ModSpec, State, unknown_mod};
use crate::fs::{self, AtPath, casefold, invalid, text};
use crate::{Profile, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{read_dir, symlink_metadata};
use std::path::{Path, PathBuf};

type Repositories = BTreeMap<String, Vec<String>>;

#[derive(Debug)]
pub struct Manager {
    pub(crate) profile: Profile,
    pub(crate) root: PathBuf,
    pub(crate) installation: String,
    pub(crate) state: State,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub added: Vec<String>,
    pub removed: Vec<String>,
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

    pub fn conflicts<T: AsRef<str>>(
        &self,
        selection: impl IntoIterator<Item = T>,
    ) -> Vec<Conflict> {
        let selection = selection
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect();
        catalog::conflicts(&self.state.mods, &selection)
    }

    pub fn apply<T: AsRef<str>>(
        &mut self,
        selection: impl IntoIterator<Item = T>,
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
        self.apply_state(state)
    }

    pub fn remove(&mut self, name: &str) -> Result<usize> {
        let profile = self.profile.clone();
        let _operation = profile.operation();
        self.check_current()?;
        let mut state = self.state.clone();
        state.mods.remove(name).ok_or_else(|| unknown_mod(name))?;
        state.active.retain(|active| active != name);
        self.apply_state(state)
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
        let mut missing = BTreeSet::new();
        let mut present = BTreeSet::new();
        let mut scanned_dirs = BTreeMap::new();
        for (dirname, seen) in &mut repositories {
            let parent = Path::new(dirname);
            let children = match self.repository_children(parent) {
                Ok(children) => children,
                Err(error) => {
                    // This directory may still supply a mod missing from another one.
                    present.extend(seen.iter().cloned());
                    result.errors.push(ScanError {
                        source: parent.into(),
                        error,
                    });
                    continue;
                }
            };
            if refresh {
                let entries: BTreeSet<_> = children.iter().filter_map(|path| {
                    path.file_name()?.to_str().map(casefold)
                }).collect();
                missing.extend(seen.iter().filter(|key| !entries.contains(*key)).cloned());
                present.extend(entries.iter().cloned());
                scanned_dirs.insert(casefold(dirname), entries);
            }
            for path in children {
                match self.discover(&path, seen, &mut known, &mut result.added) {
                    Ok(remembered) => changed |= remembered,
                    Err(error) => result.errors.push(ScanError {
                        source: path,
                        error,
                    }),
                }
            }
        }
        if refresh {
            // A folder and a ZIP can supply the same mod, including across directories.
            let supplied = |name: &str| present.contains(name) || present.contains(&format!("{name}.zip"));
            let mut state = self.state.clone();
            state.mods.retain(|name, spec| {
                let key = casefold(name);
                let disappeared = if let Some(source) = &spec.import_source {
                    let path = Path::new(source);
                    path.parent().and_then(Path::to_str)
                        .and_then(|parent| scanned_dirs.get(&casefold(parent)))
                        .zip(path.file_name().and_then(|name| name.to_str()))
                        .is_some_and(|(entries, filename)| !entries.contains(&casefold(filename)))
                } else {
                    missing.contains(&key) || missing.contains(&format!("{key}.zip"))
                };
                if disappeared && !supplied(&key) && !state.active.contains(name) {
                    result.removed.push(name.clone());
                    false
                } else {
                    true
                }
            });
            if !result.removed.is_empty() {
                self.commit(state)?;
            }
            // Forget a vanished source once the catalogue entry is gone, so a
            // restored folder/ZIP is discoverable again. Keep active entries tracked.
            known = self.state.mods.keys().map(|name| casefold(name)).collect();
            for seen in repositories.values_mut() {
                let before = seen.len();
                seen.retain(|key| !missing.contains(key) || present.contains(key)
                    || known.contains(key) || key.strip_suffix(".zip").is_some_and(|stem| known.contains(stem)));
                changed |= before != seen.len();
            }
        }
        if changed {
            fs::save(&file, &repositories)?;
        }
        Ok(result)
    }

    fn repository_children(&self, parent: &Path) -> Result<Vec<PathBuf>> {
        let parent = fs::canonical(parent)?;
        self.check_separate(&parent)?;
        let mut children = read_dir(&parent)
            .at(&parent)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .at(&parent)?;
        children.sort();
        Ok(children)
    }

    fn discover(
        &mut self,
        path: &Path,
        seen: &mut Vec<String>,
        known: &mut BTreeSet<String>,
        added: &mut Vec<String>,
    ) -> Result<bool> {
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| fs::unsafe_path(path))?;
        let key = casefold(filename);
        if filename.starts_with('.') || seen.contains(&key) {
            return Ok(false);
        }
        let meta = symlink_metadata(path).at(path)?;
        if fs::is_link(&meta) {
            return Ok(false);
        }
        let name = if meta.is_dir() {
            filename
        } else if meta.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| fs::unsafe_path(path))?
        } else {
            return Ok(false);
        };
        let name_key = casefold(name);
        if !known.contains(&name_key) {
            let preview = self.preview(path, None)?;
            self.register_inner(name, preview.spec, false)?;
            known.insert(name_key);
            added.push(name.into());
        }
        seen.push(key);
        Ok(true)
    }
}
