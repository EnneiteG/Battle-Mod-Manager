use std::{
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

use eframe::egui;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES: &str = "https://github.com/EnneiteG/Battle-Mod-Manager/releases/latest";
const API: &str = "https://api.github.com/repos/EnneiteG/Battle-Mod-Manager/releases/latest";
const DOWNLOADS: &str = "https://github.com/EnneiteG/Battle-Mod-Manager/releases/download";
const ASSET: &str = "Battle-Mod-Manager.exe";
const MAX_SIZE: u64 = 128 * 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
pub struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

pub struct Available {
    pub version: Version,
    pub asset: Option<Asset>,
}

fn newer(release: Release, current: &Version) -> Result<Option<Available>> {
    let tag = release.tag_name;
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(&tag))?;
    if release.draft
        || release.prerelease
        || !version.pre.is_empty()
        || !version.cmp_precedence(current).is_gt()
    {
        return Ok(None);
    }
    let asset = release.assets.into_iter().find(|a| {
        a.name == ASSET
            && (1..=MAX_SIZE).contains(&a.size)
            && a.browser_download_url == format!("{DOWNLOADS}/{tag}/{ASSET}")
            && a.digest
                .as_deref()
                .and_then(|d| d.strip_prefix("sha256:"))
                .is_some_and(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    Ok(Some(Available { version, asset }))
}

fn system_command(relative: &str) -> Result<Command> {
    let windows = env::var_os("SystemRoot").ok_or("SystemRoot unavailable")?;
    let mut command = Command::new(PathBuf::from(windows).join("System32").join(relative));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command.stdin(Stdio::null());
    Ok(command)
}

// Use Windows' HTTPS client and certificate store; no extra DLLs to distribute.
fn fetch(url: &str, max_bytes: u64, seconds: u32, file: Option<&Path>) -> Result<Vec<u8>> {
    https_get(url, max_bytes, seconds, file, None, "")
}

pub(crate) fn https_get(
    url: &str,
    max_bytes: u64,
    seconds: u32,
    file: Option<&Path>,
    accept: Option<&str>,
    token: &str,
) -> Result<Vec<u8>> {
    let mut curl = system_command("curl.exe")?;
    curl.args([
        "--disable",
        "--globoff",
        "--fail",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "8",
        "--max-time",
        &seconds.to_string(),
        "--max-filesize",
        &max_bytes.to_string(),
        "--user-agent",
        concat!("Battle-Mod-Manager/", env!("CARGO_PKG_VERSION")),
    ]);
    if let Some(accept) = accept {
        curl.arg("--header").arg(format!("Accept: {accept}"));
    }
    if token.is_empty() {
        curl.arg("--location");
    } else {
        // Never put credentials in the process command line, or forward them on redirects.
        if !url.starts_with("https://api.github.com/repos/EnneiteG/Jedi-Power-Battles-Mods/")
            || token.len() > 512
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("Invalid GitHub credential / Identifiant GitHub invalide".into());
        }
        curl.args(["--header", "@-"]).stdin(Stdio::piped());
    }
    if let Some(path) = file {
        curl.arg("--output").arg(path);
    }
    let mut child = curl
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "Authorization: Bearer {token}")?;
    }
    let result = child.wait_with_output()?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr)
            .trim()
            .to_owned()
            .into());
    }
    Ok(result.stdout)
}

pub struct Check(Receiver<std::result::Result<Option<Available>, String>>);

impl Check {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let check = || -> Result<_> {
                let bytes = fetch(API, 1024 * 1024, 15, None)?;
                newer(serde_json::from_slice(&bytes)?, &Version::parse(VERSION)?)
            };
            let _ = tx.send(check().map_err(|e| e.to_string()));
            ctx.request_repaint();
        });
        Self(rx)
    }

    pub fn take(&self) -> Option<std::result::Result<Option<Available>, String>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err("Update check interrupted".into())),
        }
    }
}

fn verify(path: &Path, asset: &Asset) -> Result<()> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() != asset.size {
        return Err("File size mismatch / Taille du fichier incorrecte".into());
    }
    let mut sha = Sha256::new();
    io::copy(&mut file, &mut sha)?;
    let actual = format!("sha256:{:x}", sha.finalize());
    if !asset
        .digest
        .as_ref()
        .is_some_and(|d| d.eq_ignore_ascii_case(&actual))
    {
        return Err("SHA-256 mismatch / Empreinte SHA-256 incorrecte".into());
    }
    Ok(())
}

pub fn prepare_restart(asset: &Asset, french: bool) -> Result<()> {
    let exe = env::current_exe()?;
    // Keep staging, backup and destination on the same volume for File.Replace.
    let stage = tempfile::Builder::new()
        .prefix(".battle-update-")
        .tempdir_in(exe.parent().ok_or("Missing executable directory")?)?;
    let download = stage.path().join(ASSET);
    fetch(
        &asset.browser_download_url,
        asset.size,
        180,
        Some(&download),
    )?;
    verify(&download, asset)?;
    let mut helper = system_command("WindowsPowerShell/v1.0/powershell.exe")?;
    helper
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("restart.ps1"),
        ])
        .env("BMM_PARENT", std::process::id().to_string())
        .env("BMM_TARGET", &exe)
        .env("BMM_DOWNLOAD", &download)
        .env("BMM_DIGEST", &asset.digest.as_deref().unwrap()[7..])
        .env("BMM_LANG", if french { "fr" } else { "en" })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let _ = stage.keep(); // Helper now owns these files.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: ASSET.into(),
                size: 3,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"abc"))),
                browser_download_url: format!("{DOWNLOADS}/{tag}/{ASSET}"),
            }],
        }
    }

    #[test]
    fn only_newer_stable_versions_are_offered() {
        let current = Version::parse("0.1.4").unwrap();
        for tag in ["v0.1.3", "0.1.4", "v0.1.4+local", "v1.0.0-beta.1"] {
            assert!(newer(release(tag), &current).unwrap().is_none());
        }
        let mut draft = release("v0.2.0");
        draft.draft = true;
        assert!(newer(draft, &current).unwrap().is_none());
        assert!(
            newer(release("v0.1.10"), &current)
                .unwrap()
                .unwrap()
                .asset
                .is_some()
        );
        assert!(newer(release("bad-tag"), &current).is_err());
    }

    #[test]
    fn incomplete_or_unexpected_assets_only_offer_the_release_page() {
        let current = Version::parse("0.1.4").unwrap();
        for change in 0..4 {
            let mut r = release("v0.2.0");
            let a = &mut r.assets[0];
            match change {
                0 => a.digest = None,
                1 => a.size = MAX_SIZE + 1,
                2 => a.browser_download_url.push_str("?other"),
                _ => a.name = "other.exe".into(),
            }
            assert!(newer(r, &current).unwrap().unwrap().asset.is_none());
        }
    }

    #[test]
    fn truncated_or_corrupt_downloads_are_rejected() {
        let a = release("v1.0.0").assets.remove(0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ASSET);
        for bytes in [b"ab".as_slice(), b"abd", b"abc"] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(verify(&path, &a).is_ok(), bytes == b"abc");
        }
    }
}
