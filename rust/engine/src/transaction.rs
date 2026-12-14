use crate::catalog::{self, Patch, State, invalid_patch, object_id, unknown_mod};
use crate::fs::{self, AtPath, invalid};
use crate::{Error, Manager, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, symlink_metadata};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

type Version = Option<String>;
type Changes = BTreeMap<String, (Version, Version)>;

#[derive(Serialize, Deserialize)]
struct Pending {
    id: String,
    changes: Changes,
}

impl Manager {
    pub(crate) fn commit(&mut self, state: State) -> Result<()> {
        fs::save(&self.path("state.json")?, &state)?;
        self.state = state;
        Ok(())
    }

    fn object(&self, hash: &str) -> Result<PathBuf> {
        object_id(hash)?;
        self.profile.path(&format!("objects/{hash}"))
    }

    pub(crate) fn store_file(&self, source: &Path) -> Result<String> {
        let mut remaining = symlink_metadata(source).at(source)?.len();
        fs::space(self.profile.home(), remaining)?;
        self.store_limited(source, &mut remaining)
    }

    pub(crate) fn store_limited(&self, source: &Path, remaining: &mut u64) -> Result<String> {
        let meta = symlink_metadata(source).at(source)?;
        if fs::is_link(&meta) || !meta.is_file() {
            return Err(fs::unsafe_path(source));
        }
        let mut stage = fs::stage(&self.profile.path("objects/.stage")?)?;
        let input = File::open(source).at(source)?.take(remaining.saturating_add(1));
        let hash = fs::hash_copy(input, &mut stage).at(source)?;
        let size = stage.as_file().metadata().at(source)?.len();
        *remaining = remaining.checked_sub(size).ok_or_else(|| invalid(
            "Mod grew during import.", "La taille du mod a augmenté pendant l’import."))?;
        self.save_object(stage, &hash)?;
        Ok(hash)
    }

    fn store_bytes(&self, bytes: &[u8]) -> Result<String> {
        let hash = fs::digest(bytes);
        let path = self.object(&hash)?;
        if !self.has_object(&path, &hash)? {
            let mut stage = fs::stage(&path)?;
            stage.write_all(bytes).at(&path)?;
            fs::persist(stage, &path)?;
        }
        Ok(hash)
    }

    fn save_object(&self, stage: NamedTempFile, hash: &str) -> Result<()> {
        let path = self.object(hash)?;
        if !self.has_object(&path, hash)? {
            fs::persist(stage, &path)?;
        }
        Ok(())
    }

    fn has_object(&self, path: &Path, hash: &str) -> Result<bool> {
        match fs::current(path)? {
            Some(found) if found != hash => Err(bad_backup(hash)),
            Some(_) => Ok(true),
            None => Ok(false),
        }
    }

    fn require_object(&self, hash: &str) -> Result<()> {
        if !self.has_object(&self.object(hash)?, hash)? {
            return Err(bad_backup(hash));
        }
        Ok(())
    }

    fn object_bytes(&self, hash: &str) -> Result<Vec<u8>> {
        let path = self.object(hash)?;
        let bytes = fs::bounded(File::open(&path).at(&path)?, &path, 256 * 1024 * 1024)?;
        if fs::digest(&bytes) != hash {
            return Err(bad_backup(hash));
        }
        Ok(bytes)
    }

    pub(crate) fn recover(&self) -> Result<()> {
        let journal = self.path("pending.json")?;
        let Some(pending) = fs::json::<Pending>(&journal)? else {
            return Ok(());
        };
        if self.state.transaction.as_deref() != Some(&pending.id) {
            let mut restore = Vec::new();
            for (relative, (before, after)) in &pending.changes {
                catalog::target(relative)?;
                for hash in [before, after].into_iter().flatten() {
                    object_id(hash)?;
                }
                let path = self.target(relative)?;
                let current = fs::current(&path)?;
                if current == *before {
                    continue;
                }
                if current != *after {
                    return Err(invalid(
                        format!(
                            "Recovery interrupted: external change to {relative}. Backups: {}",
                            self.profile.home().display()
                        ),
                        format!(
                            "Restauration interrompue : modification externe de {relative}. Sauvegardes : {}",
                            self.profile.home().display()
                        ),
                    ));
                }
                if let Some(hash) = before {
                    self.require_object(hash)?;
                }
                restore.push((relative, after, before));
            }
            for (relative, current, previous) in restore {
                self.replace(relative, current, previous)?;
            }
        }
        fs::remove(&journal)
    }

    fn target(&self, relative: &str) -> Result<PathBuf> {
        fs::path_at(self.root(), relative, false)
    }

    fn replace(&self, relative: &str, before: &Version, after: &Version) -> Result<()> {
        let path = self.target(relative)?;
        if fs::current(&path)? != *before {
            return Err(external_change(relative));
        }
        match after {
            None => fs::remove(&path)?,
            Some(hash) => {
                let mut stage = fs::stage(&path)?;
                let object = self.object(hash)?;
                let found =
                    fs::hash_copy(File::open(&object).at(&object)?, &mut stage).at(&path)?;
                if found != *hash {
                    return Err(bad_backup(hash));
                }
                let checked_path = self.target(relative)?;
                if fs::current(&checked_path)? != *before {
                    return Err(external_change(relative));
                }
                fs::persist(stage, &checked_path)?;
            }
        }
        if fs::current(&self.target(relative)?)? != *after {
            return Err(invalid(
                format!("File verification failed: {relative}"),
                format!("Échec de vérification : {relative}"),
            ));
        }
        Ok(())
    }

    pub(crate) fn apply_state(&mut self, state: State) -> Result<usize> {
        self.apply_state_preserving(state, &BTreeSet::new())
    }

    pub(crate) fn apply_state_preserving(&mut self, mut state: State, keep_modified: &BTreeSet<String>) -> Result<usize> {
        let changes = self.plan(&mut state, keep_modified)?;
        let mut needed = 0u64;
        for hash in changes.values().filter_map(|(_, after)| after.as_ref()) {
            let path = self.object(hash)?;
            needed = needed.saturating_add(symlink_metadata(&path).at(&path)?.len());
        }
        if needed > 0 { fs::space(self.root(), needed)?; }
        let id = uuid::Uuid::new_v4().simple().to_string();
        state.transaction = Some(id.clone());
        let pending = Pending { id, changes };
        fs::save(&self.path("pending.json")?, &pending)?;
        let operation = self.execute(state, &pending.changes);
        let recovery = self.recover();
        match (operation, recovery) {
            (Ok(()), Ok(())) => Ok(pending.changes.len()),
            (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
            (Err(operation), Err(recovery)) => Err(Error::Recovery {
                operation: Box::new(operation),
                recovery: Box::new(recovery),
            }),
        }
    }

    fn execute(&mut self, state: State, changes: &Changes) -> Result<()> {
        for (relative, (before, after)) in changes {
            self.replace(relative, before, after)?;
        }
        self.commit(state)
    }

    fn plan(&self, state: &mut State, keep_modified: &BTreeSet<String>) -> Result<Changes> {
        let selected: BTreeSet<_> = state.active.iter().cloned().collect();
        let effective = catalog::resolve_pairs(&state.mods, &selected);
        let mut full = BTreeMap::new();
        let mut patches = BTreeMap::<&str, Vec<&Patch>>::new();
        for name in &selected {
            let spec = effective.get(name).ok_or_else(|| unknown_mod(name))?;
            spec.validate()?;
            full.extend(
                spec.files
                    .iter()
                    .map(|(path, hash)| (path.as_str(), hash.as_str())),
            );
            for (path, patch) in &spec.patches {
                patches.entry(path).or_default().push(patch);
            }
        }
        let problems = catalog::conflicts(&effective, &selected);
        if !problems.is_empty() {
            return Err(Error::Conflicts(problems));
        }
        let paths: BTreeSet<_> = self
            .state
            .last
            .keys()
            .map(String::as_str)
            .chain(full.keys().copied())
            .chain(patches.keys().copied())
            .collect();
        state.last.clear();
        let mut changes = Changes::new();
        let uninstalling = selected.len() < self.state.active.len()
            && selected.iter().all(|name| self.state.active.contains(name));
        let mut modified = BTreeSet::new();
        for relative in paths {
            let path = self.target(relative)?;
            let now = fs::current(&path)?;
            if let Some(last) = self.state.last.get(relative) {
                if now.as_ref() != Some(last) {
                    if uninstalling && !full.contains_key(relative) && !patches.contains_key(relative) {
                        // No remaining mod owns this path. Leave it out of both
                        // the write journal and the next managed-file snapshot.
                        modified.insert(relative.to_owned());
                        continue;
                    }
                    return Err(external_change(relative));
                }
            } else {
                let backup = if now.is_some() {
                    Some(self.store_file(&path)?)
                } else {
                    None
                };
                if backup != now {
                    return Err(external_change(relative));
                }
                state.base.insert(relative.into(), backup);
            }
            let original = &state.base[relative];
            let mut want = original.clone();
            if let Some(hash) = full.get(relative) {
                want = Some((*hash).to_owned());
            }
            if let Some(patches) = patches.get(relative) {
                // A linked result does not waive either standalone fingerprint.
                for name in &selected {
                    let Some(source) = state.mods[name].patches.get(relative) else { continue };
                    if effective[name].patches.get(relative) != Some(source) {
                        self.compose(relative, original.as_deref(), &[source])?;
                    }
                }
                want = Some(self.compose(relative, original.as_deref(), patches)?);
            }
            if (full.contains_key(relative) || patches.contains_key(relative))
                && let Some(hash) = &want
            {
                state.last.insert(relative.into(), hash.clone());
            }
            if want != now {
                // Check both directions before leaving a journal or changing the game.
                for hash in [&now, &want].into_iter().flatten() {
                    self.require_object(hash)?;
                }
                changes.insert(relative.into(), (now, want));
            }
        }
        if !modified.is_subset(keep_modified) {
            return Err(Error::ModifiedOnUninstall(modified));
        }
        Ok(changes)
    }

    fn compose(&self, relative: &str, base: Option<&str>, patches: &[&Patch]) -> Result<String> {
        let Some(hash) = base.filter(|hash| patches.iter().all(|patch| patch.base_sha256 == *hash))
        else {
            return Err(invalid(
                format!("Incompatible or previously patched version: {relative}"),
                format!("Version incompatible ou déjà patchée : {relative}"),
            ));
        };
        let original = self.object_bytes(hash)?;
        let mut combined = original.clone();
        let mut intervals = Vec::<(usize, usize)>::new();
        for patch in patches {
            let mut single = original.clone();
            for (offset, bytes) in patch.edits(relative)? {
                let end = offset + bytes.len();
                if offset > original.len()
                    || intervals
                        .iter()
                        .any(|(start, stop)| *start < end && offset < *stop)
                {
                    return Err(invalid_patch(relative));
                }
                intervals.push((offset, end));
                overwrite(&mut single, offset, &bytes);
                overwrite(&mut combined, offset, &bytes);
            }
            if fs::digest(&single) != patch.result_sha256 {
                return Err(invalid_patch(relative));
            }
        }
        self.store_bytes(&combined)
    }
}

fn overwrite(output: &mut Vec<u8>, offset: usize, bytes: &[u8]) {
    let end = offset + bytes.len();
    if end > output.len() {
        output.resize(end, 0);
    }
    output[offset..end].copy_from_slice(bytes);
}

fn external_change(relative: &str) -> Error {
    invalid(
        format!("File modified outside the manager: {relative}"),
        format!("Fichier modifié hors du gestionnaire : {relative}"),
    )
}

fn bad_backup(hash: &str) -> Error {
    invalid(
        format!("Missing or damaged backup: {hash}"),
        format!("Sauvegarde manquante ou endommagée : {hash}"),
    )
}
