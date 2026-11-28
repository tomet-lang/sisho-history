//! Error types for `sisho-history-core`.

use std::fmt;
use std::path::PathBuf;

/// Convenient result alias for `sisho-history-core`.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors produced by note-centred history operations.
#[derive(Debug)]
pub enum Error {
    /// A note path was empty, absolute, or tried to escape the vault root.
    InvalidPath(String),
    /// A save point message was empty or whitespace-only.
    EmptyMessage,
    /// No save point matched the given identifier or prefix.
    MomentNotFound {
        /// User-supplied identifier or prefix.
        reference: String,
    },
    /// More than one save point matched the given identifier prefix.
    AmbiguousMoment {
        /// User-supplied identifier prefix.
        reference: String,
        /// Short identifiers of the matching save points.
        candidates: Vec<String>,
    },
    /// The note did not exist at the requested save point.
    NoteNotFound {
        /// Vault-relative path of the note.
        path: PathBuf,
        /// Short identifier of the save point.
        moment: String,
    },
    /// The note had a different path at the requested save point and cannot be
    /// restored to `requested_path` directly through [`sisho_history_vcs::Backend::restore`].
    RenamedAtMoment {
        /// Path the caller asked to restore.
        requested_path: PathBuf,
        /// Path the note actually had at `moment`.
        historical_path: PathBuf,
        /// Short identifier of the save point.
        moment: String,
    },
    /// The note content is binary and cannot be diffed as text.
    BinaryNote {
        /// Vault-relative path of the note.
        path: PathBuf,
        /// Short identifier of the save point.
        moment: String,
    },
    /// Failure returned by the underlying version-control backend.
    Backend(anyhow::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidPath(reason) => write!(f, "invalid note path: {reason}"),
            Error::EmptyMessage => f.write_str("save point message cannot be empty"),
            Error::MomentNotFound { reference } => {
                write!(f, "no save point matched '{reference}'")
            }
            Error::AmbiguousMoment {
                reference,
                candidates,
            } => {
                write!(
                    f,
                    "save point '{reference}' is ambiguous (matches: {})",
                    candidates.join(", ")
                )
            }
            Error::NoteNotFound { path, moment } => {
                write!(
                    f,
                    "note '{}' does not exist at save point {moment}",
                    path.display()
                )
            }
            Error::RenamedAtMoment {
                requested_path,
                historical_path,
                moment,
            } => {
                write!(
                    f,
                    "note '{}' was named '{}' at save point {moment}; restore '{}@{moment}' instead",
                    requested_path.display(),
                    historical_path.display(),
                    historical_path.display()
                )
            }
            Error::BinaryNote { path, moment } => {
                write!(
                    f,
                    "note '{}' at save point {moment} is binary and cannot be compared as text",
                    path.display()
                )
            }
            Error::Backend(err) => write!(f, "{err:#}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Backend(err) => Some(err.as_ref()),
            _ => None,
        }
    }
}
