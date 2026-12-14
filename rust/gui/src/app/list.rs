use super::{Backend, Installation, MainAction, ModManagerApp, Pack, tr};
use eframe::egui::{self, Align, Layout, Rect, Role, Sense, Stroke, Ui, WidgetInfo, vec2};
use std::collections::BTreeMap;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, PointerButton, RawInput, pos2};

    #[test]
    fn drag_name_divider_then_shrink_and_restore_window() {
        let ctx = Context::default();
        let mut columns = Columns::default();
        let mut draw = |width, events| {
            let mut result = ([0.0; 4], egui::Pos2::ZERO);
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 455.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let origin = ui.cursor().min;
                    let widths = columns.header(ui, true, true);
                    result = (widths, origin + vec2(widths[0], 12.0));
                });
            });
            result
        };
        let (initial, start) = draw(850., vec![]);
        let end = pos2(start.x - 230., start.y);
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(850., vec![Event::PointerMoved(start), click(start, true)]);
        draw(850., vec![Event::PointerMoved(end)]);
        let (after, _) = draw(850., vec![click(end, false)]);
        assert!(after[0] < initial[0] - 200. && after[1] > initial[1] + 200.);
        let (small, _) = draw(580., vec![]);
        assert!(small.iter().sum::<f32>() <= 580.);
        assert!(small.iter().zip(Columns::MIN).all(|(&w, min)| w >= min));
        assert_eq!(draw(850., vec![]).0, after);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    Github,
    Local,
}

struct Row<'a> {
    name: &'a str,
    pack: Option<&'a Pack>,
    revision: Option<&'a str>,
    local: bool,
}

// Keep downloaded mods reachable for offline removal, even if a pack was
// renamed or removed upstream. Only the stored origin determines ownership.
fn rows<'a>(tab: Tab, installation: Option<&'a Installation>, packs: &'a [Pack]) -> Vec<Row<'a>> {
    let mut entries = BTreeMap::new();
    if tab == Tab::Github {
        for pack in packs {
            // A renamed catalog folder must not create a second download or
            // lose the active state of a mod registered under the old name.
            let title = super::catalog_title(&pack.name);
            let key = if title == super::SABER_NAME
                && installation.is_some_and(|i| {
                    i.mods.contains_key(super::OLD_SABER_NAME) && !i.mods.contains_key(title)
                }) {
                super::OLD_SABER_NAME
            } else {
                title
            };
            entries.insert(
                key,
                Row {
                    name: key,
                    pack: Some(pack),
                    revision: None,
                    local: false,
                },
            );
        }
    }
    if let Some(installation) = installation {
        for (name, revision) in &installation.mods {
            let local = revision.is_none();
            if (tab == Tab::Local) == local {
                entries
                    .entry(name.as_str())
                    .or_insert(Row {
                        name,
                        pack: None,
                        revision: None,
                        local,
                    })
                    .revision = revision.as_deref();
            } else if let Some(row) = entries.get_mut(name.as_str()) {
                row.local = true;
            }
        }
    }
    entries.into_values().collect()
}

// The name absorbs changes in window width. Store preferred widths separately
// so shrinking a window never loses the user's adjustments.
pub(super) struct Columns {
    size: f32,
    active: f32,
    actions: f32,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            size: 96.0,
            active: 78.0,
            actions: 190.0,
        }
    }
}

impl Columns {
    const MIN: [f32; 4] = [150.0, 84.0, 60.0, 160.0];

    fn widths(&self, total: f32, github: bool) -> [f32; 4] {
        let mut widths = Self::MIN;
        if !github {
            widths[1] = 0.0;
        }
        let mut spare = (total - widths.iter().sum::<f32>()).max(0.0);
        for (i, preferred) in [
            (3, self.actions),
            (2, self.active),
            (1, if github { self.size } else { 0.0 }),
        ] {
            let extra = (preferred - widths[i]).clamp(0.0, spare);
            widths[i] += extra;
            spare -= extra;
        }
        widths[0] += spare;
        widths
    }

    fn header(&mut self, ui: &mut Ui, github: bool, french: bool) -> [f32; 4] {
        let t = |text| tr(french, text);
        let width = ui.available_width() - ui.spacing().scroll.bar_width - 5.0;
        let widths = if width < 370.0 {
            [width - 160.0, 0.0, 0.0, 160.0]
        } else {
            self.widths(width, github && width >= 454.0)
        };
        let (_, rect) = ui.allocate_space(vec2(width, 26.0));
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().faint_bg_color);
        let titles = [
            t(("Mod name", "Nom du mod")),
            t(("Size", "Taille")),
            t(("Active", "Actif")),
            "Actions",
        ];
        for (i, title) in titles.into_iter().enumerate() {
            if widths[i] == 0.0 {
                continue;
            }
            let area = cell(rect, widths, i);
            ui.painter().text(
                if i == 0 {
                    area.left_center()
                } else {
                    area.center()
                },
                if i == 0 {
                    egui::Align2::LEFT_CENTER
                } else {
                    egui::Align2::CENTER_CENTER
                },
                title,
                egui::TextStyle::Button.resolve(ui.style()),
                ui.visuals().strong_text_color(),
            );
            if i == 0 || widths[2] == 0.0 {
                continue;
            }
            let x = area.left() - 6.0;
            let grip = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(10.0, 24.0));
            let drag = ui
                .interact(grip, ui.scope_id().with(("resize", i)), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                .on_hover_text(t((
                    "Drag to resize · Double-click to reset",
                    "Glisser pour redimensionner · Double-clic pour réinitialiser",
                )));
            let stroke = if drag.hovered() || drag.dragged() {
                ui.visuals().selection.stroke
            } else {
                ui.visuals().widgets.noninteractive.bg_stroke
            };
            ui.painter().vline(x, rect.shrink(4.0).y_range(), stroke);
            if drag.double_clicked() {
                *self = Self::default();
            } else if drag.dragged() {
                // Change only the two adjoining columns, even at their limits.
                let prev = if i == 2 && widths[1] == 0.0 { 0 } else { i - 1 };
                let delta = drag
                    .drag_delta()
                    .x
                    .clamp(Self::MIN[prev] - widths[prev], widths[i] - Self::MIN[i]);
                let mut w = widths;
                w[prev] += delta;
                w[i] -= delta;
                if widths[1] > 0.0 {
                    self.size = w[1];
                }
                self.active = w[2];
                self.actions = w[3];
            }
        }
        widths
    }
}

fn cell(row: Rect, widths: [f32; 4], i: usize) -> Rect {
    let left = row.left() + widths[..i].iter().sum::<f32>();
    Rect::from_min_size(egui::pos2(left, row.top()), vec2(widths[i], row.height()))
        .shrink2(vec2(6.0, 0.0))
}

fn status(ui: &mut Ui, area: Rect, active: bool, french: bool) {
    let text = tr(
        french,
        if active {
            ("Active in manager", "Actif dans le gestionnaire")
        } else {
            ("Inactive in manager", "Inactif dans le gestionnaire")
        },
    );
    let r = ui.allocate_rect(area, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    r.on_hover_text(text);
    let p = ui.painter();
    let c = area.center();
    if active {
        let color = if ui.visuals().dark_mode {
            egui::Color32::from_rgb(89, 205, 143)
        } else {
            egui::Color32::from_rgb(22, 126, 78)
        };
        p.circle_filled(c, 8.0, color);
        p.add(egui::Shape::line(
            vec![
                c + vec2(-4.0, 0.0),
                c + vec2(-1.0, 3.0),
                c + vec2(4.0, -3.0),
            ],
            Stroke::new(1.7_f32, ui.visuals().panel_fill),
        ));
    } else {
        p.circle_stroke(c, 6.5, Stroke::new(1.3_f32, ui.visuals().weak_text_color()));
    }
}

fn trash(ui: &mut Ui, area: Rect, french: bool, github: bool, active: bool) -> bool {
    let label = tr(
        french,
        match (github, active) {
            (true, true) => (
                "Uninstall and remove download…",
                "Désinstaller et retirer le téléchargement…",
            ),
            (true, false) => ("Remove download…", "Retirer le téléchargement…"),
            _ => ("Remove from list…", "Retirer de la liste…"),
        },
    );
    let button = ui.put(area, egui::Button::new("").frame_when_inactive(false));
    trash_icon(ui, button, label)
}

fn trash_icon(ui: &Ui, button: egui::Response, label: &str) -> bool {
    button.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let c = button.rect.center();
    let color = if button.hovered() {
        ui.visuals().error_fg_color
    } else {
        ui.visuals().text_color()
    };
    let stroke = Stroke::new(1.35_f32, color);
    for (a, b) in [
        ((-6., -4.), (6., -4.)),
        ((-2., -6.), (2., -6.)),
        ((-1.5, -1.), (-1.5, 4.)),
        ((1.5, -1.), (1.5, 4.)),
    ] {
        ui.painter()
            .line_segment([c + vec2(a.0, a.1), c + vec2(b.0, b.1)], stroke);
    }
    ui.painter().add(egui::Shape::line(
        vec![
            c + vec2(-5., -2.),
            c + vec2(-4., 6.),
            c + vec2(4., 6.),
            c + vec2(5., -2.),
        ],
        stroke,
    ));
    button.on_hover_text(label).clicked()
}

impl ModManagerApp {
    fn directory_list(&mut self, ui: &mut Ui, enabled: bool, action: &mut Option<MainAction>) {
        let t = |text| tr(self.french, text);
        let title = t(("Watched directories", "Répertoires suivis"));
        let count = self.watched.len();
        let label = format!("{title} ({count})");
        ui.horizontal(|ui| {
            let button = ui.add(
                egui::Button::new(egui::RichText::new(format!("     {label}")).strong())
                    .frame_when_inactive(false),
            );
            button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            let center = button.rect.left_center() + vec2(8., 0.);
            let points = if self.show_watched {
                [vec2(-4., -2.), vec2(0., 2.), vec2(4., -2.)]
            } else {
                [vec2(-2., -4.), vec2(2., 0.), vec2(-2., 4.)]
            };
            ui.painter().add(egui::Shape::line(
                points.map(|v| center + v).to_vec(),
                Stroke::new(1.5_f32, ui.visuals().text_color()),
            ));
            if button.clicked() {
                self.show_watched = !self.show_watched;
            }
        });
        if !self.show_watched {
            return;
        }
        if count == 0 {
            ui.weak(t(("No directories added.", "Aucun répertoire ajouté.")));
            return;
        }
        let height = (ui.available_height() * 0.25).clamp(24.0, 76.0);
        egui::ScrollArea::vertical()
            .id_salt("watched-directories")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (path, available) in &self.watched {
                    let text = path.display().to_string();
                    ui.horizontal(|ui| {
                        let button = egui::Button::new(t(("Copy", "Copier"))).small();
                        if ui
                            .add(button)
                            .on_hover_text(t(("Copy full path", "Copier le chemin complet")))
                            .clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                        }
                        let button = ui.add_enabled(
                            enabled,
                            egui::Button::new("")
                                .min_size(vec2(24., 20.))
                                .frame_when_inactive(false),
                        );
                        if trash_icon(
                            ui,
                            button,
                            t((
                                "Stop watching this directory…",
                                "Arrêter le suivi de ce répertoire…",
                            )),
                        ) {
                            *action = Some(MainAction::Unwatch(path.clone()));
                        }
                        if !available {
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                t(("Unavailable", "Inaccessible")),
                            );
                        }
                        ui.add(egui::Label::new(&text).truncate())
                            .on_hover_text(&text);
                    });
                }
            });
    }

    pub(super) fn mod_list(&mut self, ui: &mut Ui, enabled: bool) -> Option<MainAction> {
        let french = self.french;
        let t = |text| tr(french, text);
        let github = self.tab == Tab::Github;
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 25.0;
            if ui.selectable_label(github, "GitHub").clicked() {
                action = Some(MainAction::Switch(Tab::Github));
            }
            if ui
                .selectable_label(!github, t(("Local mods", "Mods locaux")))
                .clicked()
            {
                action = Some(MainAction::Switch(Tab::Local));
            }
            ui.separator();
            if github {
                if ui
                    .add_enabled(
                        self.request.is_none(),
                        egui::Button::new(t(("Refresh catalog", "Actualiser le catalogue"))),
                    )
                    .clicked()
                {
                    action = Some(MainAction::Catalog);
                }
                if self.request.is_some() {
                    ui.spinner();
                    ui.weak(t(("Loading…", "Chargement…")));
                }
            } else {
                ui.add_enabled_ui(enabled, |ui| {
                    if ui.button(t(("Add a mod…", "Ajouter un mod…"))).clicked() {
                        action = Some(MainAction::Add);
                    }
                    if ui
                        .button(t(("Add mod directory…", "Ajouter un répertoire de mods…")))
                        .on_hover_text(t((
                            "Watch this folder for new mods.",
                            "Détecter les nouveaux mods dans ce dossier.",
                        )))
                        .clicked()
                    {
                        action = Some(MainAction::Watch);
                    }
                    if ui
                        .button(t(("Refresh list", "Actualiser la liste")))
                        .on_hover_text(t((
                            "Check watched folders and review available updates.",
                            "Relire les dossiers suivis et examiner les mises à jour.",
                        )))
                        .clicked()
                    {
                        action = Some(MainAction::Refresh);
                    }
                    if ui.button(t(("Clean storage…", "Nettoyer le stockage…"))).clicked() {
                        action = Some(MainAction::Clean);
                    }
                });
            }
        });
        if !github && self.installation.is_some() {
            ui.separator();
            self.directory_list(ui, enabled, &mut action);
        }
        if github && let Some(error) = &self.catalog_error {
            let message = if error.contains("403") || error.contains("429") {
                t((
                    "GitHub access limited. Showing saved catalog. Refresh later.",
                    "Accès GitHub limité. Catalogue enregistré affiché. Réessayez plus tard.",
                ))
            } else {
                t((
                    "GitHub unavailable. Showing saved catalog. Refresh later.",
                    "GitHub indisponible. Catalogue enregistré affiché. Réessayez plus tard.",
                ))
            };
            ui.add(
                egui::Label::new(egui::RichText::new(message).color(ui.visuals().warn_fg_color))
                    .truncate(),
            )
            .on_hover_text(format!("{message}\n{error}"));
        }
        ui.add_space(4.0);
        let widths = self.columns.header(ui, github, french);
        let installation = self.installation.as_ref();
        let entries = rows(
            self.tab,
            installation,
            self.catalog.as_deref().unwrap_or_default(),
        );
        if entries.is_empty() && (!github || self.request.is_none()) {
            ui.weak(if github {
                t(("No GitHub mods available.", "Aucun mod GitHub disponible."))
            } else {
                t(("No local mods added.", "Aucun mod local ajouté."))
            });
        }
        let mut changed = false;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt(self.tab)
            .auto_shrink([false, false])
            .show_rows(ui, 33.0, entries.len(), |ui, range| {
                for index in range {
                    let row = &entries[index];
                    let name = row.name;
                    let managed = !github || row.revision.is_some();
                    let active = installation.is_some_and(|i| i.active.contains(name));
                    let (_, rect) = ui.allocate_space(vec2(widths.iter().sum(), 33.0));
                    let mut line =
                        ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect));
                    let ui = &mut line;
                    if self.details.as_ref().is_some_and(|d| d.name == name) {
                        ui.painter()
                            .rect_filled(rect, 4.0, ui.visuals().selection.bg_fill);
                    } else if index % 2 == 1 {
                        ui.painter()
                            .rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
                    }
                    let mut title = cell(rect, widths, 0);
                    if self.missing_sources.contains(name) {
                        let warning = title.with_min_x(title.right() - 64.0);
                        title.set_right(warning.left());
                        ui.put(
                            warning,
                            egui::Label::new(
                                egui::RichText::new(t(("Warning", "Attention")))
                                    .color(ui.visuals().warn_fg_color),
                            ),
                        )
                        .on_hover_text(t((
                            "Source missing. You can still uninstall this mod.",
                            "Source introuvable. Vous pouvez encore désinstaller ce mod.",
                        )));
                    }
                    let mut name_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(title)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    name_ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    if managed {
                        let mut checked = self.selected.contains(name);
                        let r = name_ui
                            .add_enabled(enabled, egui::Checkbox::without_text(&mut checked));
                        r.widget_info(|| {
                            WidgetInfo::selected(Role::CheckBox, enabled, checked, name)
                        });
                        if r.changed() {
                            changed = true;
                            if checked {
                                self.selected.insert(name.into());
                            } else {
                                self.selected.remove(name);
                            }
                        }
                        r.on_hover_text(t((
                            "Select for installation or removal",
                            "Sélectionner pour installer ou désinstaller",
                        )));
                    } else {
                        name_ui.add_space(
                            name_ui.spacing().icon_width + name_ui.spacing().item_spacing.x,
                        );
                    }
                    let title = if github {
                        super::catalog_title(name)
                    } else {
                        name
                    };
                    let link = name_ui
                        .add(egui::Label::new(title).truncate().sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(title);
                    link.widget_info(|| WidgetInfo::labeled(Role::Button, true, title));
                    if link.clicked() {
                        action = Some(MainAction::Details(name.to_owned()));
                    }
                    if widths[1] > 0.0
                        && let Some(pack) = row.pack
                    {
                        let size = if pack.size < 1048576 {
                            format!("{} KiB", pack.size.div_ceil(1024))
                        } else {
                            format!("{:.1} MiB", pack.size as f64 / 1048576.0)
                        };
                        ui.put(cell(rect, widths, 1), egui::Label::new(size));
                    }
                    if widths[2] > 0.0 {
                        status(ui, cell(rect, widths, 2), active, french);
                    }
                    let actions = cell(rect, widths, 3);
                    let bin = Rect::from_center_size(
                        actions.right_center() - vec2(14., 0.),
                        vec2(28., 25.),
                    );
                    let button = Rect::from_center_size(
                        egui::pos2((actions.left() + bin.left() - 5.) / 2., actions.center().y),
                        vec2(bin.left() - actions.left() - 5., 24.),
                    );
                    if !enabled {
                        ui.disable();
                    }
                    if !github {
                        if ui
                            .put(button, egui::Button::new(t(("Update…", "Mettre à jour…"))))
                            .clicked()
                        {
                            action = Some(MainAction::Update(name.into()));
                        }
                    } else if row.local {
                        if ui
                            .put(
                                button,
                                egui::Button::new(t(("View local", "Voir en local"))),
                            )
                            .on_hover_text(t((
                                "A local mod has the same name.",
                                "Un mod local porte le même nom.",
                            )))
                            .clicked()
                        {
                            action = Some(MainAction::Switch(Tab::Local));
                        }
                    } else if managed
                        && !active
                        && (self.catalog_error.is_some()
                            || row.pack.is_none_or(|p| row.revision == Some(&p.revision)))
                    {
                        if ui
                            .put(button, egui::Button::new(t(("Install", "Installer"))))
                            .on_hover_text(t((
                                "Install this download only.",
                                "Installer uniquement ce téléchargement.",
                            )))
                            .clicked()
                            && let Some(i) = installation
                        {
                            let mut next = i.active.clone();
                            next.insert(name.to_owned());
                            action = Some(MainAction::SetActive(next));
                        }
                    } else if managed && self.catalog_error.is_some() {
                        // A saved revision can be older than the installed one.
                        ui.put(button, egui::Label::new(t(("Installed", "Installé"))));
                    } else if let Some(pack) = row.pack {
                        if row.revision == Some(&pack.revision) {
                            ui.put(button, egui::Label::new(t(("Up to date", "À jour"))));
                        } else {
                            let text = if managed {
                                t(("Update…", "Mettre à jour…"))
                            } else {
                                t(("Download…", "Télécharger…"))
                            };
                            if ui
                                .put(button, egui::Button::new(text))
                                .on_hover_text(t(if active {
                                    (
                                        "Review the update before applying it.",
                                        "Vérifier la mise à jour avant de l’appliquer.",
                                    )
                                } else {
                                    (
                                        "Download without installing.",
                                        "Télécharger sans installer.",
                                    )
                                }))
                                .on_disabled_hover_text(t((
                                    "Choose a game folder first.",
                                    "Choisissez d’abord le dossier du jeu.",
                                )))
                                .clicked()
                            {
                                let mut download = pack.clone();
                                download.name = name.to_owned();
                                action = Some(MainAction::Download(download));
                            }
                        }
                    }
                    if managed && trash(ui, bin, french, github, active) {
                        action = Some(MainAction::Remove(name.into()));
                    }
                }
            });
        if changed
            && let (Some(manager), Some(i)) = (
                self.backend.as_ref().and_then(Backend::manager),
                installation,
            )
        {
            self.conflicts = manager.conflicts(&(&i.active | &self.selected));
        }
        action
    }
}
