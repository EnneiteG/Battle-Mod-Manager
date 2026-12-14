use crate::fs::{self, AtPath};
use crate::{Error, Manager, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, create_dir_all};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignored_manager_version: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: "en".into(),
            ignored_manager_version: None,
            extra: BTreeMap::new(),
        }
    }
}

/// Exclusive ownership of a user's library for as long as any clone lives.
#[derive(Debug, Clone)]
pub struct Profile(Arc<ProfileInner>);

#[derive(Debug)]
struct ProfileInner {
    home: PathBuf,
    _lock: File,
    operation: Mutex<()>,
}

impl Profile {
    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        let home = home.as_ref();
        create_dir_all(home).at(home)?;
        let home = fs::canonical(home)?;
        let path = fs::path_at(&home, "app.lock", false)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .at(&path)?;
        lock(&file, &path)?;
        Ok(Self(Arc::new(ProfileInner {
            home,
            _lock: file,
            operation: Mutex::new(()),
        })))
    }

    pub fn open_default() -> Result<Self> {
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                fs::invalid(
                    "The LOCALAPPDATA directory is unavailable.",
                    "Le dossier LOCALAPPDATA n’est pas disponible.",
                )
            })?;
        Self::open(PathBuf::from(local).join("PowerBattle Mod Manager"))
    }

    pub fn home(&self) -> &Path {
        &self.0.home
    }

    /// Run only between operations, with no outstanding previews. Objects are
    /// shared by all installations. Finish marking before deleting anything.
    pub fn clean_unused(&self) -> Result<u64> {
        let _operation = self.operation();
        let mut keep = std::collections::BTreeSet::new();
        let installs = fs::path_at(self.home(), "installations", true)?;
        if !installs.try_exists().at(&installs)? { return Ok(0); }
        for entry in std::fs::read_dir(&installs).at(&installs)? {
            let dir = entry.at(&installs)?.path();
            let key = fs::text(Path::new(dir.file_name().unwrap()))?;
            crate::catalog::object_id(key)?;
            let dir = fs::path_at(&installs, key, true)?;
            let pending = fs::path_at(&dir, "pending.json", false)?;
            if pending.try_exists().at(&pending)? {
                return Err(fs::invalid("Recovery pending. Cleanup cancelled.",
                    "Restauration en attente. Nettoyage annulé."));
            }
            let file = fs::path_at(&dir, "state.json", false)?;
            let Some(state) = fs::json::<crate::State>(&file)? else {
                // Watching an empty directory may be the only operation so far.
                if std::fs::read_dir(&dir).at(&dir)?.all(|e| e.is_ok_and(|e| e.file_name() == "repositories.json")) {
                    continue;
                }
                return Err(fs::invalid("Incomplete installation. Cleanup cancelled.",
                    "Installation incomplète. Nettoyage annulé."));
            };
            for hash in state.base.values().flatten().chain(state.last.values())
                .chain(state.mods.values().flat_map(|m| m.files.values())) {
                crate::catalog::object_id(hash)?;
                keep.insert(hash.clone());
            }
        }
        let objects = fs::path_at(self.home(), "objects", true)?;
        if !objects.try_exists().at(&objects)? { return Ok(0); }
        let mut freed = 0;
        for entry in std::fs::read_dir(&objects).at(&objects)? {
            let entry = entry.at(&objects)?;
            let name = entry.file_name();
            let Some(hash) = name.to_str() else { continue };
            if crate::catalog::object_id(hash).is_err() || keep.contains(hash) { continue; }
            let file = fs::path_at(&objects, hash, false)?;
            let size = std::fs::symlink_metadata(&file).at(&file)?.len();
            fs::remove(&file)?;
            freed += size;
        }
        Ok(freed)
    }

    pub fn manager(&self, root: impl AsRef<Path>) -> Result<Manager> {
        Manager::from_profile(self.clone(), root.as_ref())
    }

    pub fn preferences(&self) -> Result<Preferences> {
        Ok(fs::json(&self.path("preferences.json")?)?.unwrap_or_default())
    }

    pub fn set_language(&self, language: &str) -> Result<()> {
        let _operation = self.operation();
        let mut preferences = self.preferences()?;
        preferences.language = if language == "fr" { "fr" } else { "en" }.into();
        fs::save(&self.path("preferences.json")?, &preferences)
    }

    pub fn ignore_manager_version(&self, version: String) -> Result<()> {
        let _operation = self.operation();
        let mut preferences = self.preferences()?;
        preferences.ignored_manager_version = Some(version);
        fs::save(&self.path("preferences.json")?, &preferences)
    }

    pub fn last_game(&self) -> Result<Option<PathBuf>> {
        Ok(fs::json::<Option<PathBuf>>(&self.path("last-game.json")?)?.flatten())
    }

    pub fn set_last_game(&self, root: impl AsRef<Path>) -> Result<()> {
        let _operation = self.operation();
        let root = fs::canonical(root.as_ref())?;
        fs::save(&self.path("last-game.json")?, &fs::text(&root)?)
    }

    pub(crate) fn path(&self, relative: &str) -> Result<PathBuf> {
        fs::path_at(self.home(), relative, false)
    }

    pub(crate) fn operation(&self) -> MutexGuard<'_, ()> {
        self.0
            .operation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

#[cfg(windows)]
fn lock(file: &File, path: &Path) -> Result<()> {
    use std::{io, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    // Python opens app.lock as a+b and locks one byte at its current position
    // (EOF, normally zero). Keep the same byte-range lock until handle close.
    let offset = file.metadata().at(path)?.len();
    let mut overlapped = OVERLAPPED::default();
    overlapped.Anonymous.Anonymous.Offset = offset as u32;
    overlapped.Anonymous.Anonymous.OffsetHigh = (offset >> 32) as u32;
    // A synchronous file handle and FAIL_IMMEDIATELY keep the structure local.
    let acquired = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if acquired != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_LOCK_VIOLATION | ERROR_SHARING_VIOLATION) => Err(Error::Locked),
        _ => Err(error).at(path),
    }
}

#[cfg(not(windows))]
fn lock(file: &File, path: &Path) -> Result<()> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::Locked),
        Err(std::fs::TryLockError::Error(error)) => Err(error).at(path),
    }
}
