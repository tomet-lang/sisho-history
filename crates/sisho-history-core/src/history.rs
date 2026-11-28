//! Note-centred history service wrapping a version-control [`Backend`].

use std::path::{Path, PathBuf};

use sisho_history_vcs::{Backend, ChangedFile, DeletedNote, Kind, SavePoint};

use crate::diff::{Differ, NoteDiff, TometDiffer};
use crate::error::{Error, Result};
use crate::model::{
    NoteContent, NoteMoment, NoteView, RestoreOutcome, decode_note_bytes, normalize_note_path,
};
use crate::time::format_timestamp;

/// Friendly note-centred history service over any [`Backend`].
///
/// Speaks strictly in terms of notes, save points, moments, and non-destructive
/// restores; version-control details remain hidden inside `sisho-history-vcs`.
pub struct History {
    backend: Box<dyn Backend>,
    differ: Box<dyn Differ>,
}

impl History {
    /// Opens the vault at `root` using [`sisho_history_vcs::open`].
    pub fn open(root: &Path) -> Result<Self> {
        let backend = sisho_history_vcs::open(root).map_err(Error::Backend)?;
        Ok(Self::new(backend))
    }

    /// Creates a [`History`] service from an existing [`Backend`] with the
    /// default [`TometDiffer`].
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Self {
            backend,
            differ: Box::new(TometDiffer),
        }
    }

    /// Replaces the [`Differ`] used to compare note versions.
    pub fn with_differ(mut self, differ: Box<dyn Differ>) -> Self {
        self.differ = differ;
        self
    }

    /// Version-control kind managing the underlying vault.
    pub fn kind(&self) -> Kind {
        self.backend.kind()
    }

    /// Root directory of the vault.
    pub fn root(&self) -> &Path {
        self.backend.root()
    }

    /// Lists vault-wide save points, newest first.
    pub fn moments(&self, limit: Option<usize>) -> Result<Vec<SavePoint>> {
        self.backend.list_save_points(limit).map_err(Error::Backend)
    }

    /// Lists every file touched in `moment`.
    pub fn moment_changes(&self, moment: &SavePoint) -> Result<Vec<ChangedFile>> {
        self.backend.changed_files(moment).map_err(Error::Backend)
    }

    /// Returns the timeline of save points that touched `note`, newest first,
    /// following renames.
    pub fn history_of(&self, note: &Path) -> Result<Vec<NoteMoment>> {
        let rel = normalize_note_path(note)?;
        let entries = self.backend.history_of(&rel).map_err(Error::Backend)?;

        let mut moments = Vec::with_capacity(entries.len());
        for (idx, entry) in entries.iter().enumerate() {
            let renamed_from = entries
                .get(idx + 1)
                .filter(|older| older.path != entry.path)
                .map(|older| older.path.clone());
            moments.push(NoteMoment {
                save_point: entry.save_point.clone(),
                path: entry.path.clone(),
                renamed_from,
            });
        }
        Ok(moments)
    }

    /// Resolves a save point identifier (full `id`, `short_id`, or unique prefix)
    /// against vault-wide save points.
    pub fn resolve_moment(&self, reference: &str) -> Result<SavePoint> {
        let needle = reference.trim();
        if needle.is_empty() {
            return Err(Error::MomentNotFound {
                reference: reference.to_owned(),
            });
        }
        let all = self.moments(None)?;
        match_save_point(needle, all, |sp| sp)
    }

    /// Resolves a save point identifier for a specific `note`, preferring the
    /// note's own timeline (so historical paths across renames are preserved) and
    /// falling back to vault-wide save points.
    pub fn resolve_note_moment(&self, note: &Path, reference: &str) -> Result<NoteMoment> {
        let rel = normalize_note_path(note)?;
        let needle = reference.trim();
        if needle.is_empty() {
            return Err(Error::MomentNotFound {
                reference: reference.to_owned(),
            });
        }

        let timeline = self.history_of(&rel)?;
        match match_save_point(needle, timeline, |moment| &moment.save_point) {
            Ok(moment) => Ok(moment),
            Err(Error::MomentNotFound { .. }) => {
                let save_point = self.resolve_moment(needle)?;
                Ok(NoteMoment {
                    save_point,
                    path: rel,
                    renamed_from: None,
                })
            }
            Err(err) => Err(err),
        }
    }

    /// Views `note` as it existed at `save_point` ("view this moment").
    pub fn view_moment(&self, note: &Path, save_point: &SavePoint) -> Result<NoteView> {
        let rel = normalize_note_path(note)?;
        let (resolved_path, bytes) = match self.backend.read_at(save_point, &rel) {
            Ok(bytes) => (rel, bytes),
            Err(primary_err) => {
                // If `note` was renamed after `save_point`, check its timeline for the path at `save_point`.
                if let Ok(timeline) = self.history_of(&rel)
                    && let Some(entry) = timeline
                        .into_iter()
                        .find(|m| m.save_point.id == save_point.id)
                    && entry.path != rel
                    && let Ok(bytes) = self.backend.read_at(save_point, &entry.path)
                {
                    (entry.path, bytes)
                } else {
                    return Err(map_read_error(primary_err, &rel, save_point));
                }
            }
        };

        Ok(NoteView {
            path: resolved_path,
            save_point: save_point.clone(),
            content: decode_note_bytes(bytes),
        })
    }

    /// Views `note` at a save point identified by `reference` (full `id`,
    /// `short_id`, or unique prefix).
    pub fn view_note_at(&self, note: &Path, reference: &str) -> Result<NoteView> {
        let moment = self.resolve_note_moment(note, reference)?;
        let bytes = self
            .backend
            .read_at(&moment.save_point, &moment.path)
            .map_err(|err| map_read_error(err, &moment.path, &moment.save_point))?;

        Ok(NoteView {
            path: moment.path,
            save_point: moment.save_point,
            content: decode_note_bytes(bytes),
        })
    }

    /// Lists deleted notes that have not been restored yet, newest deletion first.
    pub fn trash(&self) -> Result<Vec<DeletedNote>> {
        self.backend.list_deleted_notes().map_err(Error::Backend)
    }

    /// Restores `note` from `from` into the working tree and immediately records a
    /// new save point with a friendly message (`Restore <note> to <date> (<short_id>)`).
    pub fn restore(&self, note: &Path, from: &SavePoint) -> Result<RestoreOutcome> {
        let rel = normalize_note_path(note)?;
        self.backend.restore(&rel, from).map_err(Error::Backend)?;

        let message = format_restore_message(&rel, from);
        let recorded = self.backend.save(&message).map_err(Error::Backend)?;

        Ok(RestoreOutcome {
            path: rel,
            restored_from: from.clone(),
            recorded,
        })
    }

    /// Resolves `reference` for `note`, restores it, and records a new save point.
    pub fn restore_ref(&self, note: &Path, reference: &str) -> Result<RestoreOutcome> {
        let rel = normalize_note_path(note)?;
        let moment = self.resolve_note_moment(&rel, reference)?;
        if moment.path != rel {
            return Err(Error::RenamedAtMoment {
                requested_path: rel,
                historical_path: moment.path,
                moment: moment.save_point.short_id,
            });
        }
        self.restore(&rel, &moment.save_point)
    }

    /// Records all current working-tree changes as a new save point with `message`.
    pub fn save(&self, message: &str) -> Result<SavePoint> {
        if message.trim().is_empty() {
            return Err(Error::EmptyMessage);
        }
        self.backend.save(message).map_err(Error::Backend)
    }

    /// Computes a [`NoteDiff`] between two in-memory text versions of `path`.
    pub fn diff_texts(&self, path: &Path, old: &str, new: &str) -> NoteDiff {
        self.differ.diff(path, old, new)
    }

    /// Reads `note` at `older` and `newer` save points and computes a [`NoteDiff`].
    pub fn diff_moments(
        &self,
        note: &Path,
        older: &SavePoint,
        newer: &SavePoint,
    ) -> Result<NoteDiff> {
        let old_view = self.view_moment(note, older)?;
        let new_view = self.view_moment(note, newer)?;

        let old_text = match &old_view.content {
            NoteContent::Text { text, .. } => text.as_str(),
            NoteContent::Binary { .. } => {
                return Err(Error::BinaryNote {
                    path: old_view.path,
                    moment: older.short_id.clone(),
                });
            }
        };
        let new_text = match &new_view.content {
            NoteContent::Text { text, .. } => text.as_str(),
            NoteContent::Binary { .. } => {
                return Err(Error::BinaryNote {
                    path: new_view.path,
                    moment: newer.short_id.clone(),
                });
            }
        };

        Ok(self.differ.diff(note, old_text, new_text))
    }
}

/// Formats the automatic save-point message recorded after a restore.
pub fn format_restore_message(note: &Path, from: &SavePoint) -> String {
    let slash_path = path_for_display(note);
    let date = format_timestamp(from.timestamp);
    format!("Restore {slash_path} to {date} ({})", from.short_id)
}

fn path_for_display(path: &Path) -> String {
    let parts: Vec<_> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    parts.join("/")
}

fn map_read_error(err: anyhow::Error, path: &Path, save_point: &SavePoint) -> Error {
    let msg = format!("{err:#}");
    let lower = msg.to_ascii_lowercase();
    if lower.contains("failed to read")
        || lower.contains("not found")
        || lower.contains("does not exist")
        || lower.contains("no such path")
    {
        Error::NoteNotFound {
            path: PathBuf::from(path),
            moment: save_point.short_id.clone(),
        }
    } else {
        Error::Backend(err)
    }
}

fn match_save_point<T>(
    needle: &str,
    items: Vec<T>,
    get_sp: impl Fn(&T) -> &SavePoint,
) -> Result<T> {
    let mut exact_id = Vec::new();
    let mut exact_short = Vec::new();
    let mut prefix_matches = Vec::new();

    for item in items {
        let sp = get_sp(&item);
        if sp.id == needle {
            exact_id.push(item);
        } else if sp.short_id == needle {
            exact_short.push(item);
        } else if sp.id.starts_with(needle) || sp.short_id.starts_with(needle) {
            prefix_matches.push(item);
        }
    }

    if exact_id.len() == 1 {
        return Ok(exact_id.remove(0));
    }
    if exact_id.len() > 1 {
        return Err(Error::AmbiguousMoment {
            reference: needle.to_owned(),
            candidates: exact_id
                .iter()
                .map(|i| get_sp(i).short_id.clone())
                .collect(),
        });
    }

    if exact_short.len() == 1 {
        return Ok(exact_short.remove(0));
    }
    if exact_short.len() > 1 {
        return Err(Error::AmbiguousMoment {
            reference: needle.to_owned(),
            candidates: exact_short
                .iter()
                .map(|i| get_sp(i).short_id.clone())
                .collect(),
        });
    }

    match prefix_matches.len() {
        0 => Err(Error::MomentNotFound {
            reference: needle.to_owned(),
        }),
        1 => Ok(prefix_matches.remove(0)),
        _ => Err(Error::AmbiguousMoment {
            reference: needle.to_owned(),
            candidates: prefix_matches
                .iter()
                .map(|i| get_sp(i).short_id.clone())
                .collect(),
        }),
    }
}
