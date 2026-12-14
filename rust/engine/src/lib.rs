//! Engine for the Windows Battle Mod Manager and its existing Python profile.
//!
//! Open a [`Profile`] once for the lifetime of the app and use [`Profile::manager`]
//! to select an installation. [`Manager::open`] is a shortcut for single-game tools.
//! The UI can use `manager.root()`, `manager.state().mods`, `manager.state().active`,
//! `manager.preview(source, destination)`, `manager.register(name, preview.spec, update)`,
//! `manager.conflicts(selection)`, `manager.apply(selection)`, `manager.remove(name)`,
//! `manager.watch(parent)` and `manager.scan_repositories()`.
//! `destination` is `None` for inference, `Some("")` for the game root, or
//! `Some("res/sound")` for a game-relative directory. A preview has `name`, `spec`,
//! `prefix` and `entries`; the entries have `path` and `kind` (add, replace or patch).
//! Registration only installs files when updating an already-active mod.

mod catalog;
mod fs;
mod manager;
mod pack;
mod profile;
mod transaction;

pub use catalog::{Conflict, ModSpec, Patch, State};
pub use manager::{Manager, ScanError, ScanResult};
pub use pack::{Preview, PreviewEntry, PreviewKind, checked_archive};
pub use profile::{Preferences, Profile};

use std::io;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The mod manager is already open for this profile.")]
    Locked,
    #[error("Ambiguous destination: choose a target directory in the game.")]
    AmbiguousDestination,
    #[error("Conflicts: uncheck a mod.\n{}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"))]
    Conflicts(Vec<Conflict>),
    #[error("Files changed outside the manager:\n{}", .0.iter().cloned().collect::<Vec<_>>().join("\n"))]
    ModifiedOnUninstall(std::collections::BTreeSet<String>),
    #[error("{path}: {source}", path = .path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{path}: {source}", path = .path.display())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{0}")]
    Invalid(String, String),
    #[error("{operation}\nRecovery remains pending: {recovery}")]
    Recovery {
        operation: Box<Error>,
        recovery: Box<Error>,
    },
}

impl Error {
    pub fn localized(&self, french: bool) -> String {
        if !french {
            return self.to_string();
        }
        match self {
            Self::Locked => "Le gestionnaire est déjà ouvert pour ce profil.".into(),
            Self::AmbiguousDestination => {
                "Destination ambiguë : choisir le dossier cible dans le jeu.".into()
            }
            Self::Conflicts(issues) => format!(
                "Conflits : décocher un mod.\n{}",
                issues
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            Self::Invalid(_, french) => french.clone(),
            Self::ModifiedOnUninstall(paths) => format!(
                "Fichiers modifiés hors du gestionnaire :\n{}", paths.iter().cloned().collect::<Vec<_>>().join("\n")
            ),
            Self::Recovery {
                operation,
                recovery,
            } => format!(
                "{}\nRestauration en attente : {}",
                operation.localized(true),
                recovery.localized(true)
            ),
            _ => self.to_string(),
        }
    }
}
