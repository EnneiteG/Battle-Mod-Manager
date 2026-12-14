use super::{Pack, tr};
use eframe::egui::{self, ColorImage, TextureHandle};
use std::{
    fs::File,
    io::{Cursor, Read, Seek},
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};
use zip::ZipArchive;

const README_LIMIT: u64 = 128 * 1024;
const IMAGE_LIMIT: u64 = 4 * 1024 * 1024;
const BUNDLE: &[u8] = include_bytes!("../../assets/catalog-docs.zip");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_readmes_have_decodable_images_and_no_external_paths() {
        let archive = ZipArchive::new(Cursor::new(BUNDLE)).unwrap();
        let mut count = 0;
        for key in archive
            .file_names()
            .map(Result::unwrap)
            .filter(|key| key.ends_with("/README.md"))
        {
            let name = key.strip_suffix("/README.md").unwrap();
            for path in ["README.md", "README.fr.md"] {
                let bytes = Source::Github(None).read(name, path, README_LIMIT).unwrap();
                let text = String::from_utf8(bytes).unwrap();
                assert!(text.starts_with("# "));
                for line in text.lines().filter(|l| l.starts_with("![")) {
                    let (_, path) = image_ref(line).unwrap();
                    let data = Source::Github(None).read(name, path, IMAGE_LIMIT).unwrap();
                    assert!(decode(data).is_some(), "{name}/{path}");
                }
            }
            count += 1;
        }
        assert!(count >= 10);
        for path in [
            "../outside.png",
            "previews/../outside.png",
            "previews/..\\outside.jpg",
            "https://example.org/a.png",
        ] {
            assert!(image_ref(&format!("![test]({path})")).is_none());
        }
    }
}

#[derive(Clone)]
pub(super) enum Source {
    Github(Option<Pack>),
    Local(Option<PathBuf>),
}

fn bounded(reader: impl Read, limit: u64) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    reader.take(limit + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= limit).then_some(data)
}

fn archived(
    reader: impl Read + Seek,
    prefix: Option<&str>,
    path: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(reader).ok()?;
    let index = if let Some(name) = prefix {
        zip.index_for_name(&format!("{name}/{path}"))?
    } else {
        // A ZIP may wrap the entire mod in one top-level directory.
        let first = zip.file_names().next()?.ok()?.replace('\\', "/");
        let wrapper = first.split_once('/').map(|(dir, _)| format!("{dir}/"));
        let expected = match wrapper {
            Some(dir)
                if zip
                    .file_names()
                    .all(|n| n.is_ok_and(|n| n.replace('\\', "/").starts_with(&dir))) =>
            {
                format!("{dir}{path}")
            }
            _ => path.to_owned(),
        };
        zip.file_names()
            .position(|n| n.is_ok_and(|n| n.replace('\\', "/").eq_ignore_ascii_case(&expected)))?
    };
    let mut raw = zip.by_index_raw(index).ok()?;
    if raw.size() > limit || raw.is_symlink() {
        return None;
    }
    if raw.compression() == zip::CompressionMethod::LZMA {
        let mut props = [0; 9];
        raw.read_exact(&mut props).ok()?;
        if u32::from_le_bytes(props[5..].try_into().ok()?) > 128 * 1024 * 1024 {
            return None;
        }
    }
    drop(raw);
    let file = zip.by_index(index).ok()?;
    bounded(file, limit)
}

impl Source {
    fn read(&self, name: &str, path: &str, limit: u64) -> Option<Vec<u8>> {
        match self {
            Self::Github(pack) => pack
                .as_ref()
                .and_then(|p| p.document(path, limit).ok().flatten())
                .or_else(|| {
                    archived(
                        Cursor::new(BUNDLE),
                        Some(super::catalog_title(name)),
                        path,
                        limit,
                    )
                }),
            Self::Local(Some(root)) if root.is_dir() => {
                let file = root.join(path).canonicalize().ok()?;
                if !file.starts_with(root.canonicalize().ok()?) || !file.is_file() {
                    return None;
                }
                bounded(File::open(file).ok()?, limit)
            }
            Self::Local(Some(zip)) => {
                let (file, _, _) = powerbattle_engine::checked_archive(zip).ok()?;
                archived(file, None, path, limit)
            }
            Self::Local(None) => None,
        }
    }
}

fn image_ref(line: &str) -> Option<(&str, &str)> {
    let (caption, path) = line
        .strip_prefix("![")?
        .strip_suffix(')')?
        .split_once("](")?;
    let file = path.strip_prefix("previews/")?;
    let (_, ext) = file.rsplit_once('.')?;
    if file.starts_with('.')
        || file.contains(['/', '\\', ':', '\0'])
        || !matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png")
    {
        return None;
    }
    Some((caption, path))
}

fn decode(bytes: Vec<u8>) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > 1280 {
        image.thumbnail(1280, 1280)
    } else {
        image
    };
    Some(ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        &image.to_rgba8(),
    ))
}

enum Content {
    Text(String),
    Picture(String, Option<ColorImage>),
    Missing,
}

pub(super) struct Panel {
    pub name: String,
    source: Source,
    french: bool,
    rx: Receiver<Content>,
    text: Option<String>,
    pictures: Vec<(String, Option<TextureHandle>)>,
    zoom: Option<usize>,
}

impl Panel {
    pub fn open(ctx: &egui::Context, name: String, source: Source, french: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let panel = Self {
            name: name.clone(),
            source: source.clone(),
            french,
            rx,
            text: None,
            pictures: Vec::new(),
            zoom: None,
        };
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let send = |item| {
                let ok = tx.send(item).is_ok();
                ctx.request_repaint();
                ok
            };
            let paths = if french {
                ["README.fr.md", "README.md"]
            } else {
                ["README.md", "README.fr.md"]
            };
            let Some(text) = paths.iter().find_map(|p| {
                String::from_utf8(source.read(&name, p, README_LIMIT)?)
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            }) else {
                send(Content::Missing);
                return;
            };
            if !send(Content::Text(text.clone())) {
                return;
            }
            for (caption, path) in text
                .lines()
                .filter_map(|line| image_ref(line.trim()))
                .take(4)
            {
                let image = source.read(&name, path, IMAGE_LIMIT).and_then(decode);
                if !send(Content::Picture(caption.into(), image)) {
                    break;
                }
            }
        });
        panel
    }

    pub fn show(&mut self, root: &mut egui::Ui, french: bool) -> bool {
        let ctx = &root.ctx().clone();
        let t = |s| tr(french, s);
        if self.french != french {
            *self = Self::open(ctx, self.name.clone(), self.source.clone(), french);
        }
        for item in self.rx.try_iter() {
            match item {
                Content::Missing => {
                    self.text = Some(
                        t((
                            "No README available for this mod.",
                            "Aucun README disponible pour ce mod.",
                        ))
                        .into(),
                    )
                }
                Content::Text(text) => self.text = Some(text),
                Content::Picture(caption, image) => self.pictures.push((
                    caption,
                    image.map(|pixels| {
                        ctx.load_texture("mod-preview", pixels, egui::TextureOptions::LINEAR)
                    }),
                )),
            }
        }
        let mut close = false;
        let max = (ctx.content_rect().width() - 320.0).clamp(235., 580.);
        egui::Panel::right("mod-details")
            .size_range(235.0..=max)
            .default_size(310.0_f32.min(max))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(t(("Mod details", "Fiche du mod")));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button(t(("Close details", "Fermer la fiche"))).clicked();
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt((&self.name, french))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let Some(text) = &self.text else {
                            ui.spinner();
                            return;
                        };
                        if !text.trim_start().starts_with("# ") {
                            ui.heading(&self.name);
                        }
                        let mut index = 0;
                        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
                            if line.is_empty() {
                                ui.add_space(5.);
                            } else if let Some(title) = line.strip_prefix("# ") {
                                ui.heading(title);
                            } else if let Some(title) = line.strip_prefix("## ") {
                                ui.strong(title);
                            } else if let Some(point) = line.strip_prefix("- ") {
                                ui.label(format!("•  {point}"));
                            } else if let Some((alt, _)) = image_ref(line) {
                                if index >= 4 {
                                    continue;
                                }
                                match self.pictures.get(index) {
                                    Some((_, Some(texture))) => {
                                        let preview = ui
                                            .add(
                                                egui::Image::new(texture)
                                                    .fit_to_exact_size(
                                                        texture.resolution_vec2()
                                                            * (ui.available_width()
                                                                / texture.resolution_vec2().x)
                                                                .min(1.),
                                                    )
                                                    .corner_radius(5.)
                                                    .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::ZoomIn);
                                        preview.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::Role::Button,
                                                true,
                                                format!("{} : {alt}", t(("Enlarge", "Agrandir"))),
                                            )
                                        });
                                        if preview.clicked() {
                                            self.zoom = Some(index);
                                        }
                                        ui.small(alt);
                                    }
                                    Some(_) => {
                                        ui.weak(format!(
                                            "{alt} — {}",
                                            t(("Image unavailable", "Image indisponible"))
                                        ));
                                    }
                                    None => {
                                        ui.spinner();
                                    }
                                }
                                index += 1;
                            } else {
                                ui.label(line);
                            }
                        }
                    });
            });
        if let Some(index) = self.zoom
            && let (caption, Some(texture)) = &self.pictures[index]
        {
            let modal = egui::Modal::new(egui::Id::unique("preview-zoom")).show(ctx, |ui| {
                let size = texture.resolution_vec2();
                let space = ctx.content_rect().size() - egui::vec2(60., 100.);
                let scale = (space.x / size.x).min(space.y / size.y).min(1.);
                if ui
                    .add(
                        egui::Image::new(texture)
                            .fit_to_exact_size(size * scale)
                            .sense(egui::Sense::click()),
                    )
                    .on_hover_cursor(egui::CursorIcon::ZoomOut)
                    .clicked()
                {
                    self.zoom = None;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t(("Close preview", "Fermer l’aperçu"))).clicked() {
                        self.zoom = None;
                    }
                    ui.label(caption);
                });
            });
            if modal.should_close() {
                self.zoom = None;
            }
        }
        close
    }
}
