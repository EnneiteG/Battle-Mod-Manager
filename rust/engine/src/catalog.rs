use crate::Result;
use crate::fs::{invalid, relative};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub root: String,
    pub mods: BTreeMap<String, ModSpec>,
    pub base: BTreeMap<String, Option<String>>,
    pub last: BTreeMap<String, String>,
    pub active: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSpec {
    pub files: BTreeMap<String, String>,
    pub patches: BTreeMap<String, Patch>,
    // Older catalogues only recorded filenames in repositories.json.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) import_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) import_destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) github_tree: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl ModSpec {
    pub fn sensitive_targets(&self) -> impl Iterator<Item = &str> {
        self.targets().filter(|path| self.github_revision().is_none() && matches!(
            path.rsplit('.').next(),
            Some("exe" | "dll" | "asi" | "com" | "sys" | "scr" | "ocx" | "cpl" | "msi" |
                 "bat" | "cmd" | "ps1" | "psm1" | "vbs" | "js" | "wsf" | "hta" | "lnk" |
                 "url" | "reg" | "jar" | "lua" | "py" | "pyd")
        ))
    }

    pub fn import_source(&self) -> Option<&std::path::Path> {
        self.import_source.as_deref().map(std::path::Path::new)
    }

    pub fn github_revision(&self) -> Option<&str> {
        self.github_tree.as_deref()
    }

    pub fn targets(&self) -> impl Iterator<Item = &str> {
        self.files
            .keys()
            .chain(self.patches.keys())
            .map(String::as_str)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for path in self.targets() {
            target(path)?;
        }
        for hash in self.files.values() {
            object_id(hash)?;
        }
        for (path, patch) in &self.patches {
            if self.files.contains_key(path) {
                return Err(duplicate(path));
            }
            patch.edits(path)?;
            for (peer, linked) in &patch.paired {
                object_id(peer)?;
                if linked.base_sha256 != patch.base_sha256 || !linked.paired.is_empty() {
                    return Err(invalid_patch(path));
                }
                linked.edits(path)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    pub base_sha256: String,
    pub result_sha256: String,
    pub writes: Vec<(usize, String)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    paired: BTreeMap<String, Patch>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Patch {
    pub fn new(base_sha256: String, result_sha256: String, writes: Vec<(usize, String)>) -> Self {
        Self {
            base_sha256,
            result_sha256,
            writes,
            paired: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }

    pub(crate) fn edits(&self, path: &str) -> Result<Vec<(usize, Vec<u8>)>> {
        object_id(&self.base_sha256)?;
        object_id(&self.result_sha256)?;
        // bytes.fromhex accepts ASCII whitespace between whole bytes.
        self.writes
            .iter()
            .map(|(offset, bytes)| {
                let mut data = Vec::new();
                for word in bytes.split(is_python_hex_space) {
                    data.extend(hex::decode(word).map_err(|_| invalid_patch(path))?);
                }
                if data.is_empty() || offset.checked_add(data.len()).is_none() {
                    return Err(invalid_patch(path));
                }
                Ok((*offset, data))
            })
            .collect()
    }
}

/// Resolve only explicitly linked pairs. Names may change; the target path,
/// pristine base and peer's standalone result identify the relevant revision.
pub(crate) fn resolve_pairs<'a>(
    mods: &'a BTreeMap<String, ModSpec>,
    selected: &BTreeSet<String>,
) -> Cow<'a, BTreeMap<String, ModSpec>> {
    let mut pairs = Vec::new();
    let mut uses = BTreeMap::new();
    for (name, spec) in mods.iter().filter(|(name, _)| selected.contains(*name)) {
        for (path, patch) in spec.patches.iter().filter(|(_, p)| !p.paired.is_empty()) {
            for other in selected.iter().filter(|other| *other != name) {
                let Some(peer) = mods.get(other).and_then(|s| s.patches.get(path)) else { continue };
                let Some(linked) = patch.paired.get(&peer.result_sha256) else { continue };
                if peer.base_sha256 == patch.base_sha256 && linked.base_sha256 == patch.base_sha256 {
                    pairs.push((name, other, path, linked));
                    *uses.entry((name, path)).or_insert(0) += 1;
                    *uses.entry((other, path)).or_insert(0) += 1;
                }
            }
        }
    }
    let mut resolved = Cow::Borrowed(mods);
    for (owner, peer, path, linked) in pairs {
        // Ambiguous recipes never pick a winner by installation order.
        if uses[&(owner, path)] == 1 && uses[&(peer, path)] == 1 {
            let entries = resolved.to_mut();
            entries.get_mut(owner).unwrap().patches.insert(path.clone(), linked.clone());
            entries.get_mut(peer).unwrap().patches.remove(path);
        }
    }
    resolved
}

fn is_python_hex_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')
}

pub(crate) fn object_id(hash: &str) -> Result<()> {
    if hash.len() == 64 && hash.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return Ok(());
    }
    Err(invalid(
        format!("Invalid SHA-256 reference: {hash}"),
        format!("Référence SHA-256 invalide : {hash}"),
    ))
}

pub(crate) fn target(path: &str) -> Result<()> {
    if relative(path)?.to_lowercase() != path {
        return Err(invalid(
            format!("Unnormalized target path: {path}"),
            format!("Chemin cible non normalisé : {path}"),
        ));
    }
    Ok(())
}

pub(crate) fn invalid_patch(path: &str) -> crate::Error {
    invalid(
        format!("Invalid or incompatible patch: {path}"),
        format!("Patch invalide ou incompatible : {path}"),
    )
}

pub(crate) fn duplicate(path: &str) -> crate::Error {
    invalid(
        format!("Duplicate target: {path}"),
        format!("Cible en double : {path}"),
    )
}

pub(crate) fn unknown_mod(name: &str) -> crate::Error {
    invalid(
        format!("Unknown mod: {name}"),
        format!("Mod inconnu : {name}"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub first: String,
    pub second: String,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} : {} / {}", self.path, self.first, self.second)
    }
}

#[derive(Clone, Copy)]
enum Target<'a> {
    File(&'a str),
    Patch(&'a Patch),
}

impl Target<'_> {
    fn clashes(self, other: Self, path: &str) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a != b,
            (Self::Patch(a), Self::Patch(b)) if a.base_sha256 == b.base_sha256 => {
                let (Ok(a), Ok(b)) = (a.edits(path), b.edits(path)) else {
                    return true;
                };
                a.iter().any(|(x, left)| {
                    b.iter()
                        .any(|(y, right)| *x < y + right.len() && *y < x + left.len())
                })
            }
            _ => true,
        }
    }
}

pub(crate) fn conflicts(
    mods: &BTreeMap<String, ModSpec>,
    selected: &BTreeSet<String>,
) -> Vec<Conflict> {
    let mut seen = BTreeMap::<&str, Vec<(&str, Target<'_>)>>::new();
    let mut result = Vec::new();
    for name in selected {
        let Some(spec) = mods.get(name) else { continue };
        let files = spec
            .files
            .iter()
            .map(|(path, hash)| (path, Target::File(hash)));
        let patches = spec
            .patches
            .iter()
            .map(|(path, patch)| (path, Target::Patch(patch)));
        for (path, target) in files.chain(patches) {
            // A file also conflicts with another mod trying to use it as
            // a directory, even when both targets are new to the game.
            let prefix = format!("{path}/");
            let ancestors = path
                .match_indices('/')
                .filter_map(|(end, _)| seen.get_key_value(&path[..end]));
            let descendants = seen
                .range(prefix.as_str()..)
                .take_while(|(key, _)| key.starts_with(&prefix));
            for (relative, entries) in ancestors.chain(descendants) {
                for (other, _) in entries {
                    result.push(Conflict {
                        path: (*relative).into(),
                        first: (*other).into(),
                        second: name.clone(),
                    });
                }
            }
            let entries = seen.entry(path).or_default();
            for (other, prior) in entries.iter().copied() {
                if target.clashes(prior, path) {
                    result.push(Conflict {
                        path: path.clone(),
                        first: other.into(),
                        second: name.clone(),
                    });
                }
            }
            entries.push((name, target));
        }
    }
    result
}
