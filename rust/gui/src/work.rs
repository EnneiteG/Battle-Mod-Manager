use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui;
use powerbattle_engine::{Error, Manager, ModSpec, Preview, Profile, Result, ScanResult};

pub type Text = (&'static str, &'static str);

#[derive(Clone)]
pub enum SelectionChange {
    Apply(BTreeSet<String>),
    Remove(String),
}

pub enum Job {
    Clean,
    Approve(std::collections::BTreeMap<String, ModSpec>),
    DownloadGithub(crate::online::Pack, crate::online::Progress, egui::Context),
    SaveGithub(String, ModSpec, String),
    InstallGithub(String, ModSpec, String),
    Start,
    Open(PathBuf),
    Preview(PathBuf, Option<String>),
    Register(String, ModSpec, bool),
    Change(SelectionChange, BTreeSet<String>),
    Watch(PathBuf),
    Unwatch(PathBuf),
    Scan,
    Refresh,
    Language(bool),
    IgnoreVersion(String),
    InstallManager(crate::updates::Asset, bool),
}

pub enum Outcome {
    Cleaned(u64),
    Approved(Vec<String>),
    GithubPreview(String, std::result::Result<Preview, String>),
    Downloaded(String),
    Started {
        french: bool,
        ignored_version: Option<String>,
        previous: Result<Option<PathBuf>>,
    },
    Opened(Result<()>, Result<ScanResult>),
    Previewed(Result<Preview>),
    Registered(bool),
    Applied(usize),
    Removed(String),
    ReviewModified(SelectionChange, BTreeSet<String>),
    UninstalledKeepingFiles(usize),
    Watching(PathBuf),
    Unwatched(PathBuf),
    Scanned(Result<ScanResult>),
    Refreshed(Result<ScanResult>),
    Language(bool),
    IgnoredVersion(String),
    Restart,
    UpdateFailed(String),
    Failed(Text, Error),
    WorkerStopped,
}

#[derive(Default)]
pub struct Backend {
    profile: Option<Profile>,
    manager: Option<Manager>,
}

impl Backend {
    pub fn manager(&self) -> Option<&Manager> {
        self.manager.as_ref()
    }

    pub fn is_ready(&self) -> bool {
        self.profile.is_some()
    }

    fn profile(&self) -> &Profile {
        self.profile
            .as_ref()
            .expect("profile opened before user actions")
    }

    fn installation(&mut self) -> &mut Manager {
        self.manager
            .as_mut()
            .expect("installation opened before managing mods")
    }

    fn run(&mut self, job: Job) -> Outcome {
        let failed = |title| move |error| Outcome::Failed(title, error);
        match job {
            Job::DownloadGithub(pack, progress, ctx) => {
                let result = pack.preview(self.installation(), "", &progress, &ctx);
                Outcome::GithubPreview(pack.revision, result.map_err(|e| e.to_string()))
            }
            Job::SaveGithub(name, spec, revision) => self.installation().save_github_mod(&name, spec, &revision)
                .map(|()| Outcome::Downloaded(name))
                .unwrap_or_else(failed(("Cannot save download", "Enregistrement du téléchargement impossible"))),
            Job::InstallGithub(name, spec, revision) => self.installation().install_github_mod(&name, spec, &revision)
                .map(Outcome::Applied)
                .unwrap_or_else(failed(("Cannot install catalog mod", "Installation du mod du catalogue impossible"))),
            Job::Clean => self.profile().clean_unused().map(Outcome::Cleaned)
                .unwrap_or_else(failed(("Cleanup failed", "Échec du nettoyage"))),
            Job::Approve(updates) => {
                let updated = updates.keys().cloned().collect();
                self.installation().approve_updates(updates)
                    .map(|()| Outcome::Approved(updated))
                    .unwrap_or_else(failed(("Cannot apply updates", "Mises à jour impossibles")))
            }
            Job::Start => {
                let result = Profile::open_default().and_then(|profile| {
                    let prefs = profile.preferences()?;
                    let french = prefs.language == "fr";
                    let previous = profile
                        .last_game()
                        .map(|path| path.filter(|path| path.is_dir()));
                    self.profile = Some(profile);
                    Ok(Outcome::Started { french, ignored_version: prefs.ignored_manager_version, previous })
                });
                result.unwrap_or_else(failed((
                    "Cannot open the profile",
                    "Impossible d’ouvrir le profil",
                )))
            }
            Job::Open(path) => match self.profile().manager(path) {
                Ok(mut manager) => {
                    let saved = self.profile().set_last_game(manager.root());
                    let scan = manager.refresh_repositories();
                    self.manager = Some(manager);
                    Outcome::Opened(saved, scan)
                }
                Err(error) => failed(("Cannot open installation", "Ouverture impossible"))(error),
            },
            Job::Preview(source, destination) => {
                Outcome::Previewed(self.installation().preview(source, destination.as_deref()))
            }
            Job::Register(name, spec, update) => self
                .installation()
                .register(&name, spec, update)
                .map(|_| Outcome::Registered(update))
                .unwrap_or_else(failed(if update {
                    ("Cannot update mod", "Mise à jour impossible")
                } else {
                    ("Cannot add mod", "Ajout impossible")
                })),
            Job::Change(change, keep) => {
                let result = match &change {
                    SelectionChange::Apply(selected) => self.installation().apply_preserving(selected, &keep),
                    SelectionChange::Remove(name) => self.installation().remove_preserving(name, &keep),
                };
                match result {
                    Ok(files) if !keep.is_empty() => Outcome::UninstalledKeepingFiles(files),
                    Ok(files) => match change {
                        SelectionChange::Apply(_) => Outcome::Applied(files),
                        SelectionChange::Remove(name) => Outcome::Removed(name),
                    },
                    Err(Error::ModifiedOnUninstall(paths)) => Outcome::ReviewModified(change, paths),
                    Err(error) => Outcome::Failed(("Cannot apply selection", "Application impossible"), error),
                }
            }
            Job::Watch(path) => self
                .installation()
                .watch(&path)
                .map(|_| Outcome::Watching(path))
                .unwrap_or_else(failed(("Cannot watch folder", "Répertoire non ajouté"))),
            Job::Unwatch(path) => self.installation().unwatch(&path)
                .map(|()| Outcome::Unwatched(path))
                .unwrap_or_else(failed(("Cannot stop watching folder", "Impossible d’arrêter le suivi du répertoire"))),
            Job::Scan => Outcome::Scanned(self.installation().scan_repositories()),
            Job::Refresh => Outcome::Refreshed(self.installation().refresh_repositories()),
            Job::IgnoreVersion(version) => self.profile().ignore_manager_version(version.clone())
                .map(|_| Outcome::IgnoredVersion(version))
                .unwrap_or_else(failed(("Cannot save preference", "Impossible d’enregistrer la préférence"))),
            Job::InstallManager(asset, french) => match crate::updates::prepare_restart(&asset, french) {
                Ok(()) => Outcome::Restart,
                Err(error) => Outcome::UpdateFailed(error.to_string()),
            },
            Job::Language(french) => self
                .profile()
                .set_language(if french { "fr" } else { "en" })
                .map(|_| Outcome::Language(french))
                .unwrap_or_else(failed((
                    "Cannot save the language",
                    "Impossible d’enregistrer la langue",
                ))),
        }
    }
}

pub struct Pending(Receiver<(Backend, Outcome)>);

impl Pending {
    pub fn start(ctx: egui::Context, mut backend: Backend, job: Job) -> Self {
        // Keep ownership of the profile lock while the operation runs, and
        // return the same manager to the UI even if the operation reports an error.
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let outcome = backend.run(job);
            let _ = sender.send((backend, outcome));
            ctx.request_repaint();
        });
        Self(receiver)
    }

    pub fn take(&self) -> Option<(Backend, Outcome)> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some((Backend::default(), Outcome::WorkerStopped)),
        }
    }
}
