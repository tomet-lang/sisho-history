//! In-memory fake [`Backend`] for testing `sisho-history-core` and downstream crates.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, bail};
use sisho_history_vcs::{
    Backend, ChangeKind, ChangedFile, DeletedNote, HistoryEntry, Kind, SavePoint,
};

struct FakeCommit {
    save_point: SavePoint,
    snapshot: BTreeMap<PathBuf, Vec<u8>>,
    changes: Vec<ChangedFile>,
}

struct FakeState {
    commits: Vec<FakeCommit>,
    working_tree: BTreeMap<PathBuf, Vec<u8>>,
    next_seq: usize,
    root: PathBuf,
    next_save_error: Option<String>,
}

/// Deterministic in-memory [`Backend`] supporting edits, renames, deletions,
/// restores, and explicit save timestamps.
///
/// Cloning a [`FakeBackend`] creates another handle to the same underlying
/// in-memory vault state.
#[derive(Clone)]
pub struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    /// Creates an empty in-memory vault rooted at `/fake-vault`.
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(FakeState {
                commits: Vec::new(),
                working_tree: BTreeMap::new(),
                next_seq: 1,
                root: PathBuf::from("/fake-vault"),
                next_save_error: None,
            })),
        }
    }

    /// Writes `bytes` to `path` in the working tree.
    pub fn set_file(&self, path: &str, bytes: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state
            .working_tree
            .insert(PathBuf::from(path), bytes.to_vec());
    }

    /// Reads the current working-tree bytes of `path`, if present.
    pub fn read_working_tree(&self, path: &str) -> Option<Vec<u8>> {
        let state = self.state.lock().unwrap();
        state.working_tree.get(Path::new(path)).cloned()
    }

    /// Removes `path` from the working tree.
    pub fn remove_file(&self, path: &str) {
        let mut state = self.state.lock().unwrap();
        state.working_tree.remove(Path::new(path));
    }

    /// Renames `from` to `to` in the working tree.
    pub fn rename_file(&self, from: &str, to: &str) {
        let mut state = self.state.lock().unwrap();
        let bytes = state.working_tree.remove(Path::new(from)).unwrap();
        state.working_tree.insert(PathBuf::from(to), bytes);
    }

    /// Causes the next [`Backend::save`] call to fail with `message`.
    pub fn fail_next_save(&self, message: impl Into<String>) {
        let mut state = self.state.lock().unwrap();
        state.next_save_error = Some(message.into());
    }

    /// Records all working-tree changes as a save point with an explicit Unix `timestamp`.
    pub fn save_at(&self, message: &str, timestamp: i64) -> anyhow::Result<SavePoint> {
        self.record_save(message, Some(timestamp))
    }

    fn record_save(&self, message: &str, timestamp: Option<i64>) -> anyhow::Result<SavePoint> {
        if message.trim().is_empty() {
            bail!("save point message cannot be empty");
        }
        let mut state = self.state.lock().unwrap();
        if let Some(err) = state.next_save_error.take() {
            bail!("{err}");
        }

        let prev = state
            .commits
            .last()
            .map(|c| c.snapshot.clone())
            .unwrap_or_default();
        let curr = state.working_tree.clone();

        let mut removed: Vec<(PathBuf, Vec<u8>)> = prev
            .iter()
            .filter(|(k, _)| !curr.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut added: Vec<(PathBuf, Vec<u8>)> = curr
            .iter()
            .filter(|(k, _)| !prev.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let mut changes = Vec::new();
        let mut matched_removed = vec![false; removed.len()];
        let mut matched_added = vec![false; added.len()];

        for (ai, (new_path, new_bytes)) in added.iter().enumerate() {
            if let Some((ri, (old_path, _))) = removed
                .iter()
                .enumerate()
                .find(|(ri, (_, old_bytes))| !matched_removed[*ri] && old_bytes == new_bytes)
            {
                matched_removed[ri] = true;
                matched_added[ai] = true;
                changes.push(ChangedFile {
                    path: new_path.clone(),
                    kind: ChangeKind::Renamed {
                        from: old_path.clone(),
                    },
                });
            }
        }

        for (ri, (old_path, _)) in removed.drain(..).enumerate() {
            if !matched_removed[ri] {
                changes.push(ChangedFile {
                    path: old_path,
                    kind: ChangeKind::Deleted,
                });
            }
        }
        for (ai, (new_path, _)) in added.drain(..).enumerate() {
            if !matched_added[ai] {
                changes.push(ChangedFile {
                    path: new_path,
                    kind: ChangeKind::Added,
                });
            }
        }
        for (path, new_bytes) in &curr {
            if let Some(old_bytes) = prev.get(path)
                && old_bytes != new_bytes
            {
                changes.push(ChangedFile {
                    path: path.clone(),
                    kind: ChangeKind::Modified,
                });
            }
        }

        let seq = state.next_seq;
        state.next_seq += 1;
        let save_point = SavePoint {
            id: format!("{seq:040x}"),
            short_id: format!("sp{seq:04}"),
            author: "Alice".to_owned(),
            timestamp: timestamp.unwrap_or_else(|| 1_700_000_000 + (seq as i64) * 60),
            summary: message.lines().next().unwrap_or("").to_owned(),
        };
        state.commits.push(FakeCommit {
            save_point: save_point.clone(),
            snapshot: curr,
            changes,
        });
        Ok(save_point)
    }
}

impl Backend for FakeBackend {
    fn kind(&self) -> Kind {
        Kind::Git
    }

    fn root(&self) -> &Path {
        Path::new("/fake-vault")
    }

    fn list_save_points(&self, limit: Option<usize>) -> anyhow::Result<Vec<SavePoint>> {
        let state = self.state.lock().unwrap();
        let iter = state.commits.iter().rev().map(|c| c.save_point.clone());
        Ok(match limit {
            Some(n) => iter.take(n).collect(),
            None => iter.collect(),
        })
    }

    fn history_of(&self, path: &Path) -> anyhow::Result<Vec<HistoryEntry>> {
        let state = self.state.lock().unwrap();
        let mut target = path.to_path_buf();
        let mut out = Vec::new();

        for commit in state.commits.iter().rev() {
            let Some(change) = commit.changes.iter().find(|c| c.path == target) else {
                continue;
            };
            match &change.kind {
                ChangeKind::Added | ChangeKind::Modified => {
                    out.push(HistoryEntry {
                        save_point: commit.save_point.clone(),
                        path: target.clone(),
                    });
                }
                ChangeKind::Renamed { from } => {
                    out.push(HistoryEntry {
                        save_point: commit.save_point.clone(),
                        path: target.clone(),
                    });
                    target = from.clone();
                }
                ChangeKind::Deleted => {}
            }
        }
        Ok(out)
    }

    fn changed_files(&self, save_point: &SavePoint) -> anyhow::Result<Vec<ChangedFile>> {
        let state = self.state.lock().unwrap();
        let commit = state
            .commits
            .iter()
            .find(|c| c.save_point.id == save_point.id)
            .context("save point not found")?;
        Ok(commit.changes.clone())
    }

    fn read_at(&self, save_point: &SavePoint, path: &Path) -> anyhow::Result<Vec<u8>> {
        let state = self.state.lock().unwrap();
        let commit = state
            .commits
            .iter()
            .find(|c| c.save_point.id == save_point.id)
            .context("save point not found")?;
        commit.snapshot.get(path).cloned().with_context(|| {
            format!(
                "failed to read '{}' at {}",
                path.display(),
                save_point.short_id
            )
        })
    }

    fn list_deleted_notes(&self) -> anyhow::Result<Vec<DeletedNote>> {
        let state = self.state.lock().unwrap();
        let mut seen = HashSet::new();
        let mut deleted = Vec::new();

        for commit in state.commits.iter().rev() {
            for change in &commit.changes {
                if !seen.insert(change.path.clone()) {
                    continue;
                }
                if matches!(change.kind, ChangeKind::Deleted) {
                    deleted.push(DeletedNote {
                        path: change.path.clone(),
                        save_point: commit.save_point.clone(),
                    });
                }
            }
        }
        Ok(deleted)
    }

    fn restore(&self, path: &Path, from: &SavePoint) -> anyhow::Result<()> {
        let bytes = self.read_at(from, path)?;
        let mut state = self.state.lock().unwrap();
        let _ = &state.root;
        state.working_tree.insert(path.to_path_buf(), bytes);
        Ok(())
    }

    fn save(&self, message: &str) -> anyhow::Result<SavePoint> {
        self.record_save(message, None)
    }
}
