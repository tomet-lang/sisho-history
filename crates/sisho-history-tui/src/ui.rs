//! Ratatui rendering for `sisho-history`.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
};
use sisho_history_core::{
    ChangeKind, HeadingChange, LineDiff, LineTag, LinkChange, MetadataChange, NoteContent,
    NoteDiff, format_relative_time, format_timestamp,
};

use crate::app::{App, DetailMode, DetailPayload, Dialog, Pane, RestoreTarget, StatusKind, View};

/// Renders the complete `sisho-history` interface into `frame`.
pub fn draw(frame: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(2),
        ])
        .split(frame.area());

    draw_header(frame, chunks[0], app);

    match app.view {
        View::Notes => draw_notes_view(frame, chunks[1], app),
        View::Trash => draw_trash_view(frame, chunks[1], app),
        View::Moments => draw_moments_view(frame, chunks[1], app),
    }

    draw_footer(frame, chunks[2], app);

    if let Some(dialog) = &app.dialog {
        draw_dialog(frame, frame.area(), app, dialog);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let tab = |num: &str, label: String, active: bool| -> Span<'static> {
        if active {
            Span::styled(
                format!(" [{num}] {label} "),
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(
                format!(" [{num}] {label} "),
                Style::default().fg(Color::Gray),
            )
        }
    };

    let trash_label = format!("Trash ({})", app.trash.len());
    let moments_label = format!("Moments ({})", app.moments.len());

    let line = Line::from(vec![
        Span::styled(
            " sisho-history ",
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("· {}   ", app.vault_root().display()),
            Style::default().fg(Color::DarkGray),
        ),
        tab("1", "Notes".to_owned(), app.view == View::Notes),
        Span::raw(" "),
        tab("2", trash_label, app.view == View::Trash),
        Span::raw(" "),
        tab("3", moments_label, app.view == View::Moments),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));
    let paragraph = Paragraph::new(line).block(block);
    frame.render_widget(paragraph, area);
}

fn draw_notes_view(frame: &mut Frame, area: Rect, app: &App) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(26),
            Constraint::Percentage(30),
            Constraint::Percentage(44),
        ])
        .split(area);

    draw_notes_pane(frame, columns[0], app);
    draw_timeline_pane(frame, columns[1], app);
    draw_detail_pane(frame, columns[2], app);
}

fn draw_notes_pane(frame: &mut Frame, area: Rect, app: &App) {
    let focused = app.pane == Pane::NotesList;
    let title = if app.note_filter.is_empty() {
        format!(" Notes ({}) ", app.filtered_note_indices.len())
    } else {
        format!(
            " Notes ({}/{}) ",
            app.filtered_note_indices.len(),
            app.notes.len()
        )
    };

    let block = pane_block(&title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let show_filter_bar = app.filter_active || !app.note_filter.is_empty();
    let list_area = if show_filter_bar {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(1)])
            .split(inner);

        let filter_line = if app.filter_active {
            Line::from(vec![
                Span::styled(
                    "/ ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(&app.note_filter, Style::default().fg(Color::White)),
                Span::styled("█", Style::default().fg(Color::Cyan)),
            ])
        } else {
            Line::from(vec![
                Span::styled("Filter: ", Style::default().fg(Color::DarkGray)),
                Span::styled(&app.note_filter, Style::default().fg(Color::Yellow)),
                Span::styled(" (Esc clear)", Style::default().fg(Color::DarkGray)),
            ])
        };
        frame.render_widget(Paragraph::new(filter_line), rows[0]);
        rows[1]
    } else {
        inner
    };

    if app.filtered_note_indices.is_empty() {
        let empty_text = if app.notes.is_empty() {
            "No save points yet.\nPress [s] to record your first save point."
        } else {
            "No notes match the current filter."
        };
        let p = Paragraph::new(empty_text)
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, list_area);
        return;
    }

    let items: Vec<ListItem> = app
        .filtered_note_indices
        .iter()
        .enumerate()
        .map(|(display_idx, &note_idx)| {
            let note = &app.notes[note_idx];
            let selected = display_idx == app.selected_note;
            let cursor = if selected { "> " } else { "  " };
            let rel = format_relative_time(note.last_touched.timestamp, app.now_unix);
            let kind_label = match &note.last_change {
                ChangeKind::Added => "created",
                ChangeKind::Modified => "edited",
                ChangeKind::Renamed { .. } => "renamed",
                ChangeKind::Deleted => "deleted",
            };

            ListItem::new(vec![
                Line::from(vec![
                    Span::styled(
                        cursor,
                        if selected && focused {
                            Style::default().fg(Color::Cyan)
                        } else {
                            Style::default().fg(Color::DarkGray)
                        },
                    ),
                    Span::styled(
                        note.path.display().to_string(),
                        item_title_style(selected, focused),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("{rel} · {kind_label}"),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]),
            ])
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_note));
    frame.render_stateful_widget(List::new(items), list_area, &mut state);
}

fn draw_timeline_pane(frame: &mut Frame, area: Rect, app: &App) {
    let focused = app.pane == Pane::Timeline;
    let title = match app.current_note() {
        Some(_) => format!(" Timeline ({}) ", app.timeline.len()),
        None => " Timeline ".to_owned(),
    };
    let block = pane_block(&title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.timeline.is_empty() {
        let msg = if app.current_note().is_none() {
            "Select a note to see its timeline."
        } else {
            "No save points found for this note."
        };
        let p = Paragraph::new(msg)
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, inner);
        return;
    }

    let items: Vec<ListItem> = app
        .timeline
        .iter()
        .enumerate()
        .map(|(idx, moment)| {
            let selected = idx == app.selected_moment;
            let cursor = if selected { "> " } else { "  " };
            let rel = format_relative_time(moment.save_point.timestamp, app.now_unix);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        cursor,
                        if selected && focused {
                            Style::default().fg(Color::Cyan)
                        } else {
                            Style::default().fg(Color::DarkGray)
                        },
                    ),
                    Span::styled(rel, Style::default().fg(Color::Cyan)),
                    Span::styled(
                        format!(" · {} ", moment.save_point.author),
                        Style::default().fg(Color::Gray),
                    ),
                    Span::styled(
                        format!("[{}]", moment.save_point.short_id),
                        Style::default().fg(Color::DarkGray),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        &moment.save_point.summary,
                        item_title_style(selected, focused),
                    ),
                ]),
            ];

            if let Some(from) = &moment.renamed_from {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("↳ renamed from {}", from.display()),
                        Style::default().fg(Color::Yellow),
                    ),
                ]));
            }

            ListItem::new(lines)
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_moment));
    frame.render_stateful_widget(List::new(items), inner, &mut state);
}

fn draw_detail_pane(frame: &mut Frame, area: Rect, app: &App) {
    let focused = app.pane == Pane::Detail;
    let title = match app.detail_mode {
        DetailMode::ViewMoment => " Detail — View This Moment ",
        DetailMode::Diff if app.show_line_diff => " Detail — Diff + Lines ",
        DetailMode::Diff => " Detail — Structural Diff ",
    };

    let block = pane_block(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(moment) = app.current_timeline_moment() else {
        let p = Paragraph::new("Select a save point in the timeline to inspect changes or view the note at that moment.")
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, inner);
        return;
    };

    let mut lines = Vec::new();
    let rel = format_relative_time(moment.save_point.timestamp, app.now_unix);
    let abs = format_timestamp(moment.save_point.timestamp);

    lines.push(Line::from(vec![
        Span::styled("Note: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            moment.path.display().to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  [{}]", moment.save_point.short_id),
            Style::default().fg(Color::DarkGray),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("When: ", Style::default().fg(Color::DarkGray)),
        Span::styled(rel, Style::default().fg(Color::Cyan)),
        Span::styled(format!(" ({abs})"), Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!(" · {}", moment.save_point.author),
            Style::default().fg(Color::Gray),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Save point: ", Style::default().fg(Color::DarkGray)),
        Span::raw(&moment.save_point.summary),
    ]));
    if let Some(from) = &moment.renamed_from {
        lines.push(Line::from(vec![
            Span::styled("Renamed from: ", Style::default().fg(Color::Yellow)),
            Span::styled(
                from.display().to_string(),
                Style::default().fg(Color::Yellow),
            ),
        ]));
    }
    lines.push(Line::from(vec![Span::styled(
        "[v] view this moment  [d] toggle line diff  [r] restore",
        Style::default().fg(Color::DarkGray),
    )]));
    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width.max(8) as usize),
        Style::default().fg(Color::DarkGray),
    )));

    match &app.detail {
        DetailPayload::Empty => {
            lines.push(Line::from(Span::styled(
                "No detail loaded.",
                Style::default().fg(Color::DarkGray),
            )));
        }
        DetailPayload::Error(msg) => {
            lines.push(Line::from(Span::styled(
                format!("Could not load detail: {msg}"),
                Style::default().fg(Color::Red),
            )));
        }
        DetailPayload::BinaryDiff { size } => {
            lines.push(Line::from(Span::styled(
                format!("Binary note ({size} bytes) — structural and line diffs are unavailable."),
                Style::default().fg(Color::Yellow),
            )));
            lines.push(Line::from(Span::styled(
                "Press [v] to inspect binary metadata or [r] to restore.",
                Style::default().fg(Color::DarkGray),
            )));
        }
        DetailPayload::MomentView(view) => match &view.content {
            NoteContent::Text { text, lossy } => {
                let mut banner = vec![Span::styled(
                    "Viewing this moment",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )];
                if *lossy {
                    banner.push(Span::styled(
                        " [lossy UTF-8]",
                        Style::default().fg(Color::Yellow),
                    ));
                }
                lines.push(Line::from(banner));
                lines.push(Line::from(""));

                if text.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "(empty note)",
                        Style::default().fg(Color::DarkGray),
                    )));
                } else {
                    for (idx, text_line) in text.lines().enumerate() {
                        lines.push(Line::from(vec![
                            Span::styled(
                                format!("{:>4} │ ", idx + 1),
                                Style::default().fg(Color::DarkGray),
                            ),
                            Span::raw(text_line),
                        ]));
                    }
                }
            }
            NoteContent::Binary { size, .. } => {
                lines.push(Line::from(Span::styled(
                    format!("Binary note ({size} bytes) — cannot display as prose."),
                    Style::default().fg(Color::Yellow),
                )));
            }
        },
        DetailPayload::Diff { is_initial, diff } => {
            if *is_initial {
                lines.push(Line::from(Span::styled(
                    "Initial save point for this note.",
                    Style::default().fg(Color::Cyan),
                )));
                lines.push(Line::from(""));
            }
            append_note_diff_lines(&mut lines, diff, app.show_line_diff);
        }
    }

    let p = Paragraph::new(lines)
        .scroll((app.detail_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(p, inner);
}

fn append_note_diff_lines<'a>(lines: &mut Vec<Line<'a>>, diff: &'a NoteDiff, show_line_diff: bool) {
    match diff {
        NoteDiff::Structural(structural) => {
            if !structural.metadata.is_empty() {
                lines.push(section_header("Metadata changes"));
                for change in &structural.metadata {
                    match change {
                        MetadataChange::Added { key, value } => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(Color::Green)),
                                Span::styled(key, Style::default().add_modifier(Modifier::BOLD)),
                                Span::raw(format!(": {value}")),
                            ]));
                        }
                        MetadataChange::Removed { key, value } => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(Color::Red)),
                                Span::styled(key, Style::default().add_modifier(Modifier::BOLD)),
                                Span::raw(format!(": {value}")),
                            ]));
                        }
                        MetadataChange::Changed {
                            key,
                            old_value,
                            new_value,
                        } => {
                            lines.push(Line::from(vec![
                                Span::styled("  ~ ", Style::default().fg(Color::Yellow)),
                                Span::styled(key, Style::default().add_modifier(Modifier::BOLD)),
                                Span::raw(format!(": {old_value} -> {new_value}")),
                            ]));
                        }
                    }
                }
                lines.push(Line::from(""));
            }

            if !structural.headings.is_empty() {
                lines.push(section_header("Headings"));
                for change in &structural.headings {
                    match change {
                        HeadingChange::Added { level, title } => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(Color::Green)),
                                Span::raw(format!("Added H{level}: {title}")),
                            ]));
                        }
                        HeadingChange::Removed { level, title } => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(Color::Red)),
                                Span::raw(format!("Removed H{level}: {title}")),
                            ]));
                        }
                        HeadingChange::Moved {
                            level,
                            title,
                            from_index,
                            to_index,
                        } => {
                            lines.push(Line::from(vec![
                                Span::styled("  ↕ ", Style::default().fg(Color::Cyan)),
                                Span::raw(format!(
                                    "Moved H{level}: {title} (#{} -> #{})",
                                    from_index + 1,
                                    to_index + 1
                                )),
                            ]));
                        }
                        HeadingChange::Renamed {
                            from_level,
                            to_level,
                            from_title,
                            to_title,
                        } => {
                            lines.push(Line::from(vec![
                                Span::styled("  ~ ", Style::default().fg(Color::Yellow)),
                                Span::raw(format!(
                                    "Renamed H{from_level} \"{from_title}\" -> H{to_level} \"{to_title}\""
                                )),
                            ]));
                        }
                    }
                }
                lines.push(Line::from(""));
            }

            if !structural.links.is_empty() {
                lines.push(section_header("Links"));
                for change in &structural.links {
                    match change {
                        LinkChange::Added(info) => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(Color::Green)),
                                Span::raw(format!("@{}({})", info.kind.as_str(), info.target)),
                            ]));
                        }
                        LinkChange::Removed(info) => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(Color::Red)),
                                Span::raw(format!("@{}({})", info.kind.as_str(), info.target)),
                            ]));
                        }
                    }
                }
                lines.push(Line::from(""));
            }

            if !structural.has_structural_changes() {
                if structural.line_diff.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "No content changes in this save point.",
                        Style::default().fg(Color::DarkGray),
                    )));
                    return;
                }
                lines.push(Line::from(Span::styled(
                    format!(
                        "No heading, link, or metadata changes (prose edit: +{} / -{} lines).",
                        structural.line_diff.added_count(),
                        structural.line_diff.removed_count()
                    ),
                    Style::default().fg(Color::Gray),
                )));
                lines.push(Line::from(""));
            }

            if show_line_diff {
                append_line_diff_hunks(lines, &structural.line_diff);
            } else if !structural.line_diff.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!(
                        "Press [d] to expand line diff (+{} / -{} lines).",
                        structural.line_diff.added_count(),
                        structural.line_diff.removed_count()
                    ),
                    Style::default().fg(Color::DarkGray),
                )));
            }
        }
        NoteDiff::Line(line_diff) => {
            if let Some(reason) = &line_diff.fallback_reason {
                lines.push(Line::from(Span::styled(
                    format!("Structural view unavailable ({reason})"),
                    Style::default().fg(Color::Yellow),
                )));
                lines.push(Line::from(""));
            }
            if line_diff.is_empty() {
                lines.push(Line::from(Span::styled(
                    "No content changes in this save point.",
                    Style::default().fg(Color::DarkGray),
                )));
            } else {
                append_line_diff_hunks(lines, line_diff);
            }
        }
    }
}

fn append_line_diff_hunks<'a>(lines: &mut Vec<Line<'a>>, line_diff: &'a LineDiff) {
    lines.push(section_header(&format!(
        "Line diff (+{} / -{})",
        line_diff.added_count(),
        line_diff.removed_count()
    )));
    let hunks = line_diff.hunks(2);
    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        if hunk_idx > 0 {
            lines.push(Line::from(Span::styled(
                "  ...",
                Style::default().fg(Color::DarkGray),
            )));
        }
        for diff_line in *hunk {
            let (prefix, style) = match diff_line.tag {
                LineTag::Added => ("+ ", Style::default().fg(Color::Green)),
                LineTag::Removed => ("- ", Style::default().fg(Color::Red)),
                LineTag::Context => ("  ", Style::default().fg(Color::DarkGray)),
            };
            lines.push(Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(&diff_line.text, style),
            ]));
        }
    }
}

fn draw_trash_view(frame: &mut Frame, area: Rect, app: &App) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(area);

    // Left: Deleted notes list
    let list_focused = app.pane == Pane::TrashList;
    let list_block = pane_block(format!(" Trash ({}) ", app.trash.len()), list_focused);
    let list_inner = list_block.inner(columns[0]);
    frame.render_widget(list_block, columns[0]);

    if app.trash.is_empty() {
        let p = Paragraph::new("Trash is empty — no deleted notes.")
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, list_inner);
    } else {
        let items: Vec<ListItem> = app
            .trash
            .iter()
            .enumerate()
            .map(|(idx, deleted)| {
                let selected = idx == app.selected_trash;
                let cursor = if selected { "> " } else { "  " };
                let rel = format_relative_time(deleted.save_point.timestamp, app.now_unix);
                let abs = format_timestamp(deleted.save_point.timestamp);
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            cursor,
                            if selected && list_focused {
                                Style::default().fg(Color::Cyan)
                            } else {
                                Style::default().fg(Color::DarkGray)
                            },
                        ),
                        Span::styled(
                            deleted.path.display().to_string(),
                            item_title_style(selected, list_focused),
                        ),
                    ]),
                    Line::from(vec![
                        Span::raw("  "),
                        Span::styled(
                            format!("deleted {rel} ({abs}) · {}", deleted.save_point.author),
                            Style::default().fg(Color::DarkGray),
                        ),
                    ]),
                    Line::from(vec![
                        Span::raw("  "),
                        Span::styled(
                            format!(
                                "\"{}\" [{}]",
                                deleted.save_point.summary, deleted.save_point.short_id
                            ),
                            Style::default().fg(Color::Gray),
                        ),
                    ]),
                ])
            })
            .collect();

        let mut state = ListState::default();
        state.select(Some(app.selected_trash));
        frame.render_stateful_widget(List::new(items), list_inner, &mut state);
    }

    // Right: Deleted note preview
    let preview_focused = app.pane == Pane::TrashPreview;
    let preview_block = pane_block(" Deleted Note Preview ", preview_focused);
    let preview_inner = preview_block.inner(columns[1]);
    frame.render_widget(preview_block, columns[1]);

    let Some(deleted) = app.current_trash_note() else {
        let p =
            Paragraph::new("Deleted notes appear here so you can review and restore them safely.")
                .style(Style::default().fg(Color::DarkGray))
                .wrap(Wrap { trim: true });
        frame.render_widget(p, preview_inner);
        return;
    };

    let mut lines = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("Deleted note: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            deleted.path.display().to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Deleted when: ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            format!(
                "{} ({})",
                format_relative_time(deleted.save_point.timestamp, app.now_unix),
                format_timestamp(deleted.save_point.timestamp)
            ),
            Style::default().fg(Color::Cyan),
        ),
    ]));

    if let Some(target) = &app.trash_restore_target {
        lines.push(Line::from(vec![
            Span::styled("Last saved version: ", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(
                "{} · {} [{}]",
                format_relative_time(target.save_point.timestamp, app.now_unix),
                target.save_point.summary,
                target.save_point.short_id
            )),
        ]));
    }
    lines.push(Line::from(Span::styled(
        "Press [Enter] or [r] to restore this note.",
        Style::default().fg(Color::Green),
    )));
    lines.push(Line::from(Span::styled(
        "─".repeat(preview_inner.width.max(8) as usize),
        Style::default().fg(Color::DarkGray),
    )));

    if let Some(view) = &app.trash_preview {
        match &view.content {
            NoteContent::Text { text, .. } => {
                for (idx, line) in text.lines().enumerate() {
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{:>4} │ ", idx + 1),
                            Style::default().fg(Color::DarkGray),
                        ),
                        Span::raw(line),
                    ]));
                }
            }
            NoteContent::Binary { size, .. } => {
                lines.push(Line::from(Span::styled(
                    format!("Binary note ({size} bytes)"),
                    Style::default().fg(Color::Yellow),
                )));
            }
        }
    } else {
        lines.push(Line::from(Span::styled(
            "No earlier version available to preview.",
            Style::default().fg(Color::DarkGray),
        )));
    }

    let p = Paragraph::new(lines)
        .scroll((app.trash_preview_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(p, preview_inner);
}

fn draw_moments_view(frame: &mut Frame, area: Rect, app: &App) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(area);

    // Left: Save points
    let list_focused = app.pane == Pane::MomentsList;
    let list_block = pane_block(
        format!(" Save Points ({}) ", app.moments.len()),
        list_focused,
    );
    let list_inner = list_block.inner(columns[0]);
    frame.render_widget(list_block, columns[0]);

    if app.moments.is_empty() {
        let p = Paragraph::new("No save points yet.\nPress [s] to record a save point.")
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, list_inner);
    } else {
        let items: Vec<ListItem> = app
            .moments
            .iter()
            .enumerate()
            .map(|(idx, sp)| {
                let selected = idx == app.selected_moment_global;
                let cursor = if selected { "> " } else { "  " };
                let rel = format_relative_time(sp.timestamp, app.now_unix);
                ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            cursor,
                            if selected && list_focused {
                                Style::default().fg(Color::Cyan)
                            } else {
                                Style::default().fg(Color::DarkGray)
                            },
                        ),
                        Span::styled(rel, Style::default().fg(Color::Cyan)),
                        Span::styled(
                            format!(" · {} ", sp.author),
                            Style::default().fg(Color::Gray),
                        ),
                        Span::styled(
                            format!("[{}]", sp.short_id),
                            Style::default().fg(Color::DarkGray),
                        ),
                    ]),
                    Line::from(vec![
                        Span::raw("  "),
                        Span::styled(&sp.summary, item_title_style(selected, list_focused)),
                    ]),
                ])
            })
            .collect();

        let mut state = ListState::default();
        state.select(Some(app.selected_moment_global));
        frame.render_stateful_widget(List::new(items), list_inner, &mut state);
    }

    // Right: Changed files
    let files_focused = app.pane == Pane::MomentFiles;
    let files = app.current_moment_files();
    let files_block = pane_block(format!(" Changed Files ({}) ", files.len()), files_focused);
    let files_inner = files_block.inner(columns[1]);
    frame.render_widget(files_block, columns[1]);

    let Some(sp) = app.current_global_moment() else {
        let p = Paragraph::new("Select a save point to see which notes changed.")
            .style(Style::default().fg(Color::DarkGray))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, files_inner);
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(files_inner);

    let header = Paragraph::new(vec![
        Line::from(vec![
            Span::styled("Save point: ", Style::default().fg(Color::DarkGray)),
            Span::styled(&sp.short_id, Style::default().fg(Color::Cyan)),
            Span::styled(
                format!(" · {} · {}", format_timestamp(sp.timestamp), sp.author),
                Style::default().fg(Color::DarkGray),
            ),
        ]),
        Line::from(vec![
            Span::styled("Summary: ", Style::default().fg(Color::DarkGray)),
            Span::raw(&sp.summary),
        ]),
        Line::from(Span::styled(
            "─".repeat(files_inner.width.max(8) as usize),
            Style::default().fg(Color::DarkGray),
        )),
    ]);
    frame.render_widget(header, rows[0]);

    if files.is_empty() {
        let p = Paragraph::new("No file changes recorded for this save point.")
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(p, rows[1]);
        return;
    }

    let file_items: Vec<ListItem> = files
        .iter()
        .enumerate()
        .map(|(idx, cf)| {
            let selected = idx == app.selected_moment_file;
            let cursor = if selected { "> " } else { "  " };
            let (badge, badge_style) = match &cf.kind {
                ChangeKind::Added => ("+ added   ", Style::default().fg(Color::Green)),
                ChangeKind::Modified => ("~ edited  ", Style::default().fg(Color::Yellow)),
                ChangeKind::Deleted => ("- deleted ", Style::default().fg(Color::Red)),
                ChangeKind::Renamed { .. } => ("→ renamed ", Style::default().fg(Color::Cyan)),
            };
            let mut spans = vec![
                Span::styled(
                    cursor,
                    if selected && files_focused {
                        Style::default().fg(Color::Cyan)
                    } else {
                        Style::default().fg(Color::DarkGray)
                    },
                ),
                Span::styled(badge, badge_style),
                Span::styled(
                    cf.path.display().to_string(),
                    item_title_style(selected, files_focused),
                ),
            ];
            if let ChangeKind::Renamed { from } = &cf.kind {
                spans.push(Span::styled(
                    format!(" (from {})", from.display()),
                    Style::default().fg(Color::DarkGray),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_moment_file));
    frame.render_stateful_widget(List::new(file_items), rows[1], &mut state);
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let hints = match app.view {
        View::Notes if app.filter_active => {
            "Type to filter notes · [Enter] Keep filter · [Esc] Clear · [Up/Down] Move"
        }
        View::Notes => {
            "[1-3] Views · [h/l/Tab] Panes · [j/k] Move · [/] Filter · [v] View moment · [d] Line diff · [r] Restore · [s] Save · [?] Help · [q] Quit"
        }
        View::Trash => {
            "[1-3] Views · [h/l/Tab] Panes · [j/k] Move · [Enter/r] Restore note · [s] Save · [?] Help · [q] Quit"
        }
        View::Moments => {
            "[1-3] Views · [h/l/Tab] Panes · [j/k] Move · [Enter] Open note · [s] Save · [?] Help · [q] Quit"
        }
    };

    let status_line = match &app.status {
        Some(status) => {
            let (prefix, style) = match status.kind {
                StatusKind::Info => ("ℹ ", Style::default().fg(Color::Cyan)),
                StatusKind::Success => ("✓ ", Style::default().fg(Color::Green)),
                StatusKind::Error => (
                    "! ",
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                ),
            };
            Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(&status.text, style),
            ])
        }
        None => Line::from(Span::styled(
            format!(
                "Ready · {} notes · {} save points · {} in trash",
                app.notes.len(),
                app.moments.len(),
                app.trash.len()
            ),
            Style::default().fg(Color::DarkGray),
        )),
    };

    let lines = vec![
        Line::from(Span::styled(hints, Style::default().fg(Color::DarkGray))),
        status_line,
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_dialog(frame: &mut Frame, area: Rect, app: &App, dialog: &Dialog) {
    match dialog {
        Dialog::ConfirmRestore(target) => {
            draw_confirm_restore_dialog(frame, area, app, target);
        }
        Dialog::SavePrompt { input, error } => {
            draw_save_prompt_dialog(frame, area, input, error.as_deref());
        }
        Dialog::Help => draw_help_dialog(frame, area),
    }
}

fn draw_confirm_restore_dialog(frame: &mut Frame, area: Rect, app: &App, target: &RestoreTarget) {
    let modal = centered_rect(76, 45, area);
    frame.render_widget(Clear, modal);

    let rel = format_relative_time(target.save_point.timestamp, app.now_unix);
    let abs = format_timestamp(target.save_point.timestamp);
    let heading = if target.from_trash {
        "Restore deleted note?"
    } else {
        "Restore note to this moment?"
    };

    let lines = vec![
        Line::from(Span::styled(
            heading,
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("Note: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                target.path.display().to_string(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Save point: ", Style::default().fg(Color::DarkGray)),
            Span::styled(
                format!("{} ({rel}, {abs})", target.save_point.short_id),
                Style::default().fg(Color::Cyan),
            ),
        ]),
        Line::from(vec![
            Span::styled("Summary: ", Style::default().fg(Color::DarkGray)),
            Span::raw(&target.save_point.summary),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Restoring writes this version back and records a new save point.",
            Style::default().fg(Color::White),
        )),
        Line::from(Span::styled(
            "Nothing in your history is erased or overwritten.",
            Style::default().fg(Color::Green),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "[y / Enter] ",
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("Restore & record save point    "),
            Span::styled(
                "[n / Esc] ",
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("Cancel"),
        ]),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow))
        .title(" Confirm Restore ");
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        modal,
    );
}

fn draw_save_prompt_dialog(frame: &mut Frame, area: Rect, input: &str, error: Option<&str>) {
    let modal = centered_rect(68, 32, area);
    frame.render_widget(Clear, modal);

    let mut lines = vec![
        Line::from(Span::styled(
            "Record a new save point for your current vault changes.",
            Style::default().fg(Color::Gray),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "Message: ",
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(input, Style::default().fg(Color::White)),
            Span::styled("█", Style::default().fg(Color::Cyan)),
        ]),
        Line::from(""),
    ];

    if let Some(err) = error {
        lines.push(Line::from(Span::styled(
            format!("! {err}"),
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
    }

    lines.push(Line::from(vec![
        Span::styled(
            "[Enter] ",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("Save    "),
        Span::styled(
            "[Esc] ",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("Cancel"),
    ]));

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" New Save Point ");
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        modal,
    );
}

fn draw_help_dialog(frame: &mut Frame, area: Rect) {
    let modal = centered_rect(76, 72, area);
    frame.render_widget(Clear, modal);

    let help_row = |keys: &'static str, desc: &'static str| -> Line<'static> {
        Line::from(vec![
            Span::styled(
                format!("  {keys:<16}"),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(desc),
        ])
    };

    let lines = vec![
        Line::from(Span::styled(
            "Navigation & Views",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        help_row("1 / 2 / 3", "Switch between Notes, Trash, and Moments"),
        help_row("h / l / Left/Right", "Move focus between panes"),
        help_row(
            "Tab / Shift+Tab",
            "Cycle focus across panes in the active view",
        ),
        help_row(
            "j / k / Up/Down",
            "Move selection or scroll the focused preview",
        ),
        help_row("PageUp / PageDown", "Scroll detail or preview faster"),
        help_row("g / Home", "Jump to top of the current list or preview"),
        help_row("Enter", "Open selected pane item or restore from Trash"),
        Line::from(""),
        Line::from(Span::styled(
            "Notes, Save Points & Restore",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
        help_row("/", "Filter notes incrementally (Esc clears)"),
        help_row("v", "Toggle 'view this moment' (full note vs diff)"),
        help_row("d", "Expand or collapse line-by-line diff"),
        help_row("r", "Restore selected moment (records a new save point)"),
        help_row("s", "Record a new save point with a short message"),
        help_row("R", "Refresh vault history"),
        help_row("?", "Show or close this help overlay"),
        help_row("q / Esc / Ctrl-C", "Close dialog/filter or quit"),
        Line::from(""),
        Line::from(Span::styled(
            "Note-taker terms: every change is stored as a 'save point'; 'view this moment' reads a note as it was then; 'restore' brings back an older version as a new save point without erasing history.",
            Style::default().fg(Color::Gray),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "Press [?], [Esc], or [q] to close.",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Help — sisho-history ");
    frame.render_widget(
        Paragraph::new(lines).block(block).wrap(Wrap { trim: true }),
        modal,
    );
}

fn pane_block(title: impl Into<String>, focused: bool) -> Block<'static> {
    let border_style = if focused {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let title_style = if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    };
    Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(title.into())
        .title_style(title_style)
}

fn item_title_style(selected: bool, focused: bool) -> Style {
    if selected && focused {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else if selected {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    }
}

fn section_header(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        title.to_owned(),
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    ))
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
