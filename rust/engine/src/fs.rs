use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use unicode_casefold::UnicodeCaseFold;

pub(crate) fn invalid(english: impl Into<String>, french: impl Into<String>) -> Error {
    Error::Invalid(english.into(), french.into())
}

pub(crate) trait AtPath<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> AtPath<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.into(),
            source,
        })
    }
}

pub(crate) fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| {
        invalid(
            format!("Unsupported path encoding: {}", path.display()),
            format!("Encodage de chemin non pris en charge : {}", path.display()),
        )
    })
}

pub(crate) fn casefold(value: &str) -> String {
    value.case_fold().collect()
}

fn reserved(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        matches!(
            stem.strip_prefix(prefix),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    })
}

pub(crate) fn relative(name: &str) -> Result<String> {
    let normalized = name.replace('\\', "/");
    if normalized.split('/').any(|part| {
        part.is_empty()
            || part.ends_with([' ', '.'])
            || part.chars().any(|c| c < ' ' || ":*?\"<>|".contains(c))
            || reserved(part)
    }) {
        return Err(invalid(
            format!("Invalid path: {name}"),
            format!("Chemin invalide : {name}"),
        ));
    }
    Ok(normalized)
}

pub(crate) fn canonical(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize().at(path)?;
    #[cfg(windows)]
    {
        // Python Path.resolve drops a Win32 extended prefix when the ordinary
        // DOS/UNC path resolves to the same location.
        let value = text(&path)?;
        if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{unc}")));
        }
        if let Some(disk) = value.strip_prefix(r"\\?\")
            && disk.as_bytes().get(1) == Some(&b':')
        {
            return Ok(PathBuf::from(disk));
        }
    }
    Ok(path)
}

pub(crate) fn normcase(path: &Path) -> Result<String> {
    let value = text(path)?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{LCMAP_LOWERCASE, LCMapStringEx};

        let source: Vec<u16> = value.replace('/', "\\").encode_utf16().collect();
        let len = i32::try_from(source.len()).expect("Windows paths fit in i32");
        let mut dest = vec![0; source.len()];
        // The invariant locale name is a UTF-16 empty string. Both buffers
        // remain alive for the call and use explicit code-unit lengths.
        let written = unsafe {
            LCMapStringEx(
                [0].as_ptr(),
                LCMAP_LOWERCASE,
                source.as_ptr(),
                len,
                dest.as_mut_ptr(),
                len,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if written == 0 {
            return Err(io::Error::last_os_error()).at(path);
        }
        Ok(String::from_utf16_lossy(&dest[..written as usize]))
    }
    #[cfg(not(windows))]
    Ok(value.to_owned())
}

pub(crate) fn overlaps(left: &Path, right: &Path) -> Result<bool> {
    let left = PathBuf::from(normcase(left)?);
    let right = PathBuf::from(normcase(right)?);
    Ok(left.starts_with(&right) || right.starts_with(&left))
}

pub(crate) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

pub(crate) fn unsafe_path(path: &Path) -> Error {
    invalid(
        format!("Linked or non-regular path: {}", path.display()),
        format!("Chemin lié ou non régulier : {}", path.display()),
    )
}

/// Check each existing component, including junctions and DOS aliases.
/// A nonexistent suffix is allowed; its parent has already been checked.
pub(crate) fn path_at(root: &Path, name: &str, directory: bool) -> Result<PathBuf> {
    let rel = relative(name)?;
    let root_meta = fs::symlink_metadata(root).at(root)?;
    if is_link(&root_meta) || !root_meta.is_dir() {
        return Err(unsafe_path(root));
    }
    let mut path = root.to_path_buf();
    let mut parts = rel.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                path.extend(parts);
                break;
            }
            Err(error) => return Err(error).at(&path),
        };
        let expected_dir = directory || parts.peek().is_some();
        if is_link(&meta)
            || !(if expected_dir {
                meta.is_dir()
            } else {
                meta.is_file()
            })
        {
            return Err(unsafe_path(&path));
        }
        if normcase(&canonical(&path)?)? != normcase(&path)? {
            return Err(unsafe_path(&path));
        }
    }
    Ok(path)
}

pub(crate) fn json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    json_limit(path, 256 * 1024 * 1024)
}

pub(crate) fn json_limit<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<Option<T>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).at(path),
    };
    let bytes = bounded(file, path, limit)?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|source| Error::Json {
            path: path.into(),
            source,
        })
}

pub(crate) fn bounded(file: File, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if file.metadata().at(path)?.len() <= limit {
        file.take(limit + 1).read_to_end(&mut bytes).at(path)?;
        if bytes.len() as u64 <= limit { return Ok(bytes); }
    }
    Err(invalid(format!("File too large: {}", path.display()), format!("Fichier trop volumineux : {}", path.display())))
}

#[cfg(windows)]
pub(crate) fn space(dir: &Path, bytes: u64) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: NUL-terminated path and a writable u64; other outputs are optional.
    if unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
        wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()
    ) } == 0 {
        return Err(io::Error::last_os_error()).at(dir);
    }
    if free < bytes.saturating_add(64 * 1024 * 1024) {
        return Err(invalid(format!("Insufficient free space: {}", dir.display()),
                           format!("Espace disque insuffisant : {}", dir.display())));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn space(_: &Path, _: u64) -> Result<()> { Ok(()) }

pub(crate) fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| Error::Json {
        path: path.into(),
        source,
    })?;
    if bytes.len() > 256 * 1024 * 1024 {
        return Err(invalid("Profile file too large.", "Fichier de profil trop volumineux."));
    }
    let mut file = stage(path)?;
    file.write_all(&bytes).at(path)?;
    persist(file, path)
}

pub(crate) fn stage(path: &Path) -> Result<NamedTempFile> {
    let parent = path.parent().expect("destination has a parent");
    fs::create_dir_all(parent).at(parent)?;
    #[cfg(windows)]
    return NamedTempFile::new_in(verbatim(parent)?).at(parent);
    #[cfg(not(windows))]
    NamedTempFile::new_in(parent).at(parent)
}

pub(crate) fn persist(file: NamedTempFile, path: &Path) -> Result<()> {
    file.as_file().sync_all().at(path)?;
    #[cfg(windows)]
    let destination = verbatim(path)?;
    #[cfg(not(windows))]
    let destination = path;
    file.persist(destination)
        .map_err(|error| error.error)
        .at(path)?;
    Ok(())
}

#[cfg(windows)]
fn verbatim(path: &Path) -> Result<PathBuf> {
    // tempfile calls MoveFileExW directly. Add the extended prefix only at
    // that filesystem boundary, leaving saved paths compatible with Python.
    let value = text(path)?;
    if value.starts_with(r"\\?\") || !path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let extended = if let Some(network) = value.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{network}")
    } else {
        format!(r"\\?\{value}")
    };
    Ok(PathBuf::from(extended))
}

pub(crate) fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result.at(path),
    }
}

pub(crate) fn digest(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub(crate) fn hash_copy(mut reader: impl Read, mut writer: impl Write) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let bytes = &buffer[..read];
        hasher.update(bytes);
        writer.write_all(bytes)?;
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn current(path: &Path) -> Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).at(path),
    };
    hash_copy(file, io::sink()).at(path).map(Some)
}
