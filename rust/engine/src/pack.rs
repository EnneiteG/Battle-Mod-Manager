use crate::catalog::{ModSpec, Patch, duplicate};
use crate::fs::{self, AtPath, casefold, invalid, relative, text};
use crate::{Error, Manager, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions, create_dir_all, read_dir, symlink_metadata};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::{CompressionMethod, ZipArchive};

const MANIFEST: &str = "powerbattle-patch.json";
const MAX_ENTRIES: usize = 50_000;
const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 8 * 1024 * 1024;
const MAX_LZMA_DICTIONARY_BYTES: u32 = 128 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Preview {
    pub name: String,
    pub spec: ModSpec,
    /// Inferred/selected prefix, including a slash when nonempty.
    pub prefix: String,
    pub entries: Vec<PreviewEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewEntry {
    pub path: String,
    pub kind: PreviewKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Add,
    Replace,
    Patch,
}

#[derive(Deserialize)]
struct Manifest {
    format: u32,
    targets: BTreeMap<String, Patch>,
}

impl Manager {
    /// Read a folder or archive and stage its content-addressed objects.
    /// Neither the catalogue nor the game files are changed by an overview.
    pub fn preview(&self, source: impl AsRef<Path>, destination: Option<&str>) -> Result<Preview> {
        self.preview_import(source.as_ref(), destination, None)
    }

    pub(crate) fn preview_import(&self, source: &Path, destination: Option<&str>, previous: Option<&ModSpec>) -> Result<Preview> {
        let source = fs::canonical(source)?;
        self.check_separate(&source)?;
        let meta = symlink_metadata(&source).at(&source)?;
        if fs::is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            return Err(fs::unsafe_path(&source));
        }
        let mut preview = if meta.is_dir() {
            self.preview_folder(&source, basename(&source)?, destination, previous)?
        } else {
            let name = source
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| fs::unsafe_path(&source))?;
            let tmp = tempfile::tempdir().at(&source)?;
            let folder = fs::canonical(tmp.path())?.join(relative(name)?);
            create_dir_all(&folder).at(&folder)?;
            extract_zip(&source, &folder)?;
            let payload = unwrap_zip(&folder, name)?;
            self.preview_folder(&payload, name, destination, previous)?
        };
        preview.spec.import_source = Some(text(&source)?.to_owned());
        preview.spec.import_destination = Some(preview.prefix.trim_end_matches('/').to_owned());
        Ok(preview)
    }

    fn preview_folder(
        &self,
        folder: &Path,
        name: &str,
        destination: Option<&str>,
        previous: Option<&ModSpec>,
    ) -> Result<Preview> {
        let manifest_path = fs::path_at(folder, MANIFEST, false)?;
        let manifest = fs::json_limit::<Manifest>(&manifest_path, MAX_MANIFEST)?;
        if manifest
            .as_ref()
            .is_some_and(|manifest| manifest.format != 1)
        {
            return Err(invalid("Unknown patch format.", "Format de patch inconnu."));
        }
        let files = fs::path_at(folder, "files", true)
            .ok()
            .filter(|path| path.is_dir());
        let payload = files.as_deref().unwrap_or(folder);
        let (mut paths, total) = pack_files(payload, &manifest_path)?;
        fs::space(self.profile.home(), total)?;
        // Documentation belongs to the pack, never to the game. Keep files/
        // and nested resource paths literal even when they contain a README.
        if files.is_none() {
            paths.retain(|p| {
                let rel = p.strip_prefix(folder).unwrap();
                !rel.as_os_str().eq_ignore_ascii_case("README.md")
                    && !rel.as_os_str().eq_ignore_ascii_case("README.fr.md")
                    && !first_part(rel).eq_ignore_ascii_case("previews")
            });
        }
        let (payload, inferred, paths) = if files.is_none() && manifest.is_none() {
            infer_payload(self.root(), folder, paths)?
        } else {
            (payload.to_owned(), Some(String::new()), paths)
        };
        // Older profiles only stored final targets. Recover their destination
        // from matching payload paths, including manually remapped imports.
        let mut prefixes = BTreeSet::new();
        if destination.is_none() && let Some(previous) = previous {
            let targets: BTreeSet<_> = previous.targets().collect();
            let suffixes = paths.iter().map(|p| text(p.strip_prefix(&payload).unwrap()))
                .chain(manifest.iter().flat_map(|m| m.targets.keys().map(|s| Ok(s.as_str()))));
            for suffix in suffixes {
                let suffix = relative(suffix?)?.to_lowercase();
                if targets.contains(suffix.as_str()) {
                    prefixes.insert(String::new());
                } else {
                    let tail = format!("/{suffix}");
                    prefixes.extend(targets.iter().filter_map(|p| p.strip_suffix(&tail).map(str::to_owned)));
                }
            }
            if prefixes.len() > 1 {
                return Err(Error::AmbiguousDestination);
            }
        }
        let prefix = match destination.or_else(|| prefixes.first().map(String::as_str)) {
            Some("") => String::new(),
            Some(destination) => {
                let relative = relative(destination)?;
                fs::path_at(self.root(), &relative, true)?;
                format!("{relative}/")
            }
            None => inferred.ok_or(Error::AmbiguousDestination)?,
        };
        let mut spec = ModSpec::default();
        let mut kinds = BTreeMap::new();
        let mut remaining = total;
        for path in paths {
            let suffix = path
                .strip_prefix(&payload)
                .expect("files belong to the payload");
            let rel = relative(&format!("{prefix}{}", text(suffix)?))?.to_lowercase();
            let target = fs::path_at(self.root(), &rel, false)?;
            let kind = if target.is_file() {
                PreviewKind::Replace
            } else {
                PreviewKind::Add
            };
            if kinds.insert(rel.clone(), kind).is_some() {
                return Err(duplicate(&rel));
            }
            spec.files.insert(rel, self.store_limited(&path, &mut remaining)?);
        }
        if let Some(manifest) = manifest {
            for (path, patch) in manifest.targets {
                let rel = relative(&format!("{prefix}{}", relative(&path)?))?.to_lowercase();
                fs::path_at(self.root(), &rel, false)?;
                if kinds.insert(rel.clone(), PreviewKind::Patch).is_some() {
                    return Err(duplicate(&rel));
                }
                spec.patches.insert(rel, patch);
            }
        }
        if kinds.is_empty() {
            return Err(invalid("The mod folder is empty.", "Dossier de mod vide."));
        }
        spec.validate()?;
        let entries = kinds
            .into_iter()
            .map(|(path, kind)| PreviewEntry { path, kind })
            .collect();
        Ok(Preview {
            name: name.into(),
            spec,
            prefix,
            entries,
        })
    }
}

fn basename(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| fs::unsafe_path(path))
}

fn pack_files(payload: &Path, manifest: &Path) -> Result<(Vec<PathBuf>, u64)> {
    let manifest = fs::normcase(manifest)?;
    let mut paths = Vec::new();
    let mut total = 0u64;
    for (index, entry) in WalkDir::new(payload).min_depth(1).into_iter().enumerate() {
        if index >= MAX_ENTRIES { return Err(pack_limit()); }
        let entry = entry.map_err(|error| {
            let path = error.path().unwrap_or(payload).to_path_buf();
            Error::Io {
                path,
                source: error.into(),
            }
        })?;
        let meta = symlink_metadata(entry.path()).at(entry.path())?;
        if fs::is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
            return Err(fs::unsafe_path(entry.path()));
        }
        if meta.is_file() && fs::normcase(entry.path())? != manifest {
            total = total.saturating_add(meta.len());
            if total > MAX_BYTES { return Err(pack_limit()); }
            paths.push(entry.into_path());
        }
    }
    paths.sort();
    Ok((paths, total))
}

fn infer_payload(
    root: &Path,
    folder: &Path,
    paths: Vec<PathBuf>,
) -> Result<(PathBuf, Option<String>, Vec<PathBuf>)> {
    let assets: Vec<_> = paths
        .iter()
        .filter(|path| {
            !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "txt" | "pdf" | "md" | "nfo"
                    )
                })
        })
        .cloned()
        .collect();
    let res = root.join("res");
    if assets.is_empty() || !res.is_dir() {
        return Ok((folder.into(), Some(String::new()), paths));
    }
    let mut base = folder.to_owned();
    let mut relative_paths = payload_suffixes(&base, &assets);
    while relative_paths.iter().all(|rel| {
        rel.components().count() > 1
            && casefold(&first_part(rel).to_string_lossy())
                == casefold(&base.file_name().unwrap_or_default().to_string_lossy())
    }) {
        base.push(first_part(relative_paths[0]));
        relative_paths = payload_suffixes(&base, &assets);
    }
    if relative_paths.iter().any(|rel| {
        let first = first_part(rel);
        rel.components().count() == 1
            || first.eq_ignore_ascii_case("res")
            || root.join(first).exists()
    }) {
        return Ok(if base != folder {
            (base, Some(String::new()), assets)
        } else {
            (folder.into(), Some(String::new()), paths)
        });
    }
    let mut candidates = BTreeSet::new();
    let first = casefold(&first_part(relative_paths[0]).to_string_lossy());
    for entry in WalkDir::new(&res).into_iter().filter_entry(|entry| {
        !entry.path_is_symlink()
            && symlink_metadata(entry.path()).is_ok_and(|meta| !fs::is_link(&meta))
    }) {
        let entry = entry.map_err(|error| Error::Io {
            path: error.path().unwrap_or(&res).into(),
            source: error.into(),
        })?;
        if !entry.file_type().is_dir() || casefold(&entry.file_name().to_string_lossy()) != first {
            continue;
        }
        let prefix = entry.path().parent().expect("res is inside the game");
        if relative_paths
            .iter()
            .all(|path| prefix.join(path).is_file())
        {
            candidates.insert(
                prefix
                    .strip_prefix(root)
                    .expect("prefix is inside the game")
                    .to_owned(),
            );
        }
    }
    if candidates.len() == 1 {
        let candidate = candidates.first().expect("single candidate");
        return Ok((
            base,
            Some(format!("{}/", text(candidate)?.replace('\\', "/"))),
            assets,
        ));
    }
    if !candidates.is_empty()
        || base != folder
        || relative_paths.iter().any(|rel| {
            let first = first_part(rel);
            res.join(first).is_dir() || res.join("MODEL").join(first).is_dir()
        })
    {
        return Ok((base, None, assets));
    }
    Ok((folder.into(), Some(String::new()), paths))
}

fn payload_suffixes<'a>(base: &Path, paths: &'a [PathBuf]) -> Vec<&'a Path> {
    paths
        .iter()
        .map(|path| path.strip_prefix(base).expect("nested payload"))
        .collect()
}

fn first_part(path: &Path) -> &std::ffi::OsStr {
    path.components().next().expect("nonempty path").as_os_str()
}

fn unwrap_zip(folder: &Path, name: &str) -> Result<PathBuf> {
    let mut entries = read_dir(folder).at(folder)?;
    let Some(child) = entries.next().transpose().at(folder)? else {
        return Ok(folder.into());
    };
    if entries.next().transpose().at(folder)?.is_some() || !child.file_type().at(folder)?.is_dir() {
        return Ok(folder.into());
    }
    let wrapper = casefold(&child.file_name().to_string_lossy());
    let path = child.path();
    if !matches!(wrapper.as_str(), "res" | "files")
        && (wrapper == casefold(name)
            || ["res", "files", MANIFEST]
                .iter()
                .any(|name| path.join(name).exists()))
    {
        return Ok(path);
    }
    Ok(folder.into())
}

fn zip_error(path: &Path, error: impl std::fmt::Display) -> Error {
    invalid(
        format!("Invalid ZIP ({}): {error}", path.display()),
        format!("ZIP invalide ({}) : {error}", path.display()),
    )
}

fn pack_limit() -> Error {
    invalid("Mod exceeds import limits (1 GiB, 50,000 entries).", "Limites d’import dépassées (1 Gio, 50 000 entrées).")
}

/// Validate the actual directory before building a ZIP index, even when
/// reopening a local archive just to display documentation.
pub fn checked_archive(source: &Path) -> Result<(File, usize, u64)> {
    let file = File::open(source).at(source)?;
    if file.metadata().at(source)?.len() > MAX_BYTES + 64 * 1024 * 1024 {
        return Err(pack_limit());
    }
    let mut buffer = vec![0; rawzip::RECOMMENDED_BUFFER_SIZE];
    let directory = rawzip::ZipArchive::from_file(file.try_clone().at(source)?, &mut buffer)
        .map_err(|error| zip_error(source, error))?;
    // zip's index deduplicates exact names. Count the true directory entries
    // before allocating its index so identical names cannot hide past limits.
    let mut entries = directory.entries(&mut buffer);
    let mut count = 0;
    let mut total = 0_u64;
    while let Some(entry) = entries
        .next_entry()
        .map_err(|error| zip_error(source, error))?
    {
        count += 1;
        total = total
            .checked_add(entry.uncompressed_size_hint())
            .ok_or_else(pack_limit)?;
        if count > MAX_ENTRIES || total > MAX_BYTES {
            return Err(pack_limit());
        }
    }
    Ok((file, count, total))
}

fn extract_zip(source: &Path, folder: &Path) -> Result<()> {
    let (file, count, total) = checked_archive(source)?;
    fs::space(folder, total)?;
    let mut archive =
        ZipArchive::new(BufReader::new(file)).map_err(|error| zip_error(source, error))?;
    if archive.len() != count
        || archive
            .has_overlapping_files()
            .map_err(|error| zip_error(source, error))?
    {
        return Err(invalid(
            "Duplicate or overlapping entries in the ZIP archive.",
            "Entrées dupliquées ou superposées dans le ZIP.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut expanded = 0;
    for index in 0..archive.len() {
        let mut raw = archive
            .by_index_raw(index)
            .map_err(|error| zip_error(source, error))?;
        let size = raw.size();
        expanded = u64::checked_add(expanded, size).ok_or_else(pack_limit)?;
        if expanded > total {
            return Err(pack_limit());
        }
        // Windows PowerShell Compress-Archive can use backslashes even for
        // explicit directory entries in a wrapped mod.
        let name = raw.name().map_err(|error| zip_error(source, error))?;
        let rel = relative(name.trim_end_matches(['/', '\\']))?;
        if !seen.insert(casefold(&rel)) || raw.is_symlink() || raw.name_raw().contains(&0) {
            return Err(invalid(
                format!("Linked or duplicate ZIP path: {rel}"),
                format!("Lien ou chemin dupliqué dans le ZIP : {rel}"),
            ));
        }
        let directory = name.ends_with(['/', '\\']);
        let path = fs::path_at(folder, &rel, directory)?;
        if directory {
            create_dir_all(&path).at(&path)?;
            continue;
        }
        if raw.compression() == CompressionMethod::LZMA {
            let mut props = [0; 9];
            raw.read_exact(&mut props).at(source)?;
            if u32::from_le_bytes([props[5], props[6], props[7], props[8]])
                > MAX_LZMA_DICTIONARY_BYTES
            {
                return Err(invalid("LZMA dictionary too large.", "Dictionnaire LZMA trop volumineux."));
            }
        }
        drop(raw);
        let entry = archive
            .by_index(index)
            .map_err(|error| zip_error(source, error))?;
        let parent = path.parent().expect("file inside extraction folder");
        create_dir_all(parent).at(parent)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .at(&path)?;
        if io::copy(&mut entry.take(size + 1), &mut output).at(&path)? != size {
            return Err(zip_error(
                source,
                "uncompressed size differs / taille décompressée incorrecte",
            ));
        }
    }
    Ok(())
}
