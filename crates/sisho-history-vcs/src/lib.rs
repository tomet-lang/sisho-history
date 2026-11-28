//! Version-control backends for `sisho-history`.
//!
//! Everything above this crate talks to a [`Backend`] and never learns whether
//! the vault is under git or jj. This is the only crate that spawns processes.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

/// Which version-control system manages a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Git,
    Jj,
}

/// One save point: a commit in git, a change in jj.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePoint {
    /// Backend-specific identifier, opaque to callers.
    pub id: String,
    /// Seconds since the Unix epoch.
    pub timestamp: i64,
    /// The message the author wrote, first line only.
    pub summary: String,
}

/// What a version-control system must offer for `sisho-history`.
pub trait Backend {
    fn kind(&self) -> Kind;

    /// Save points that touched `path`, newest first, following renames.
    fn history_of(&self, path: &Path) -> Result<Vec<SavePoint>>;

    /// The content of `path` as it was at `at`.
    fn read_at(&self, at: &SavePoint, path: &Path) -> Result<Vec<u8>>;
}

/// Pick the backend for `root`. A directory holding both `.jj` and `.git`
/// is treated as jj, since jj is then the front end the user works with.
pub fn detect(root: &Path) -> Result<Kind> {
    if root.join(".jj").is_dir() {
        Ok(Kind::Jj)
    } else if root.join(".git").exists() {
        Ok(Kind::Git)
    } else {
        bail!("{} is under neither git nor jj", root.display())
    }
}

/// Run `program` in `root` and return its standard output.
pub(crate) fn run(root: &PathBuf, program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new(program).args(args).current_dir(root).output()?;
    if !out.status.success() {
        bail!("{program} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_rejects_plain_directory() {
        let dir = std::env::temp_dir().join("sisho-history-detect-none");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(detect(&dir).is_err());
    }
}
