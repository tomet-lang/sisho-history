//! The note-centred history model for `sisho-history`.
//!
//! History is seen per note, in the words of a note taker: "save point",
//! "view this moment", "restore". Version-control terms stay in
//! `sisho-history-vcs`.
//!
//! This crate sits in Layer 1: it wraps [`Backend`] behind [`History`], decodes
//! note versions with UTF-8/binary detection, formats friendly restore save
//! points, and computes structural [`NoteDiff`]s for `.tmt` notes with a plain
//! line-diff fallback. It never spawns processes or imports TUI libraries.

#![warn(missing_docs)]

pub mod diff;
pub mod error;
pub mod history;
pub mod model;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod time;

#[cfg(test)]
mod tests;

pub use diff::{
    DiffLine, Differ, HeadingChange, HeadingInfo, LineDiff, LineDiffer, LineTag, LinkChange,
    LinkInfo, LinkKind, MetadataChange, NoteDiff, StructuralDiff, TometDiffer,
};
pub use error::{Error, Result};
pub use history::{History, format_restore_message};
pub use model::{NoteContent, NoteMoment, NoteView, RestoreOutcome};
pub use sisho_history_vcs::{
    Backend, ChangeKind, ChangedFile, DeletedNote, HistoryEntry, Kind, SavePoint,
};
pub use time::{format_relative_time, format_timestamp, now_unix};
