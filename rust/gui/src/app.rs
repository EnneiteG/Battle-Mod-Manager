use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui;
use powerbattle_engine::{Conflict, Preview, PreviewKind, Result, ScanResult};
use rfd::FileDialog;

use crate::work::{Backend, Job, Outcome, Pending, SelectionChange, Text};
use crate::updates::{self, Available, Check};
use crate::online::{Pack, Progress};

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
    Applied { active: usize, files: usize },
    UninstalledKeepingFiles(usize),
    Removed,
    Watching(PathBuf),
    Scanned(Result<ScanResult>),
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
    Catalog,
    FetchPack(String, usize, Progress),
    CatalogPreview(String, Box<Preview>),
    ManagerUpdate(Available),
    Downloading,
    UpdateError(String),
    ModifiedFiles(SelectionChange, BTreeSet<String>),
    Notice(Text, String),
    ChooseSource { update: Option<String> },
    Review(Box<Review>),
    Remove(String),
}

enum MainAction {
    Catalog,
    CheckRelease,
    Language(bool),
    Game,
    Add,
    Watch,
    Refresh,
    SetActive(BTreeSet<String>),
    Update(String),
    Remove(String),
}

struct Installation {
    root: PathBuf,
    mods: Vec<String>,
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
    check: Option<Check>,
    manual_check: bool,
    ignored_version: Option<String>,
    restarting: bool,
    catalog: Option<Vec<Pack>>,
    catalog_error: Option<String>,
    catalog_token: String,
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
            check: Some(Check::start(ctx.clone())),
            manual_check: false,
            ignored_version: None,
            restarting: false,
            catalog: None,
            catalog_error: None,
            catalog_token: String::new(),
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
        let Some((backend, outcome)) = self.pending.as_ref().and_then(Pending::take) else {
            return;
        };
        self.backend = Some(backend);
        self.pending = None;
        self.next_scan = Instant::now() + SCAN_INTERVAL;
        match outcome {
            Outcome::GithubList(result) => match result {
                Ok(packs) => { self.catalog = Some(packs); self.catalog_error = None; }
                Err(error) => { self.catalog_error = Some(error); }
            },
            Outcome::GithubPreview(revision, result) => {
                let cancelled = matches!(&self.dialog, Some(Dialog::FetchPack(_, _, p)) if p.cancelled());
                self.dialog = Some(match result {
                    Ok(preview) if !cancelled => Dialog::CatalogPreview(revision, Box::new(preview)),
                    Err(error) if !cancelled => { self.catalog_error = Some(error); Dialog::Catalog }
                    _ => Dialog::Catalog,
                });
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
                self.selected.clear();
                self.missing_sources.clear();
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
            Outcome::Registered(update) => self.status = Status::Registered(update),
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
                self.status = Status::Watching(path);
                self.start(ctx, Job::Scan);
            }
            Outcome::Scanned(scan) => {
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
                mods: manager.state().mods.keys().cloned().collect(),
                active: manager.state().active.iter().cloned().collect(),
            });
            self.conflicts = backend
                .manager()
                .zip(self.installation.as_ref())
                .map_or_else(Vec::new, |(manager, installation)| manager.conflicts(&(&installation.active | &self.selected)));
        }
    }

    fn finish_refresh(&mut self, scan: Result<ScanResult>, opening: bool) {
        if let Ok(scan) = &scan {
            self.missing_sources.clone_from(&scan.missing_active);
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

    fn main_panel(&mut self, ctx: &egui::Context) -> Option<MainAction> {
        let t = |text| tr(self.french, text);
        let manager = self.backend.as_ref().and_then(Backend::manager);
        let installation = self.installation.as_ref();
        let no_dialog = self.dialog.is_none();
        let ready = no_dialog && self.backend.as_ref().is_some_and(Backend::is_ready);
        let can_manage_mods = no_dialog && manager.is_some();
        let mut action = None;

        egui::TopBottomPanel::top("installation").show(ctx, |ui| {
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
            ui.label(installation.map_or_else(
                || {
                    t((
                        "No game folder selected.",
                        "Aucun dossier de jeu sélectionné.",
                    ))
                    .to_owned()
                },
                |installation| installation.root.display().to_string(),
            ));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        ready,
                        egui::Button::new(t(("Choose game folder…", "Choisir le dossier du jeu…"))),
                    )
                    .clicked()
                {
                    action = Some(MainAction::Game);
                }
                if ui.add_enabled(ready, egui::Button::new(t(("Browse GitHub mods…", "Catalogue GitHub…")))).clicked() {
                    action = Some(MainAction::Catalog);
                }
                ui.add_enabled_ui(can_manage_mods, |ui| {
                    if ui
                        .button(t((
                            "Add mod directory…",
                            "Ajouter un répertoire de mods…",
                        )))
                        .on_hover_text(t((
                            "List the mods in this directory and detect new ones without installing them.",
                            "Lister les mods de ce répertoire et détecter les nouveaux sans les installer.",
                        )))
                        .clicked()
                    {
                        action = Some(MainAction::Watch);
                    }
                    if ui.button(t(("Add a mod…", "Ajouter un mod…"))).clicked() {
                        action = Some(MainAction::Add);
                    }
                    if ui.button(t(("Refresh list", "Actualiser la liste")))
                        .on_hover_text(t(("Reload mods from watched directories and apply updates to installed mods.",
                                          "Relire les mods des répertoires suivis et appliquer les mises à jour des mods installés.")))
                        .clicked() {
                        action = Some(MainAction::Refresh);
                    }
                });
            });
            ui.add_space(6.0);
        });

        egui::TopBottomPanel::bottom("version").show(ctx, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.weak(concat!("v", env!("CARGO_PKG_VERSION")));
            });
        });
        // The middle panel owns the remaining space. Render its footer inside it
        // so conflicts and Apply remain reachable even with a long mod list.
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(t(("Mods for this installation", "Mods de cette installation")));
            ui.add_space(12.0);
            let list_height = (ui.available_height() - 185.0).max(50.0);
            let mut changed = false;
            egui::ScrollArea::vertical()
                .id_salt("catalogue")
                .max_height(list_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(installation) = installation {
                        if installation.mods.is_empty() {
                            ui.label(t(("No mods added.", "Aucun mod ajouté.")));
                        }
                        for name in &installation.mods {
                            ui.push_id(name, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let mut selected = self.selected.contains(name);
                                    if ui.add_enabled(can_manage_mods, egui::Checkbox::new(&mut selected, name)).changed() {
                                        changed = true;
                                        if selected {
                                            self.selected.insert(name.clone());
                                        } else {
                                            self.selected.remove(name);
                                        }
                                    }
                                    if installation.active.contains(name) {
                                        let green = if ui.visuals().dark_mode {
                                            egui::Color32::from_rgb(116, 218, 136)
                                        } else {
                                            egui::Color32::from_rgb(20, 109, 49)
                                        };
                                        ui.colored_label(green, t(("Active in manager", "Actif dans le gestionnaire")));
                                        if self.missing_sources.contains(name) {
                                            ui.colored_label(ui.visuals().warn_fg_color, t(("Warning", "Attention")))
                                                .on_hover_text(t(("The mod folder or ZIP is missing from the watched mod directories. The mod is still installed and can be uninstalled.",
                                                                  "Le dossier ou le ZIP de ce mod a disparu des répertoires de mods suivis. Le mod est toujours installé et peut être désinstallé.")));
                                        }
                                    } else {
                                        ui.weak(t(("Inactive in manager", "Inactif dans le gestionnaire")));
                                    }
                                    if ui.add_enabled(can_manage_mods, egui::Button::new(t(("Update…", "Mettre à jour…")))).clicked() {
                                        action = Some(MainAction::Update(name.clone()));
                                    }
                                    if ui.add_enabled(can_manage_mods, egui::Button::new(t(("Remove from list…", "Retirer de la liste…")))).clicked() {
                                        action = Some(MainAction::Remove(name.clone()));
                                    }
                                });
                            });
                            ui.separator();
                        }
                    }
                });

            if changed && let (Some(manager), Some(installation)) = (manager, installation) {
                self.conflicts = manager.conflicts(&(&installation.active | &self.selected));
            }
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
            ui.label(t((
                "Close the game, then check the mods you want to install or uninstall.",
                "Fermez le jeu, puis cochez les mods à installer ou à désinstaller.",
            )));
            ui.horizontal(|ui| {
                let can_install = can_manage_mods && self.conflicts.is_empty()
                    && installation.is_some_and(|i| !self.selected.is_subset(&i.active));
                let can_uninstall = can_manage_mods
                    && installation.is_some_and(|i| !self.selected.is_disjoint(&i.active));
                if ui.add_enabled(can_install, egui::Button::new(t(("Install", "Installer")))).clicked()
                    && let Some(i) = installation {
                    action = Some(MainAction::SetActive(&i.active | &self.selected));
                }
                if ui.add_enabled(can_uninstall, egui::Button::new(t(("Uninstall", "Désinstaller")))).clicked()
                    && let Some(i) = installation {
                    action = Some(MainAction::SetActive(&i.active - &self.selected));
                }
            });
            if self.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(t(("Working…", "Opération en cours…")));
                });
            } else {
                egui::ScrollArea::vertical().id_salt("status").max_height(55.0).show(ui, |ui| {
                    self.status.show(ui, self.french);
                });
            }
        });

        action
    }

    fn handle(&mut self, ctx: &egui::Context, frame: &eframe::Frame, action: MainAction) {
        let t = |text| tr(self.french, text);
        match action {
            MainAction::Catalog => {
                self.dialog = Some(Dialog::Catalog);
                self.catalog_error = None;
                self.start(ctx, Job::BrowseGithub(self.catalog_token.trim().into()));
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
            MainAction::SetActive(mods) => self.start(ctx, Job::Change(SelectionChange::Apply(mods), BTreeSet::new())),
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
        let mut next_dialog = None;

        egui::Modal::new(egui::Id::new("manager-dialog")).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 70.0).clamp(360.0, 670.0));
            match &mut dialog {
                Dialog::Catalog => {
                    ui.heading(t(("GitHub mod catalog", "Catalogue de mods GitHub")));
                    ui.hyperlink_to("EnneiteG / Jedi-Power-Battles-Mods", "https://github.com/EnneiteG/Jedi-Power-Battles-Mods");
                    if let Some(error) = &self.catalog_error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    ui.collapsing(t(("Private repository access", "Accès au dépôt privé")), |ui| {
                        ui.label(t(("For private access, use a fine-grained GitHub token with read-only Contents access to this repository. It stays in memory for this session.",
                                    "Pour un dépôt privé, utilisez un jeton GitHub à granularité fine avec accès Contenus en lecture seule à ce dépôt. Il reste en mémoire pour cette session.")));
                        ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.catalog_token).password(true)
                            .hint_text(t(("Read-only token", "Jeton en lecture seule"))));
                    });
                    if !busy && self.catalog_error.is_some() {
                        ui.label(t(("If GitHub returns 404, check your repository access. For 403/429, check permissions or try again later.",
                                    "Erreur 404 : vérifiez votre accès au dépôt. Pour 403/429, vérifiez les permissions ou réessayez plus tard.")));
                    }
                    if manager.is_none() && !busy {
                        ui.label(t(("Choose a game folder in the main window to install mods.", "Choisissez un dossier de jeu dans la fenêtre principale pour installer des mods.")));
                    }
                    if busy {
                        ui.spinner();
                    } else if let Some(packs) = &self.catalog {
                        if packs.is_empty() { ui.label(t(("No mod packs found.", "Aucun pack trouvé."))); }
                        egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.45).show(ui, |ui| {
                            for pack in packs {
                                ui.push_id(&pack.name, |ui| ui.horizontal_wrapped(|ui| {
                                    ui.label(&pack.name);
                                    ui.weak(format!("{:.1} MiB", pack.size as f64 / 1048576.0));
                                    let existing = manager.and_then(|m| m.state().mods.get(&pack.name));
                                    let active = manager.is_some_and(|m| m.state().active.contains(&pack.name));
                                    match existing {
                                        Some(spec) if spec.github_revision().is_none() => {
                                            ui.weak(t(("Already in local library", "Déjà dans la bibliothèque locale")));
                                        }
                                        Some(spec) if active && spec.github_revision() == Some(&pack.revision) => {
                                            ui.weak(t(("Installed", "Installé")));
                                        }
                                        _ => {
                                            let label = if existing.is_some_and(|s| s.github_revision() != Some(&pack.revision)) {
                                                ("Preview update", "Voir la mise à jour")
                                            } else {
                                                ("Download and preview", "Télécharger et vérifier")
                                            };
                                            if ui.add_enabled(manager.is_some(), egui::Button::new(t(label))).clicked() {
                                                let progress = Progress::default();
                                                next_dialog = Some(Dialog::FetchPack(pack.name.clone(), pack.count(), progress.clone()));
                                                self.catalog_error = None;
                                                job = Some(Job::DownloadGithub(pack.clone(), self.catalog_token.trim().into(), progress, ctx.clone()));
                                            }
                                        }
                                    }
                                }));
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!busy, egui::Button::new(t(("Refresh catalog", "Actualiser le catalogue")))).clicked() {
                            self.catalog_error = None;
                            job = Some(Job::BrowseGithub(self.catalog_token.trim().into()));
                        }
                        close = ui.add_enabled(!busy, egui::Button::new(t(("Close", "Fermer")))).clicked();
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
                            if ui.button(t(CANCEL)).clicked() { next_dialog = Some(Dialog::Catalog); }
                            if ui.button(t(("Install", "Installer"))).clicked() {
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
                Dialog::Remove(name) => {
                    ui.heading(name.as_str());
                    let installed = self.installation.as_ref().is_some_and(|i| i.active.contains(name.as_str()));
                    let (message, confirm) = if installed {
                        (("This mod is installed. Uninstall it and remove it from the list?",
                          "Ce mod est installé. Le désinstaller et le retirer de la liste ?"),
                         ("Uninstall and remove", "Désinstaller et retirer"))
                    } else {
                        (("Remove this mod from the list? No game files will change.",
                          "Retirer ce mod de la liste ? Aucun fichier du jeu ne sera modifié."),
                         ("Remove from list", "Retirer de la liste"))
                    };
                    ui.label(t(message));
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
        if next_dialog.is_some() {
            self.dialog = next_dialog;
        } else if !close {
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
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.collect(ctx);
        if self.restarting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.collect_release();
        if self.pending.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let action = self.main_panel(ctx);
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
