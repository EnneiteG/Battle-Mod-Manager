use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui;
use powerbattle_engine::{Error, Manager, ModSpec, Preview, Profile, Result, ScanResult};

pub type Text = (&'static str, &'static str);

pub enum Job {
    Start,
    Open(PathBuf),
    Preview(PathBuf, Option<String>),
    Register(String, ModSpec, bool),
    Apply(BTreeSet<String>),
    Remove(String),
    Watch(PathBuf),
    Scan,
    Refresh,
    Language(bool),
}

pub enum Outcome {
    Started {
        french: bool,
        previous: Result<Option<PathBuf>>,
    },
    Opened(Result<()>),
    Previewed(Result<Preview>),
    Registered(bool),
    Applied(usize),
    Removed(String),
    Watching(PathBuf),
    Scanned(Result<ScanResult>),
    Refreshed(Result<ScanResult>),
    Language(bool),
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
            Job::Start => {
                let result = Profile::open_default().and_then(|profile| {
                    let french = profile.preferences()?.language == "fr";
                    let previous = profile
                        .last_game()
                        .map(|path| path.filter(|path| path.is_dir()));
                    self.profile = Some(profile);
                    Ok(Outcome::Started { french, previous })
                });
                result.unwrap_or_else(failed((
                    "Cannot open the profile",
                    "Impossible d’ouvrir le profil",
                )))
            }
            Job::Open(path) => match self.profile().manager(path) {
                Ok(manager) => {
                    let saved = self.profile().set_last_game(manager.root());
                    self.manager = Some(manager);
                    Outcome::Opened(saved)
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
            Job::Apply(selected) => self
                .installation()
                .apply(&selected)
                .map(Outcome::Applied)
                .unwrap_or_else(failed(("Cannot apply selection", "Application impossible"))),
            Job::Remove(name) => self
                .installation()
                .remove(&name)
                .map(|_| Outcome::Removed(name))
                .unwrap_or_else(failed(("Cannot remove mod", "Retrait impossible"))),
            Job::Watch(path) => self
                .installation()
                .watch(&path)
                .map(|_| Outcome::Watching(path))
                .unwrap_or_else(failed(("Cannot watch folder", "Répertoire non ajouté"))),
            Job::Scan => Outcome::Scanned(self.installation().scan_repositories()),
            Job::Refresh => Outcome::Refreshed(self.installation().refresh_repositories()),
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
