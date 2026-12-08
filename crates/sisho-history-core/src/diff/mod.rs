//! Structural and line-based diffing for notes.

pub mod line;
pub mod tomet;

use std::path::Path;

pub use line::{DiffLine, LineDiff, LineTag};
pub use tomet::{
    HeadingChange, HeadingInfo, LinkChange, LinkInfo, LinkKind, MetadataChange, StructuralDiff,
};

/// Difference between two text versions of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteDiff {
    /// Node-level structural diff for a parsed `.tmt` note.
    Structural(StructuralDiff),
    /// Plain line-by-line diff fallback (for non-`.tmt` or unparseable `.tmt` notes).
    Line(LineDiff),
}

impl NoteDiff {
    /// Returns `true` when there are no differences between the two versions.
    pub fn is_empty(&self) -> bool {
        match self {
            NoteDiff::Structural(diff) => diff.is_empty(),
            NoteDiff::Line(diff) => diff.is_empty(),
        }
    }

    /// Returns the line-by-line diff regardless of whether structural analysis ran.
    pub fn line_diff(&self) -> &LineDiff {
        match self {
            NoteDiff::Structural(diff) => &diff.line_diff,
            NoteDiff::Line(diff) => diff,
        }
    }
}

/// Strategy for comparing two text versions of a note.
pub trait Differ: Send + Sync {
    /// Computes the difference from `old` to `new` for the note at `path`.
    fn diff(&self, path: &Path, old: &str, new: &str) -> NoteDiff;
}

/// Default [`Differ`] that parses `.tmt` notes via `tomet-ast-parser` and falls
/// back to [`LineDiffer`] for non-`.tmt` or unparseable files.
#[derive(Debug, Default, Clone, Copy)]
pub struct TometDiffer;

impl Differ for TometDiffer {
    fn diff(&self, path: &Path, old: &str, new: &str) -> NoteDiff {
        let is_tmt = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmt"));

        if !is_tmt {
            return NoteDiff::Line(LineDiff::compute(old, new));
        }

        let old_file =
            match tomet_ast_parser::parse_document(old) {
                Ok(file) => file,
                Err(err) => {
                    return NoteDiff::Line(LineDiff::compute(old, new).with_fallback_reason(
                        format!("older version did not parse as .tmt: {err}"),
                    ));
                }
            };

        let new_file =
            match tomet_ast_parser::parse_document(new) {
                Ok(file) => file,
                Err(err) => {
                    return NoteDiff::Line(LineDiff::compute(old, new).with_fallback_reason(
                        format!("newer version did not parse as .tmt: {err}"),
                    ));
                }
            };

        NoteDiff::Structural(tomet::diff_tomet_files(&old_file, &new_file, old, new))
    }
}

/// Plain line-only [`Differ`].
#[derive(Debug, Default, Clone, Copy)]
pub struct LineDiffer;

impl Differ for LineDiffer {
    fn diff(&self, _path: &Path, old: &str, new: &str) -> NoteDiff {
        NoteDiff::Line(LineDiff::compute(old, new))
    }
}
