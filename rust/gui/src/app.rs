use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui;
use powerbattle_engine::{Conflict, ModSpec, Preview, PreviewKind, Result, ScanResult};
use rfd::FileDialog;

use crate::work::{Backend, Job, Outcome, Pending, SelectionChange, Text};
use crate::updates::{self, Available, Check};
use crate::online::{CatalogRequest, Pack, Progress};

mod list;
mod details;

const OLD_SABER_NAME: &str = "Gameplay - Palette des sabres";
const SABER_NAME: &str = "Gameplay - Saber Color Selection";

fn catalog_title(name: &str) -> &str {
    if name == OLD_SABER_NAME { SABER_NAME } else { name }
}
use list::{Columns, Tab};

const SCAN_INTERVAL: Duration = Duration::from_secs(5);
const TITLE: Text = (
    "Battle Mod Manager",
    "Battle Mod Manager",
);
const CANCEL: Text = ("Cancel", "Annuler");
const CHANGE_TARGET: Text = ("Change destination…", "Changer la cible…");

fn tr(french: bool, (en, fr): Text) -> &'static str {
    if french { fr } else { en }
}

enum Status {
    Welcome,
    Opened,
    Registered(bool),
    Downloaded(String),
    Applied { active: usize, files: usize },
    UninstalledKeepingFiles(usize),
    Removed,
    Watching(PathBuf),
    Unwatched(PathBuf),
    Scanned(Result<ScanResult>),
    Cleaned(u64),
    Deferred,
}

impl Status {
    fn show(&self, ui: &mut egui::Ui, french: bool) {
        let t = |text| tr(french, text);
        let line = match self {
            Self::Welcome => t((
                "Choose the game folder, then add a mod.",
                "Choisissez le dossier du jeu, puis ajoutez un mod.",
            )).to_owned(),
            Self::Opened => t((
                "Check the mods you want to install or uninstall.",
                "Cochez les mods à installer ou à désinstaller.",
            )).to_owned(),
            Self::Registered(false) => t((
                "Mod added to the list. Check it and click Install.",
                "Mod ajouté à la liste. Cochez-le puis cliquez sur Installer.",
            )).to_owned(),
            Self::Registered(true) => t(("Mod updated.", "Mod mis à jour.")).to_owned(),
            Self::Deferred => t(("Updates deferred. Refresh the list to review them again.",
                "Mises à jour reportées. Actualisez la liste pour les revoir.")).to_owned(),
            Self::Downloaded(name) => format!("{name} — {}", t((
                "Downloaded. Click Install when ready.",
                "Téléchargé. Cliquez sur Installer quand vous êtes prêt.",
            ))),
            Self::Applied { active, files } => {
                let selection = if french {
                    format!("Sélection appliquée. Mods actifs : {active}.")
                } else {
                    format!("Selection applied. Active mods: {active}.")
                };
                let result = if *files == 0 {
                    t(("Game files already matched this selection; no files were changed.",
                       "Les fichiers du jeu correspondaient déjà à cette sélection ; aucun fichier modifié.")).to_owned()
                } else if french {
                    format!("Fichiers modifiés : {files}.")
                } else {
                    format!("Files changed: {files}.")
                };
                format!("{selection} {result}")
            },
            Self::Removed => t(("Mod removed.", "Mod retiré.")).to_owned(),
            Self::UninstalledKeepingFiles(files) => if french {
                format!("Désinstallation terminée. Fichiers modifiés par le gestionnaire : {files}.")
            } else {
                format!("Uninstall complete. Files changed by the manager: {files}.")
            },
            Self::Watching(path) => format!(
                "{} {}",
                t(("Watching:", "Répertoire suivi :")),
                path.display()
            ),
            Self::Unwatched(path) => format!("{} {}", t(("No longer watching:", "Suivi arrêté :")), path.display()),
            Self::Cleaned(bytes) => format!("{} {:.2} {}", t(("Freed:", "Espace libéré :")),
                *bytes as f64 / 1048576., t(("MiB", "Mio"))),
            Self::Scanned(Ok(scan)) => {
                if scan.added.is_empty() && scan.updated.is_empty() && scan.removed.is_empty() && scan.errors.is_empty() {
                    ui.label(t(("The list is up to date.", "La liste est à jour.")));
                }
                if !scan.removed.is_empty() {
                    ui.label(format!("{} {}", t(("Removed from the list:", "Retirés de la liste :")), scan.removed.join(", ")));
                }
                if !scan.updated.is_empty() {
                    ui.label(format!("{} {}", t(("Updated mods:", "Mods mis à jour :")), scan.updated.join(", ")));
                }
                if !scan.added.is_empty() {
                    ui.label(format!(
                        "{} {}. {}",
                        t(("Added to the list:", "Ajoutés à la liste :")),
                        scan.added.join(", "),
                        t((
                            "No mods were installed automatically.",
                            "Aucun mod n’a été installé automatiquement.",
                        ))
                    ));
                }
                for error in &scan.errors {
                    ui.colored_label(ui.visuals().error_fg_color, error.localized(french));
                }
                return;
            }
            Self::Scanned(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, format!(
                    "{} {}",
                    t((
                        "Could not scan watched folders:",
                        "Impossible de vérifier les répertoires suivis :",
                    )),
                    error.localized(french)
                ));
                return;
            }
        };
        ui.label(line);
    }
}

struct Review {
    source: PathBuf,
    name: String,
    update: bool,
    preview: Option<Preview>,
    error: Option<String>,
}

enum Dialog {
    FetchPack(String, usize, Progress),
    CatalogPreview(String, Box<Preview>),
    ManagerUpdate(Available),
    Downloading,
    UpdateError(String),
    ModifiedFiles(SelectionChange, BTreeSet<String>),
    Notice(Text, String),
    ChooseSource { update: Option<String> },
    Review(Box<Review>),
    Clean,
    LocalUpdates(BTreeMap<String, ModSpec>),
    Sensitive(BTreeSet<String>, Vec<String>),
    Unwatch(PathBuf),
    Remove(String),
}

enum MainAction {
    Details(String),
    Catalog,
    Download(Pack),
    Switch(Tab),
    CheckRelease,
    Language(bool),
    Game,
    Add,
    Watch,
    Unwatch(PathBuf),
    Refresh,
    Clean,
    SetActive(BTreeSet<String>),
    Update(String),
    Remove(String),
}

struct Installation {
    root: PathBuf,
    mods: BTreeMap<String, Option<String>>,
    active: BTreeSet<String>,
}

pub struct ModManagerApp {
    backend: Option<Backend>,
    pending: Option<Pending>,
    installation: Option<Installation>,
    selected: BTreeSet<String>,
    conflicts: Vec<Conflict>,
    french: bool,
    status: Status,
    dialog: Option<Dialog>,
    next_scan: Instant,
    missing_sources: BTreeSet<String>,
    watched: BTreeMap<PathBuf, bool>,
    show_watched: bool,
    check: Option<Check>,
    manual_check: bool,
    ignored_version: Option<String>,
    restarting: bool,
    tab: Tab,
    columns: Columns,
    details: Option<details::Panel>,
    request: Option<CatalogRequest>,
    catalog: Option<Vec<Pack>>,
    catalog_error: Option<String>,
}

impl ModManagerApp {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut app = Self {
            backend: Some(Backend::default()),
            pending: None,
            installation: None,
            selected: BTreeSet::new(),
            conflicts: Vec::new(),
            french: false,
            status: Status::Welcome,
            dialog: None,
            next_scan: Instant::now(),
            missing_sources: BTreeSet::new(),
            watched: BTreeMap::new(),
            show_watched: true,
            check: Some(Check::start(ctx.clone())),
            manual_check: false,
            ignored_version: None,
            restarting: false,
            tab: Tab::Github,
            columns: Columns::default(),
            details: None,
            request: Some(CatalogRequest::start(ctx.clone())),
            catalog: None,
            catalog_error: None,
        };
        app.start(ctx, Job::Start);
        app
    }

    fn start(&mut self, ctx: &egui::Context, job: Job) {
        if let Some(backend) = self.backend.take() {
            self.pending = Some(Pending::start(ctx.clone(), backend, job));
        }
    }

    fn set_language(&mut self, ctx: &egui::Context, french: bool) {
        self.french = french;
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(tr(french, TITLE).to_owned()));
    }

    fn collect(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.request.as_ref().and_then(CatalogRequest::take) {
            self.request = None;
            match result {
                Ok(packs) => {
                    self.catalog = Some(packs);
                    self.catalog_error = None;
                    if self.tab == Tab::Github && let Some(panel) = &self.details {
                        self.handle_details(ctx, panel.name.clone());
                    }
                }
                Err(error) => {
                    // Keep the most recent live list on refresh. On a cold start
                    // the embedded snapshot still allows verified raw downloads.
                    if self.catalog.is_none() {
                        self.catalog = crate::online::bundled_catalog().ok();
                    }
                    self.catalog_error = Some(error);
                }
            }
        }
        let Some((backend, outcome)) = self.pending.as_ref().and_then(Pending::take) else {
            return;
        };
        self.backend = Some(backend);
        self.pending = None;
        self.next_scan = Instant::now() + SCAN_INTERVAL;
        match outcome {
            Outcome::Downloaded(name) => {
                self.selected.remove(&name);
                self.status = Status::Downloaded(name);
            }
            Outcome::GithubPreview(revision, result) => {
                let cancelled = matches!(&self.dialog, Some(Dialog::FetchPack(_, _, p)) if p.cancelled());
                self.dialog = match result {
                    Ok(preview) if !cancelled && !self.installation.as_ref()
                        .is_some_and(|i| i.active.contains(&preview.name)) => {
                        self.start(ctx, Job::SaveGithub(preview.name, preview.spec, revision));
                        None
                    }
                    Ok(preview) if !cancelled => Some(Dialog::CatalogPreview(revision, Box::new(preview))),
                    Err(error) if !cancelled => Some(Dialog::Notice(("Download failed", "Échec du téléchargement"), error)),
                    _ => None,
                };
            }
            Outcome::Started { french, previous, ignored_version } => {
                self.ignored_version = ignored_version;
                self.set_language(ctx, french);
                match previous {
                    Ok(Some(path)) => self.start(ctx, Job::Open(path)),
                    Err(error) => {
                        self.dialog = Some(Dialog::Notice(
                            (
                                "Cannot read the last installation",
                                "Impossible de lire la dernière installation",
                            ),
                            error.localized(french),
                        ));
                    }
                    _ => {}
                }
            }
            Outcome::Opened(saved, scan) => {
                self.details = None;
                self.selected.clear();
                self.missing_sources.clear();
                self.watched.clear();
                self.finish_refresh(scan, true);
                if let Err(error) = saved {
                    self.dialog = Some(Dialog::Notice(
                        (
                            "Cannot remember the installation",
                            "Impossible de mémoriser l’installation",
                        ),
                        error.localized(self.french),
                    ));
                }
            }
            Outcome::Previewed(result) => {
                if let Some(Dialog::Review(review)) = &mut self.dialog {
                    match result {
                        Ok(preview) => {
                            if !review.update {
                                review.name.clone_from(&preview.name);
                            }
                            review.preview = Some(preview);
                        }
                        Err(error) => review.error = Some(error.localized(self.french)),
                    }
                }
            }
            Outcome::Cleaned(bytes) => self.status = Status::Cleaned(bytes),
            Outcome::Approved(updated) => {
                if let Some(panel) = &self.details {
                    self.handle_details(ctx, panel.name.clone());
                }
                self.status = Status::Scanned(Ok(ScanResult { updated, ..Default::default() }));
            }
            Outcome::Registered(update) => {
                if update && let Some(panel) = &self.details {
                    self.handle_details(ctx, panel.name.clone());
                }
                self.status = Status::Registered(update);
            }
            Outcome::Applied(files) => {
                self.selected.clear();
                if let Some(manager) = self.backend.as_ref().and_then(Backend::manager) {
                    self.status = Status::Applied { active: manager.state().active.len(), files };
                }
            }
            Outcome::Removed(name) => {
                self.selected.remove(&name);
                self.status = Status::Removed;
            }
            Outcome::ReviewModified(change, paths) => self.dialog = Some(Dialog::ModifiedFiles(change, paths)),
            Outcome::UninstalledKeepingFiles(files) => {
                self.selected.clear();
                self.status = Status::UninstalledKeepingFiles(files);
            }
            Outcome::Watching(path) => {
                self.show_watched = true;
                self.status = Status::Watching(path);
                self.start(ctx, Job::Scan);
            }
            Outcome::Unwatched(path) => {
                self.watched.remove(&path);
                if let Some(manager) = self.backend.as_ref().and_then(Backend::manager) {
                    self.missing_sources.retain(|name| manager.state().mods.get(name)
                        .and_then(|spec| spec.import_source()).and_then(Path::parent) != Some(path.as_path()));
                }
                self.status = Status::Unwatched(path);
            }
            Outcome::Scanned(scan) => {
                if let Ok(result) = &scan {
                    self.update_watched(result);
                }
                if !scan
                    .as_ref()
                    .is_ok_and(|scan| scan.added.is_empty() && scan.errors.is_empty())
                {
                    self.status = Status::Scanned(scan);
                }
            }
            Outcome::Refreshed(scan) => self.finish_refresh(scan, false),
            Outcome::Language(french) => self.set_language(ctx, french),
            Outcome::IgnoredVersion(version) => self.ignored_version = Some(version),
            Outcome::Restart => self.restarting = true,
            Outcome::UpdateFailed(message) => self.dialog = Some(Dialog::UpdateError(message)),
            Outcome::Failed(title, error) => {
                self.dialog = Some(Dialog::Notice(title, error.localized(self.french)));
            }
            Outcome::WorkerStopped => {
                self.dialog = Some(Dialog::Notice(
                    ("Operation interrupted", "Opération interrompue"),
                    tr(
                        self.french,
                        (
                            "The background operation stopped unexpectedly. Close and reopen the manager.",
                            "L’opération s’est arrêtée de façon inattendue. Fermez puis rouvrez le gestionnaire.",
                        ),
                    )
                    .to_owned(),
                ));
            }
        }
        if let Some(backend) = &self.backend {
            if let Some(manager) = backend.manager() {
                self.selected.retain(|name| manager.state().mods.contains_key(name));
            }
            self.installation = backend.manager().map(|manager| Installation {
                root: manager.root().to_path_buf(),
                mods: manager.state().mods.iter().map(|(name, spec)|
                    (name.clone(), spec.github_revision().map(str::to_owned))).collect(),
                active: manager.state().active.iter().cloned().collect(),
            });
            if self.tab == Tab::Local && let Some(panel) = &self.details
                && !self.installation.as_ref().is_some_and(|i| i.mods.contains_key(&panel.name)) {
                self.details = None;
            }
            self.conflicts = backend
                .manager()
                .zip(self.installation.as_ref())
                .map_or_else(Vec::new, |(manager, installation)| manager.conflicts(&(&installation.active | &self.selected)));
        }
    }

    fn update_watched(&mut self, scan: &ScanResult) {
        self.watched = scan.watched_directories.iter().map(|path| {
            let available = !scan.errors.iter().any(|e| e.source == *path);
            (path.clone(), available)
        }).collect();
    }

    fn finish_refresh(&mut self, mut scan: Result<ScanResult>, opening: bool) {
        if let Ok(scan) = &mut scan {
            self.update_watched(scan);
            self.missing_sources.clone_from(&scan.missing_active);
            if !scan.proposals.is_empty() {
                self.dialog = Some(Dialog::LocalUpdates(std::mem::take(&mut scan.proposals)));
            }
            if opening && scan.added.is_empty() && scan.updated.is_empty()
                && scan.removed.is_empty() && scan.errors.is_empty() {
                self.status = Status::Opened;
                return;
            }
        }
        self.status = Status::Scanned(scan);
    }

    fn begin_review(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        zip: bool,
        update: Option<String>,
    ) {
        let t = |text| tr(self.french, text);
        let source = if zip {
            FileDialog::new()
                .set_parent(frame)
                .set_title(t(("Select a ZIP mod", "Sélectionner un mod au format ZIP")))
                .add_filter(t(("ZIP archives", "Archives ZIP")), &["zip"])
                .pick_file()
        } else {
            FileDialog::new()
                .set_parent(frame)
                .set_title(t((
                    "Select the folder named after the mod",
                    "Sélectionner le dossier qui porte le nom du mod",
                )))
                .pick_folder()
        };
        let Some(source) = source else {
            return;
        };
        let is_update = update.is_some();
        let name = update.unwrap_or_else(|| {
            let component = if zip {
                source.file_stem()
            } else {
                source.file_name()
            };
            component
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
        self.dialog = Some(Dialog::Review(Box::new(Review {
            source: source.clone(),
            name,
            update: is_update,
            preview: None,
            error: None,
        })));
        self.start(ctx, Job::Preview(source, None));
    }

    fn collect_release(&mut self) {
        // Do not interrupt a mod operation or overwrite another dialog.
        if self.pending.is_some() || self.dialog.is_some() { return; }
        let Some(result) = self.check.as_ref().and_then(Check::take) else { return };
        self.check = None;
        match result {
            Ok(Some(release)) if self.manual_check ||
                self.ignored_version.as_ref() != Some(&release.version.to_string()) => {
                self.dialog = Some(Dialog::ManagerUpdate(release));
            }
            Ok(None) if self.manual_check => self.dialog = Some(Dialog::Notice(
                ("Battle Mod Manager", "Battle Mod Manager"),
                format!("{} (v{}).", tr(self.french, ("You’re up to date", "Votre version est à jour")), updates::VERSION),
            )),
            Err(error) if self.manual_check => self.dialog = Some(Dialog::UpdateError(error)),
            _ => {}
        }
    }

    fn main_panel(&mut self, root: &mut egui::Ui) -> Option<MainAction> {
        let t = |text| tr(self.french, text);
        let manager = self.backend.as_ref().and_then(Backend::manager);
        let installation = self.installation.as_ref();
        let no_dialog = self.dialog.is_none();
        let ready = no_dialog && self.backend.as_ref().is_some_and(Backend::is_ready);
        let can_manage_mods = no_dialog && manager.is_some();
        let mut action = None;

        egui::Panel::top("installation").show(root, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("Battle Mod Manager");
                ui.separator();
                ui.add_enabled_ui(ready, |ui| {
                    ui.menu_button(t(("Language", "Langue")), |ui| {
                        for (french, label) in [(false, "English"), (true, "Français")] {
                            if ui.selectable_label(self.french == french, label).clicked() {
                                if self.french != french {
                                    action = Some(MainAction::Language(french));
                                }
                                ui.close();
                            }
                        }
                    });
                });
                let label = if self.manual_check && self.check.is_some() {
                    ("Checking…", "Vérification…")
                } else {
                    ("Check for updates", "Vérifier les mises à jour")
                };
                if ui.add_enabled(no_dialog && !(self.manual_check && self.check.is_some()),
                    egui::Button::new(t(label))).clicked() {
                    action = Some(MainAction::CheckRelease);
                }
            });
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(ready, egui::Button::new(t(("Choose game folder…", "Choisir le dossier du jeu…")))).clicked() {
                    action = Some(MainAction::Game);
                }
                let path = installation.map_or_else(
                    || t(("No game folder selected.", "Aucun dossier de jeu sélectionné.")).to_owned(),
                    |i| i.root.display().to_string(),
                );
                ui.add(egui::Label::new(&path).truncate()).on_hover_text(&path);
            });
            ui.add_space(4.0);
        });

        egui::Panel::bottom("actions").show(root, |ui| {
            ui.add_space(3.0);
            if !self.conflicts.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, t((
                    "These mods cannot be installed together:",
                    "Ces mods ne peuvent pas être installés ensemble :",
                )));
                egui::ScrollArea::vertical().id_salt("conflicts").max_height(50.0).show(ui, |ui| {
                    for conflict in &self.conflicts {
                        ui.label(conflict.to_string());
                    }
                });
            }
            if installation.is_some() {
                ui.label(t((
                    "Close the game, then check the mods you want to install or uninstall.",
                    "Fermez le jeu, puis cochez les mods à installer ou à désinstaller.",
                )));
            }
            ui.horizontal(|ui| {
                let can_install = can_manage_mods && self.conflicts.is_empty()
                    && installation.is_some_and(|i| !self.selected.is_subset(&i.active));
                let can_uninstall = can_manage_mods
                    && installation.is_some_and(|i| !self.selected.is_disjoint(&i.active));
                if ui.add_enabled(can_install, egui::Button::new(t(("Install", "Installer"))).min_size(egui::vec2(96.0, 25.0))).clicked()
                    && let Some(i) = installation {
                    action = Some(MainAction::SetActive(&i.active | &self.selected));
                }
                if ui.add_enabled(can_uninstall, egui::Button::new(t(("Uninstall", "Désinstaller"))).min_size(egui::vec2(96.0, 25.0))).clicked()
                    && let Some(i) = installation {
                    action = Some(MainAction::SetActive(&i.active - &self.selected));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak(concat!("v", env!("CARGO_PKG_VERSION")));
                });
            });
            if self.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t(("Working…", "Opération en cours…")));
                });
            } else if !matches!(self.status, Status::Opened) {
                egui::ScrollArea::vertical().id_salt("status").max_height(55.0).show(ui, |ui| {
                    self.status.show(ui, self.french);
                });
            }
            ui.add_space(3.0);
        });

        if let Some(panel) = &mut self.details {
            if panel.show(root, self.french) {
                self.details = None;
            }
        }
        egui::CentralPanel::default().show(root, |ui| {
            if let Some(list_action) = self.mod_list(ui, can_manage_mods) {
                action = Some(list_action);
            }
        });
        action
    }

    fn handle_details(&mut self, ctx: &egui::Context, name: String) {
        let source = if self.tab == Tab::Github {
            let pack = self.catalog.as_ref().and_then(|packs| packs.iter()
                .find(|p| catalog_title(&p.name) == catalog_title(&name)));
            details::Source::Github(pack.cloned())
        } else {
            let path = self.backend.as_ref().and_then(Backend::manager)
                .and_then(|m| m.state().mods.get(&name))
                .and_then(|spec| spec.import_source()).map(Path::to_owned);
            details::Source::Local(path)
        };
        self.details = Some(details::Panel::open(ctx, name, source, self.french));
    }

    fn handle(&mut self, ctx: &egui::Context, frame: &eframe::Frame, action: MainAction) {
        let t = |text| tr(self.french, text);
        match action {
            MainAction::Details(name) => self.handle_details(ctx, name),
            MainAction::Catalog => {
                self.request = Some(CatalogRequest::start(ctx.clone()));
            }
            MainAction::Switch(tab) => {
                if self.tab != tab {
                    self.details = None;
                    self.tab = tab;
                    self.selected.clear();
                    if let Some(m) = self.backend.as_ref().and_then(Backend::manager) {
                        self.conflicts = m.conflicts(&m.state().active);
                    }
                }
            }
            MainAction::Download(pack) => {
                let progress = Progress::default();
                self.dialog = Some(Dialog::FetchPack(pack.name.clone(), pack.count(), progress.clone()));
                self.start(ctx, Job::DownloadGithub(pack, progress, ctx.clone()));
            }
            MainAction::CheckRelease => {
                self.manual_check = true;
                self.check.get_or_insert_with(|| Check::start(ctx.clone()));
            }
            MainAction::Language(french) => self.start(ctx, Job::Language(french)),
            MainAction::Game => {
                let mut picker = FileDialog::new()
                    .set_parent(frame)
                    .set_title(t(("Game installation folder", "Dossier racine du jeu")));
                if let Some(manager) = self.backend.as_ref().and_then(Backend::manager) {
                    picker = picker.set_directory(manager.root());
                }
                if let Some(path) = picker.pick_folder() {
                    self.start(ctx, Job::Open(path));
                }
            }
            MainAction::Add => self.dialog = Some(Dialog::ChooseSource { update: None }),
            MainAction::Refresh => self.start(ctx, Job::Refresh),
            MainAction::Clean => self.dialog = Some(Dialog::Clean),
            MainAction::Unwatch(path) => self.dialog = Some(Dialog::Unwatch(path)),
            MainAction::Watch => {
                if let Some(path) = FileDialog::new()
                    .set_parent(frame)
                    .set_title(t((
                        "Select the parent folder containing mods",
                        "Sélectionner le répertoire parent contenant les mods",
                    )))
                    .pick_folder()
                {
                    self.start(ctx, Job::Watch(path));
                }
            }
            MainAction::SetActive(mods) => {
                let Some(manager) = self.backend.as_ref().and_then(Backend::manager) else { return };
                let state = manager.state();
                let mut sensitive = Vec::new();
                for name in mods.iter().filter(|n| !state.active.contains(n)) {
                    if let Some(spec) = state.mods.get(name) {
                        sensitive.extend(spec.sensitive_targets().map(|p| format!("{name} — {p}")));
                    }
                }
                if sensitive.is_empty() {
                    self.start(ctx, Job::Change(SelectionChange::Apply(mods), BTreeSet::new()));
                } else {
                    self.dialog = Some(Dialog::Sensitive(mods, sensitive));
                }
            }
            MainAction::Update(name) => self.dialog = Some(Dialog::ChooseSource { update: Some(name) }),
            MainAction::Remove(name) => self.dialog = Some(Dialog::Remove(name)),
        }
    }

    fn show_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let french = self.french;
        let t = |text| tr(french, text);
        let manager = self.backend.as_ref().and_then(Backend::manager);
        let busy = self.pending.is_some();
        let mut close = false;
        let mut choose_source = None;
        let mut pick_target = false;
        let mut job = None;

        egui::Modal::new(egui::Id::unique("manager-dialog")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 70.0).clamp(360.0, 670.0));
            match &mut dialog {
                Dialog::Clean => {
                    ui.heading(t(("Clean storage?", "Nettoyer le stockage ?")));
                    ui.label(t(("Remove unused cached files across all installations. Registered mods, backups and source folders are kept.",
                        "Supprimer les fichiers inutilisés du cache de toutes les installations. Les mods enregistrés, sauvegardes et dossiers sources sont conservés.")));
                    ui.horizontal(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if ui.button(t(("Clean", "Nettoyer"))).clicked() {
                            job = Some(Job::Clean);
                            close = true;
                        }
                    });
                }
                Dialog::Sensitive(mods, targets) => {
                    ui.heading(t(("Local executable content", "Contenu exécutable local")));
                    warn_code(ui, french);
                    egui::ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                        for item in targets.iter() { ui.label(item); }
                    });
                    ui.horizontal(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if ui.button(t(("Install anyway", "Installer quand même"))).clicked() {
                            job = Some(Job::Change(SelectionChange::Apply(std::mem::take(mods)), BTreeSet::new()));
                            close = true;
                        }
                    });
                }
                Dialog::LocalUpdates(updates) => {
                    ui.heading(t(("Local updates available", "Mises à jour locales disponibles")));
                    ui.label(t(("Close the game before applying. Cancel to keep current versions and sources.",
                        "Fermez le jeu avant de continuer. Annuler conserve les versions et sources actuelles.")));
                    if updates.values().any(|s| s.sensitive_targets().next().is_some()) { warn_code(ui, french); }
                    egui::ScrollArea::vertical().max_height(250.).show(ui, |ui| {
                        for (name, spec) in updates.iter() {
                            ui.strong(name);
                            let old = manager.and_then(|m| m.state().mods.get(name));
                            show_source(ui, french, old, spec);
                            for path in spec.sensitive_targets() { ui.label(path); }
                        }
                    });
                    ui.horizontal(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if close { self.status = Status::Deferred; }
                        if ui.button(t(("Apply updates", "Appliquer les mises à jour"))).clicked() {
                            job = Some(Job::Approve(std::mem::take(updates)));
                            close = true;
                        }
                    });
                }
                Dialog::FetchPack(name, count, progress) => {
                    ui.heading(name.as_str());
                    ui.label(t(("Downloading and verifying files…", "Téléchargement et vérification des fichiers…")));
                    let done = progress.done();
                    ui.add(egui::ProgressBar::new(done as f32 / *count as f32).text(format!("{done} / {count}")));
                    if ui.add_enabled(!progress.cancelled(), egui::Button::new(t(CANCEL))).clicked() { progress.cancel(); }
                }
                Dialog::CatalogPreview(tree, preview) => {
                    ui.heading(&preview.name);
                    if let Some(manager) = manager {
                        show_preview(ui, french, manager.root(), preview, manager.state().mods.get(&preview.name));
                        ui.label(t(("Close the game before installing.", "Fermez le jeu avant l’installation.")));
                        ui.horizontal(|ui| {
                            close = ui.button(t(CANCEL)).clicked();
                            if ui.button(t(("Apply update", "Appliquer la mise à jour"))).clicked() {
                                job = Some(Job::InstallGithub(preview.name.clone(), preview.spec.clone(), tree.clone()));
                                close = true;
                            }
                        });
                    }
                }
                Dialog::ManagerUpdate(release) => {
                    ui.heading(t(("Battle Mod Manager update", "Mise à jour de Battle Mod Manager")));
                    ui.label(format!("{}: v{}   ·   {}: v{}", t(("Installed", "Version installée")), updates::VERSION,
                        t(("Available", "Version disponible")), release.version));
                    ui.horizontal_wrapped(|ui| {
                        let ready = self.backend.as_ref().is_some_and(Backend::is_ready);
                        if let Some(asset) = &release.asset
                            && ui.add_enabled(ready, egui::Button::new(t(("Update and restart", "Mettre à jour et redémarrer")))).clicked() {
                            job = Some(Job::InstallManager(asset.clone(), french));
                        }
                        ui.hyperlink_to(t(("View release on GitHub", "Voir la version sur GitHub")), updates::RELEASES);
                        close = ui.button(t(("Remind me later", "Rappeler plus tard"))).clicked();
                        if ui.add_enabled(ready,
                            egui::Button::new(t(("Skip this version", "Ignorer cette version")))).clicked() {
                            job = Some(Job::IgnoreVersion(release.version.to_string()));
                            close = true;
                        }
                    });
                }
                Dialog::Downloading => {
                    ui.heading(t(("Updating Battle Mod Manager", "Mise à jour de Battle Mod Manager")));
                    ui.spinner();
                    ui.label(t(("Downloading and verifying the update before restart…",
                                "Téléchargement et vérification avant le redémarrage…")));
                }
                Dialog::UpdateError(error) => {
                    ui.heading(t(("Manager update unavailable", "Mise à jour du gestionnaire indisponible")));
                    ui.label(error.as_str());
                    ui.hyperlink_to(t(("Open GitHub releases", "Voir les versions sur GitHub")), updates::RELEASES);
                    close = ui.button(t(("Close", "Fermer"))).clicked();
                }
                Dialog::ModifiedFiles(change, paths) => {
                    ui.heading(t(("Files changed outside the manager", "Fichiers modifiés hors du gestionnaire")));
                    ui.label(t(("Keep the files below as they are (including missing files) and finish uninstalling? Other mod files will be uninstalled normally.",
                                "Laisser les fichiers ci-dessous en l’état (y compris les fichiers absents) et terminer la désinstallation ? Les autres fichiers du mod seront désinstallés normalement.")));
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for path in paths.iter() { ui.label(path); }
                    });
                    ui.horizontal_wrapped(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if ui.button(t(("Keep changes and uninstall", "Conserver les modifications et désinstaller"))).clicked() {
                            job = Some(Job::Change(change.clone(), paths.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::Notice(title, message) => {
                    ui.heading(t(*title));
                    egui::ScrollArea::vertical()
                        .max_height(240.0)
                        .show(ui, |ui| ui.label(message.as_str()));
                    close = ui.button(t(("OK", "OK"))).clicked();
                }
                Dialog::ChooseSource { update } => {
                    if let Some(name) = update.as_deref() {
                        ui.heading(t(("Update mod", "Mettre à jour le mod")));
                        ui.label(name);
                    } else {
                        ui.heading(t(("Add a mod", "Ajouter un mod")));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(t(("Choose a folder…", "Choisir un dossier…")))
                            .clicked()
                        {
                            choose_source = Some((false, update.clone()));
                        }
                        if ui.button(t(("Choose a ZIP…", "Choisir un ZIP…"))).clicked() {
                            choose_source = Some((true, update.clone()));
                        }
                        close = ui.button(t(CANCEL)).clicked();
                    });
                }
                Dialog::Review(review) => {
                    ui.heading(format!(
                        "{} — {}",
                        t(("Destination preview", "Aperçu des destinations")),
                        review.name
                    ));
                    if let Some(manager) = manager {
                        if let Some(preview) = &review.preview {
                            let old = if review.update {
                                manager.state().mods.get(&review.name)
                            } else {
                                None
                            };
                            if review.update {
                                show_source(ui, french, old, &preview.spec);
                                if preview.spec.sensitive_targets().next().is_some() { warn_code(ui, french); }
                            }
                            show_preview(ui, french, manager.root(), preview, old);
                        }
                        if review.update && manager.state().active.contains(&review.name) {
                            ui.label(t((
                                "This mod is installed. Close the game before updating it.",
                                "Ce mod est installé. Fermez le jeu avant de le mettre à jour.",
                            )));
                        }
                    }
                    if let Some(error) = &review.error {
                        egui::ScrollArea::vertical()
                            .max_height(105.0)
                            .show(ui, |ui| {
                                ui.colored_label(ui.visuals().error_fg_color, error);
                            });
                    }
                    if busy {
                        ui.spinner();
                    }
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            pick_target = ui.button(t(CHANGE_TARGET)).clicked();
                            close = ui.button(t(CANCEL)).clicked();
                            let confirm = if review.update {
                                t(("Update", "Mettre à jour"))
                            } else {
                                t(("Add to list", "Ajouter à la liste"))
                            };
                            if ui
                                .add_enabled(review.preview.is_some(), egui::Button::new(confirm))
                                .clicked()
                            {
                                if let Some(preview) = review.preview.take() {
                                    job = Some(Job::Register(
                                        review.name.clone(),
                                        preview.spec,
                                        review.update,
                                    ));
                                }
                                close = true;
                            }
                        });
                    });
                }
                Dialog::Unwatch(path) => {
                    ui.heading(t(("Stop watching this directory?", "Arrêter le suivi de ce répertoire ?")));
                    ui.label(path.display().to_string());
                    ui.label(t((
                        "Inactive mods from this directory will leave the list. Installed mods and all files will stay in place. Adding the directory again will rediscover all its mods.",
                        "Les mods inactifs de ce répertoire seront retirés de la liste. Les mods installés et tous les fichiers seront conservés. Si vous ajoutez à nouveau le répertoire, tous ses mods seront redétectés.",
                    )));
                    ui.horizontal(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if ui.button(t(("Stop watching", "Arrêter le suivi"))).clicked() {
                            job = Some(Job::Unwatch(path.clone()));
                            close = true;
                        }
                    });
                }
                Dialog::Remove(name) => {
                    ui.heading(name.as_str());
                    let installed = self.installation.as_ref().is_some_and(|i| i.active.contains(name.as_str()));
                    let github = self.installation.as_ref()
                        .is_some_and(|i| i.mods.get(name.as_str()).is_some_and(Option::is_some));
                    let (message, confirm) = if github && installed {
                        (("Uninstall this mod and remove its download from this library?",
                          "Désinstaller ce mod et retirer son téléchargement de cette bibliothèque ?"),
                         ("Uninstall and remove", "Désinstaller et retirer"))
                    } else if github {
                        (("Remove the download from this library? No game files will change.",
                          "Retirer le téléchargement de cette bibliothèque ? Aucun fichier du jeu ne sera modifié."),
                         ("Remove download", "Retirer le téléchargement"))
                    } else if installed {
                        (("This mod is installed. Uninstall it and remove it from the list?",
                          "Ce mod est installé. Le désinstaller et le retirer de la liste ?"),
                         ("Uninstall and remove", "Désinstaller et retirer"))
                    } else {
                        (("Remove this mod from the list? No game files will change.",
                          "Retirer ce mod de la liste ? Aucun fichier du jeu ne sera modifié."),
                         ("Remove from list", "Retirer de la liste"))
                    };
                    ui.label(t(message));
                    if github {
                        ui.label(t(("The GitHub catalog is unaffected. You can download the mod again if it is still available.",
                                    "Le catalogue GitHub reste intact. Vous pourrez télécharger à nouveau ce mod s’il est toujours disponible.")));
                    }
                    ui.horizontal(|ui| {
                        close = ui.button(t(CANCEL)).clicked();
                        if ui.button(t(confirm)).clicked() {
                            job = Some(Job::Change(SelectionChange::Remove(name.clone()), BTreeSet::new()));
                            close = true;
                        }
                    });
                }
            }
        });
        if !busy
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            close = true;
        }
        if pick_target && let (Dialog::Review(review), Some(manager)) = (&mut dialog, manager) {
            let root = manager.root();
            if let Some(path) = FileDialog::new()
                .set_parent(frame)
                .set_directory(root)
                .set_title(t((
                    "Choose a destination inside the game folder",
                    "Choisir un dossier cible dans le jeu",
                )))
                .pick_folder()
            {
                match destination(root, &path) {
                    Some(relative) => {
                        review.preview = None;
                        review.error = None;
                        job = Some(Job::Preview(review.source.clone(), Some(relative)));
                    }
                    None => {
                        review.error = Some(
                            t((
                                "Choose a folder inside the game installation.",
                                "Choisissez un dossier à l’intérieur de l’installation du jeu.",
                            ))
                            .to_owned(),
                        )
                    }
                }
            }
        }
        if !close {
            self.dialog = Some(dialog);
        }
        if let Some((zip, update)) = choose_source {
            self.begin_review(ctx, frame, zip, update);
        }
        if let Some(job) = job {
            if matches!(job, Job::InstallManager(..)) {
                self.dialog = Some(Dialog::Downloading);
            }
            self.start(ctx, job);
        }
    }
}

impl eframe::App for ModManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.collect(ctx);
        if self.restarting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.collect_release();
        if self.pending.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let action = self.main_panel(ui);
        if self.dialog.is_some() {
            self.show_dialog(ctx, frame);
        } else if let Some(action) = action {
            self.handle(ctx, frame, action);
        } else if self.backend.as_ref().and_then(Backend::manager).is_some() {
            let until_scan = self.next_scan.saturating_duration_since(Instant::now());
            if until_scan.is_zero() {
                self.start(ctx, Job::Scan);
            } else {
                ctx.request_repaint_after(until_scan);
            }
        }
    }
}

fn warn_code(ui: &mut egui::Ui, french: bool) {
    ui.colored_label(ui.visuals().warn_fg_color, tr(french, (
        "This local selection adds or changes executable code or scripts. Continue only if you trust the source.",
        "Cette sélection locale ajoute ou modifie du code exécutable ou des scripts. Continuez uniquement si la source est fiable.",
    )));
}

fn show_source(ui: &mut egui::Ui, french: bool, old: Option<&ModSpec>, next: &ModSpec) {
    let previous = old.and_then(ModSpec::import_source);
    if previous != next.import_source() {
        let from = previous.map(|p| p.display().to_string())
            .unwrap_or_else(|| tr(french, ("Unknown", "Inconnue")).into());
        ui.colored_label(ui.visuals().warn_fg_color, format!("{} {from}",
            tr(french, ("Source changed. Previous:", "Source modifiée. Ancienne source :"))));
    }
    if let Some(path) = next.import_source() { ui.label(format!("Source : {}", path.display())); }
}

fn destination(root: &Path, path: &Path) -> Option<String> {
    let root = root.canonicalize().ok()?;
    let path = path.canonicalize().ok()?;
    let relative = path.strip_prefix(root).ok()?;
    Some(relative.to_str()?.replace('\\', "/"))
}

fn show_preview(
    ui: &mut egui::Ui,
    french: bool,
    root: &Path,
    preview: &Preview,
    old: Option<&powerbattle_engine::ModSpec>,
) {
    let t = |text| tr(french, text);
    ui.label(format!(
        "{} {}",
        t(("Destination:", "Cible :")),
        root.join(&preview.prefix).display()
    ));
    let count = |kind| {
        preview
            .entries
            .iter()
            .filter(|entry| entry.kind == kind)
            .count()
    };
    let replacements = count(PreviewKind::Replace);
    let additions = count(PreviewKind::Add);
    let patches = count(PreviewKind::Patch);
    ui.label(if french {
        format!("{replacements} remplacement(s), {additions} ajout(s), {patches} patch(s).")
    } else {
        format!("{replacements} replacement(s), {additions} addition(s), {patches} patch(es).")
    });
    let removed: Vec<_> = old
        .into_iter()
        .flat_map(powerbattle_engine::ModSpec::targets)
        .filter(|path| {
            !preview.spec.files.contains_key(*path) && !preview.spec.patches.contains_key(*path)
        })
        .collect();
    let row_height = ui.text_style_height(&egui::TextStyle::Body);
    let rows = preview.entries.len() + removed.len();
    egui::ScrollArea::vertical()
        .max_height((ui.ctx().content_rect().height() - 220.0).clamp(100.0, 320.0))
        .show_rows(ui, row_height, rows, |ui, range| {
            for index in range {
                let (action, path) = if let Some(entry) = preview.entries.get(index) {
                    let action = match entry.kind {
                        PreviewKind::Add => t(("Add", "Ajout")),
                        PreviewKind::Replace => t(("Replace", "Remplacement")),
                        PreviewKind::Patch => "Patch",
                    };
                    (action, entry.path.as_str())
                } else {
                    (
                        t(("Removed in this version", "Retiré de cette version")),
                        removed[index - preview.entries.len()],
                    )
                };
                let label = format!("{action} — {path}");
                ui.add(egui::Label::new(&label).truncate())
                    .on_hover_text(label);
            }
        });
}
