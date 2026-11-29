//! Board pane builder for `sisho-history`.
//!
//! Translates recent [`SavePoint`]s from [`History`] into a [`BoardPane`] for
//! `sisho-board`. This crate sits in Layer 2 alongside `sisho-history-tui` and
//! never spawns processes or imports TUI libraries.

#![warn(missing_docs)]

use sisho_board_sdk::{BoardItem, BoardPane, BoardStatus};
use sisho_history_core::{
    ChangeKind, ChangedFile, History, Result, SavePoint, format_relative_time, format_timestamp,
    now_unix,
};

/// Default maximum number of recent save points shown in the board pane.
pub const DEFAULT_RECENT_LIMIT: usize = 10;

/// Builds a [`BoardPane`] summarizing up to `limit` recent save points from `history`.
pub fn build_board_pane(history: &History, limit: usize) -> Result<BoardPane> {
    build_board_pane_at(history, limit, now_unix())
}

fn build_board_pane_at(history: &History, limit: usize, now: i64) -> Result<BoardPane> {
    let mut pane = BoardPane::new("Recent Save Points");
    let moments = history.moments(Some(limit))?;

    if moments.is_empty() {
        return Ok(pane.add_item(
            BoardItem::new("History", "No save points yet").with_status(BoardStatus::Info),
        ));
    }

    for sp in &moments {
        let changes = history.moment_changes(sp)?;
        pane = pane.add_item(save_point_item(sp, &changes, now));
    }

    Ok(pane)
}

fn save_point_item(sp: &SavePoint, changes: &[ChangedFile], now: i64) -> BoardItem {
    let label = format_relative_time(sp.timestamp, now);
    let detail = format_detail(sp, changes);
    BoardItem::new(label, sp.summary.clone())
        .with_status(BoardStatus::Info)
        .with_detail(detail)
}

fn format_detail(sp: &SavePoint, changes: &[ChangedFile]) -> String {
    let mut lines = vec![
        format!("Save point: {}", sp.short_id),
        format!("Author: {}", sp.author),
        format!("Time: {}", format_timestamp(sp.timestamp)),
        format!("Summary: {}", sp.summary),
    ];

    if !changes.is_empty() {
        lines.push("Changed files:".to_owned());
        for change in changes {
            lines.push(format!("  - {}", format_change(change)));
        }
    }

    lines.join("\n")
}

fn format_change(change: &ChangedFile) -> String {
    let path = change.path.display();
    match &change.kind {
        ChangeKind::Added => format!("+ {path}"),
        ChangeKind::Modified => format!("~ {path}"),
        ChangeKind::Deleted => format!("- {path}"),
        ChangeKind::Renamed { from } => format!("{} -> {path}", from.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sisho_history_core::testing::FakeBackend;

    #[test]
    fn empty_history_produces_placeholder_item() {
        let backend = FakeBackend::new();
        let history = History::new(Box::new(backend));

        let pane = build_board_pane(&history, DEFAULT_RECENT_LIMIT).unwrap();
        assert_eq!(pane.title, "Recent Save Points");
        assert!(pane.gauge.is_none());
        assert_eq!(pane.items.len(), 1);
        assert_eq!(pane.items[0].label, "History");
        assert_eq!(pane.items[0].value, "No save points yet");
        assert_eq!(pane.items[0].status, BoardStatus::Info);
    }

    #[test]
    fn recent_save_points_respects_limit_and_includes_details() {
        let backend = FakeBackend::new();
        let now = 1_700_005_000;

        backend.set_file("notes/alpha.tmt", b"=[ Alpha ]\nv1\n");
        let sp1 = backend.save_at("initial note", now - 7_200).unwrap();

        backend.set_file("notes/alpha.tmt", b"=[ Alpha ]\nv2\n");
        let sp2 = backend.save_at("update alpha", now - 300).unwrap();

        backend.rename_file("notes/alpha.tmt", "notes/beta.tmt");
        let sp3 = backend.save_at("rename alpha to beta", now - 30).unwrap();

        let history = History::new(Box::new(backend));

        let pane = build_board_pane_at(&history, 2, now).unwrap();
        assert_eq!(pane.title, "Recent Save Points");
        assert!(pane.gauge.is_none());
        assert_eq!(pane.items.len(), 2);

        // Newest first.
        assert_eq!(pane.items[0].label, "just now");
        assert_eq!(pane.items[0].value, "rename alpha to beta");
        assert_eq!(pane.items[0].status, BoardStatus::Info);
        let detail0 = pane.items[0].detail.as_deref().unwrap();
        assert!(detail0.contains(&sp3.short_id), "{detail0}");
        assert!(detail0.contains("Author: Alice"), "{detail0}");
        assert!(
            detail0.contains("notes/alpha.tmt -> notes/beta.tmt"),
            "{detail0}"
        );

        assert_eq!(pane.items[1].label, "5m ago");
        assert_eq!(pane.items[1].value, "update alpha");
        assert_eq!(pane.items[1].status, BoardStatus::Info);
        let detail1 = pane.items[1].detail.as_deref().unwrap();
        assert!(detail1.contains(&sp2.short_id), "{detail1}");
        assert!(detail1.contains("~ notes/alpha.tmt"), "{detail1}");

        // sp1 is excluded by limit = 2.
        assert!(!detail1.contains(&sp1.short_id));
    }
}
