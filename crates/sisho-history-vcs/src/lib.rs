//! Version-control backends for `sisho-history`.
//!
//! Everything above this crate talks to a [`Backend`] and never learns whether
//! the vault is under git or jj. This is the only crate that spawns processes.

mod git;
mod jj;
mod process;

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

const FIELD_SEP: char = '\x1f';

/// Which version-control system manages a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Git repository.
    Git,
    /// Jujutsu repository (including colocated jj + git vaults).
    Jj,
}

/// One save point: a commit in git, a revision in jj.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePoint {
    /// Backend-specific identifier, opaque to callers.
    pub id: String,
    /// Short human-readable identifier for display.
    pub short_id: String,
    /// Display name of the author who recorded this save point.
    pub author: String,
    /// Seconds since the Unix epoch.
    pub timestamp: i64,
    /// First line of the message describing this save point.
    pub summary: String,
}

/// One entry in a note's history.
///
/// Pairs a [`SavePoint`] with the vault-relative path the note had at that
/// moment, which may differ from its current path across renames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// The save point where the note was touched.
    pub save_point: SavePoint,
    /// Vault-relative path the note had at `save_point`.
    pub path: PathBuf,
}

/// How a file changed in a save point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeKind {
    /// Newly created note.
    Added,
    /// Modified in place.
    Modified,
    /// Deleted from the vault.
    Deleted,
    /// Moved or renamed from `from`.
    Renamed {
        /// Vault-relative path before the rename.
        from: PathBuf,
    },
}

/// One file touched in a save point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Vault-relative path of the file (the new path for renames).
    pub path: PathBuf,
    /// Kind of change applied in the save point.
    pub kind: ChangeKind,
}

/// A note that was deleted from the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedNote {
    /// Vault-relative path the note had when it was deleted.
    pub path: PathBuf,
    /// The save point that deleted the note.
    pub save_point: SavePoint,
}

/// Operations a version-control backend offers to `sisho-history`.
pub trait Backend: Send + Sync {
    /// Which version-control system backs this vault.
    fn kind(&self) -> Kind;

    /// Root directory of the vault.
    fn root(&self) -> &Path;

    /// Save points for the whole vault, newest first.
    ///
    /// Pass `Some(n)` to return at most `n` save points, or `None` for all.
    fn list_save_points(&self, limit: Option<usize>) -> Result<Vec<SavePoint>>;

    /// Save points that touched `path`, newest first, following renames.
    ///
    /// Each entry carries the vault-relative path the note had at that save point.
    fn history_of(&self, path: &Path) -> Result<Vec<HistoryEntry>>;

    /// Files changed in `save_point`.
    fn changed_files(&self, save_point: &SavePoint) -> Result<Vec<ChangedFile>>;

    /// Raw bytes of `path` as it existed at `save_point`.
    fn read_at(&self, save_point: &SavePoint, path: &Path) -> Result<Vec<u8>>;

    /// Notes deleted in the vault's history and not subsequently re-added,
    /// newest deletion first.
    fn list_deleted_notes(&self) -> Result<Vec<DeletedNote>>;

    /// Write the contents of `path` from `from` into the working tree.
    ///
    /// Never destroys history and does not record a new save point; recording
    /// the restore is the caller's responsibility via [`Backend::save`].
    fn restore(&self, path: &Path, from: &SavePoint) -> Result<()> {
        let rel = normalize_rel_path(path)?;
        let bytes = self.read_at(from, &rel)?;
        restore_into_working_tree(self.root(), &rel, &bytes)
    }

    /// Record all current working-tree changes as a new save point with `message`
    /// and return it.
    fn save(&self, message: &str) -> Result<SavePoint>;
}

/// Pick the backend kind for `root`.
///
/// A directory holding both `.jj` and `.git` is treated as [`Kind::Jj`],
/// since jj is then the front end the user works with.
pub fn detect(root: &Path) -> Result<Kind> {
    if !root.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    if root.join(".jj").is_dir() {
        Ok(Kind::Jj)
    } else if root.join(".git").exists() {
        Ok(Kind::Git)
    } else {
        bail!("{} is under neither git nor jj", root.display())
    }
}

/// Open the appropriate [`Backend`] for the vault at `root`.
///
/// Uses [`detect`]; when both `.jj` and `.git` exist, jj takes precedence.
pub fn open(root: &Path) -> Result<Box<dyn Backend>> {
    match detect(root)? {
        Kind::Jj => Ok(Box::new(jj::JjBackend::new(root.to_path_buf()))),
        Kind::Git => Ok(Box::new(git::GitBackend::new(root.to_path_buf()))),
    }
}

pub(crate) fn normalize_rel_path(path: &Path) -> Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "path '{}' must be vault-relative without parent traversal",
                    path.display()
                );
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        bail!("note path cannot be empty");
    }
    Ok(normalized)
}

pub(crate) fn rel_path_slash(path: &Path) -> Result<String> {
    let normalized = normalize_rel_path(path)?;
    let mut parts = Vec::new();
    for component in normalized.components() {
        let part = component
            .as_os_str()
            .to_str()
            .with_context(|| format!("path '{}' is not valid UTF-8", path.display()))?;
        parts.push(part);
    }
    Ok(parts.join("/"))
}

pub(crate) fn parse_save_point_fields(raw: &str) -> Result<SavePoint> {
    let mut parts = raw.splitn(5, FIELD_SEP);
    let id = parts.next().context("missing save point id")?;
    let short_id = parts.next().context("missing save point short_id")?;
    let author = parts.next().context("missing save point author")?;
    let ts_str = parts.next().context("missing save point timestamp")?;
    let summary = parts.next().context("missing save point summary")?;

    if id.is_empty() {
        bail!("save point id cannot be empty");
    }
    let timestamp = ts_str
        .parse::<i64>()
        .with_context(|| format!("invalid save point timestamp '{ts_str}'"))?;

    Ok(SavePoint {
        id: id.to_owned(),
        short_id: short_id.to_owned(),
        author: author.to_owned(),
        timestamp,
        summary: summary.to_owned(),
    })
}

pub(crate) fn collect_deleted_notes<I>(commits_newest_first: I) -> Vec<DeletedNote>
where
    I: IntoIterator<Item = (SavePoint, Vec<ChangedFile>)>,
{
    let mut seen_paths = HashSet::new();
    let mut deleted = Vec::new();

    for (save_point, changes) in commits_newest_first {
        for change in changes {
            if !seen_paths.insert(change.path.clone()) {
                continue;
            }
            if matches!(change.kind, ChangeKind::Deleted) {
                deleted.push(DeletedNote {
                    path: change.path,
                    save_point: save_point.clone(),
                });
            }
        }
    }

    deleted
}

fn restore_into_working_tree(root: &Path, rel: &Path, bytes: &[u8]) -> Result<()> {
    let dest = root.join(rel);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    fs::write(&dest, bytes)
        .with_context(|| format!("failed to write restored note to {}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_rejects_plain_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert!(detect(dir.path()).is_err());
    }

    #[test]
    fn normalize_rejects_escape_paths() {
        assert!(normalize_rel_path(Path::new("")).is_err());
        assert!(normalize_rel_path(Path::new("/abs/note.md")).is_err());
        assert!(normalize_rel_path(Path::new("../escape.md")).is_err());
        assert_eq!(
            normalize_rel_path(Path::new("./notes/a.md")).unwrap(),
            PathBuf::from("notes/a.md")
        );
    }
}
