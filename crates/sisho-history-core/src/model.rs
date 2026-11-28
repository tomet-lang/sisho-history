//! Core domain types for note timelines, moment views, and restores.

use std::path::{Component, Path, PathBuf};

use sisho_history_vcs::SavePoint;

use crate::error::{Error, Result};

/// One moment in a single note's timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMoment {
    /// Save point where the note was created, edited, or renamed.
    pub save_point: SavePoint,
    /// Vault-relative path the note had at `save_point`.
    pub path: PathBuf,
    /// Previous vault-relative path if this save point renamed the note from it.
    pub renamed_from: Option<PathBuf>,
}

/// Decoded content of a note at a specific save point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteContent {
    /// Text content (either valid UTF-8 or lossily decoded with replacement characters).
    Text {
        /// Decoded text.
        text: String,
        /// `true` if invalid UTF-8 sequences were replaced with `U+FFFD`.
        lossy: bool,
    },
    /// Binary content that should not be rendered or diffed as prose.
    Binary {
        /// Total byte length of the note at that moment.
        size: usize,
        /// Raw bytes of the note.
        bytes: Vec<u8>,
    },
}

impl NoteContent {
    /// Returns the text slice if this note is text, or `None` if binary.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            NoteContent::Text { text, .. } => Some(text),
            NoteContent::Binary { .. } => None,
        }
    }

    /// Returns `true` when the content was classified as binary.
    pub fn is_binary(&self) -> bool {
        matches!(self, NoteContent::Binary { .. })
    }
}

/// A note viewed at a particular moment ("view this moment").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteView {
    /// Vault-relative path the note had at `save_point`.
    pub path: PathBuf,
    /// Save point being viewed.
    pub save_point: SavePoint,
    /// Decoded content of the note at `save_point`.
    pub content: NoteContent,
}

/// Result of restoring a note from a past save point and recording a new save point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Vault-relative path that was restored.
    pub path: PathBuf,
    /// Past save point whose contents were restored.
    pub restored_from: SavePoint,
    /// Newly recorded save point capturing the restore in history.
    pub recorded: SavePoint,
}

/// Validates and normalizes a vault-relative note path.
pub(crate) fn normalize_note_path(path: &Path) -> Result<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::InvalidPath(format!(
                    "'{}' must be vault-relative without parent traversal",
                    path.display()
                )));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(Error::InvalidPath("note path cannot be empty".to_owned()));
    }
    Ok(normalized)
}

/// Decodes raw file bytes into [`NoteContent`], detecting binary payloads and
/// decoding imperfect UTF-8 lossily when the payload is still text.
pub(crate) fn decode_note_bytes(bytes: Vec<u8>) -> NoteContent {
    if bytes.contains(&0) {
        return NoteContent::Binary {
            size: bytes.len(),
            bytes,
        };
    }

    match String::from_utf8(bytes) {
        Ok(text) => NoteContent::Text { text, lossy: false },
        Err(err) => {
            let raw = err.into_bytes();
            let lossy_text = String::from_utf8_lossy(&raw).into_owned();
            if looks_binary(&lossy_text) {
                NoteContent::Binary {
                    size: raw.len(),
                    bytes: raw,
                }
            } else {
                NoteContent::Text {
                    text: lossy_text,
                    lossy: true,
                }
            }
        }
    }
}

fn looks_binary(lossy_text: &str) -> bool {
    let mut total = 0usize;
    let mut suspicious = 0usize;

    for ch in lossy_text.chars() {
        total += 1;
        if ch == '\u{FFFD}'
            || (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t' | '\x08' | '\x0c' | '\x1b'))
        {
            suspicious += 1;
        }
    }

    if total == 0 {
        return false;
    }

    // Treat tiny all-invalid sequences or payloads with >= 30% replacement/control chars as binary.
    (total <= 4 && suspicious == total) || suspicious * 10 >= total * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_valid_utf8_and_empty_as_text() {
        assert_eq!(
            decode_note_bytes(Vec::new()),
            NoteContent::Text {
                text: String::new(),
                lossy: false
            }
        );
        assert_eq!(
            decode_note_bytes("こんにちは\n".as_bytes().to_vec()),
            NoteContent::Text {
                text: "こんにちは\n".to_owned(),
                lossy: false
            }
        );
    }

    #[test]
    fn decodes_mostly_text_with_bad_byte_as_lossy_text() {
        let content = decode_note_bytes(b"hello \xff world\n".to_vec());
        assert_eq!(
            content,
            NoteContent::Text {
                text: "hello \u{FFFD} world\n".to_owned(),
                lossy: true
            }
        );
    }

    #[test]
    fn detects_nul_and_garbled_bytes_as_binary() {
        let with_nul = decode_note_bytes(vec![0x00, 0x01, b'a', b'b']);
        assert!(with_nul.is_binary());

        let all_bad = decode_note_bytes(vec![0xff, 0xfe, 0xfd, 0xfc]);
        assert!(all_bad.is_binary());
    }
}
