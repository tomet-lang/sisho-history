//! Ratatui rendering for `sisho-history`.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{List, ListItem, ListState, Paragraph, Wrap},
};
use sisho_history_core::{
    ChangeKind, HeadingChange, LineDiff, LineTag, LinkChange, MetadataChange, NoteContent,
    NoteDiff, format_relative_time, format_timestamp,
};
use sisho_tui::{
    FooterBar, HeaderBar, HelpRow, HelpSection, ModalFrame, ShellLayout,
    StatusKind as TuiStatusKind, StatusLine, TabItem, Theme, draw_help_modal, draw_switcher_modal,
};

use crate::app::{
    App, DetailMode, DetailPayload, Dialog, Pane, RestoreTarget, StatusKind, View,
    build_switcher_items,
};

/// Renders the complete `sisho-history` interface into `frame`.
pub fn draw(frame: &mut Frame, app: &App) {
    let theme = Theme::sisho();
    let shell = ShellLayout::split(frame.area());

    let context = app.vault_root().display().to_string();
    HeaderBar::new("sisho-history")
        .context(context)
        .tabs([
            TabItem::new("1", "Notes", app.view == View::Notes),
            TabItem::new("2", "Trash", app.view == View::Trash).badge(app.trash.len()),
            TabItem::new("3", "Moments", app.view == View::Moments).badge(app.moments.len()),
        ])
        .render(frame, shell.header, &theme);

    match app.view {
        View::Notes => draw_notes_view(frame, shell.body, app, &theme),
        View::Trash => draw_trash_view(frame, shell.body, app, &theme),
        View::Moments => draw_moments_view(frame, shell.body, app, &theme),
    }

    draw_footer(frame, shell.footer, app, &theme);

    if app.switcher.is_open
        && let Some(ctx) = &app.switch_context
    {
        let items = build_switcher_items(ctx);
        draw_switcher_modal(frame, frame.area(), &items, &app.switcher, &theme);
    } else if let Some(dialog) = &app.dialog {
        draw_dialog(frame, frame.area(), app, dialog, &theme);
    }
}

fn draw_notes_view(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(26),
            Constraint::Percentage(30),
            Constraint::Percentage(44),
        ])
        .split(area);

    draw_notes_pane(frame, columns[0], app, theme);
    draw_timeline_pane(frame, columns[1], app, theme);
    draw_detail_pane(frame, columns[2], app, theme);
}

fn draw_notes_pane(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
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

    let block = theme.pane_block(title, focused);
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
                        .fg(theme.warning)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(&app.note_filter, Style::default().fg(Color::White)),
                Span::styled("█", Style::default().fg(theme.primary)),
            ])
        } else {
            Line::from(vec![
                Span::styled("Filter: ", Style::default().fg(theme.muted)),
                Span::styled(&app.note_filter, Style::default().fg(theme.warning)),
                Span::styled(" (Esc clear)", Style::default().fg(theme.muted)),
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
            .style(Style::default().fg(theme.muted))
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
            let rel = format_relative_time(note.last_touched.timestamp, app.now_unix);
            let kind_label = match &note.last_change {
                ChangeKind::Added => "created",
                ChangeKind::Modified => "edited",
                ChangeKind::Renamed { .. } => "renamed",
                ChangeKind::Deleted => "deleted",
            };

            ListItem::new(vec![
                Line::from(vec![
                    cursor_span(selected, focused, theme),
                    Span::styled(
                        note.path.display().to_string(),
                        item_title_style(selected, focused),
                    ),
                ]),
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        format!("{rel} · {kind_label}"),
                        Style::default().fg(theme.muted),
                    ),
                ]),
            ])
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_note));
    frame.render_stateful_widget(List::new(items), list_area, &mut state);
}

fn draw_timeline_pane(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let focused = app.pane == Pane::Timeline;
    let title = match app.current_note() {
        Some(_) => format!(" Timeline ({}) ", app.timeline.len()),
        None => " Timeline ".to_owned(),
    };
    let block = theme.pane_block(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.timeline.is_empty() {
        let msg = if app.current_note().is_none() {
            "Select a note to see its timeline."
        } else {
            "No save points found for this note."
        };
        let p = Paragraph::new(msg)
            .style(Style::default().fg(theme.muted))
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
            let rel = format_relative_time(moment.save_point.timestamp, app.now_unix);
            let mut lines = vec![
                Line::from(vec![
                    cursor_span(selected, focused, theme),
                    Span::styled(rel, Style::default().fg(theme.secondary)),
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

fn draw_detail_pane(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let focused = app.pane == Pane::Detail;
    let title = match app.detail_mode {
        DetailMode::ViewMoment => " Detail — View This Moment ",
        DetailMode::Diff if app.show_line_diff => " Detail — Diff + Lines ",
        DetailMode::Diff => " Detail — Structural Diff ",
    };

    let block = theme.pane_block(title, focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let Some(moment) = app.current_timeline_moment() else {
        let p = Paragraph::new("Select a save point in the timeline to inspect changes or view the note at that moment.")
            .style(Style::default().fg(theme.muted))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, inner);
        return;
    };

    let mut lines = Vec::new();
    let rel = format_relative_time(moment.save_point.timestamp, app.now_unix);
    let abs = format_timestamp(moment.save_point.timestamp);

    lines.push(Line::from(vec![
        Span::styled("Note: ", Style::default().fg(theme.muted)),
        Span::styled(
            moment.path.display().to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  [{}]", moment.save_point.short_id),
            Style::default().fg(theme.muted),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("When: ", Style::default().fg(theme.muted)),
        Span::styled(rel, Style::default().fg(theme.secondary)),
        Span::styled(format!(" ({abs})"), Style::default().fg(theme.muted)),
        Span::styled(
            format!(" · {}", moment.save_point.author),
            Style::default().fg(Color::Gray),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Save point: ", Style::default().fg(theme.muted)),
        Span::raw(&moment.save_point.summary),
    ]));
    if let Some(from) = &moment.renamed_from {
        lines.push(Line::from(vec![
            Span::styled("Renamed from: ", Style::default().fg(theme.warning)),
            Span::styled(
                from.display().to_string(),
                Style::default().fg(theme.warning),
            ),
        ]));
    }
    lines.push(Line::from(vec![Span::styled(
        "[v] view this moment  [d] toggle line diff  [r] restore",
        Style::default().fg(theme.muted),
    )]));
    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width.max(8) as usize),
        Style::default().fg(theme.muted),
    )));

    match &app.detail {
        DetailPayload::Empty => {
            lines.push(Line::from(Span::styled(
                "No detail loaded.",
                Style::default().fg(theme.muted),
            )));
        }
        DetailPayload::Error(msg) => {
            lines.push(Line::from(Span::styled(
                format!("Could not load detail: {msg}"),
                Style::default().fg(theme.error),
            )));
        }
        DetailPayload::BinaryDiff { size } => {
            lines.push(Line::from(Span::styled(
                format!("Binary note ({size} bytes) — structural and line diffs are unavailable."),
                Style::default().fg(theme.warning),
            )));
            lines.push(Line::from(Span::styled(
                "Press [v] to inspect binary metadata or [r] to restore.",
                Style::default().fg(theme.muted),
            )));
        }
        DetailPayload::MomentView(view) => match &view.content {
            NoteContent::Text { text, lossy } => {
                let mut banner = vec![Span::styled(
                    "Viewing this moment",
                    Style::default()
                        .fg(theme.primary)
                        .add_modifier(Modifier::BOLD),
                )];
                if *lossy {
                    banner.push(Span::styled(
                        " [lossy UTF-8]",
                        Style::default().fg(theme.warning),
                    ));
                }
                lines.push(Line::from(banner));
                lines.push(Line::from(""));

                if text.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "(empty note)",
                        Style::default().fg(theme.muted),
                    )));
                } else {
                    for (idx, text_line) in text.lines().enumerate() {
                        lines.push(Line::from(vec![
                            Span::styled(
                                format!("{:>4} │ ", idx + 1),
                                Style::default().fg(theme.muted),
                            ),
                            Span::raw(text_line),
                        ]));
                    }
                }
            }
            NoteContent::Binary { size, .. } => {
                lines.push(Line::from(Span::styled(
                    format!("Binary note ({size} bytes) — cannot display as prose."),
                    Style::default().fg(theme.warning),
                )));
            }
        },
        DetailPayload::Diff { is_initial, diff } => {
            if *is_initial {
                lines.push(Line::from(Span::styled(
                    "Initial save point for this note.",
                    Style::default().fg(theme.secondary),
                )));
                lines.push(Line::from(""));
            }
            append_note_diff_lines(&mut lines, diff, app.show_line_diff, theme);
        }
    }

    let p = Paragraph::new(lines)
        .scroll((app.detail_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(p, inner);
}

fn append_note_diff_lines<'a>(
    lines: &mut Vec<Line<'a>>,
    diff: &'a NoteDiff,
    show_line_diff: bool,
    theme: &Theme,
) {
    match diff {
        NoteDiff::Structural(structural) => {
            if !structural.metadata.is_empty() {
                lines.push(section_header("Metadata changes", theme));
                for change in &structural.metadata {
                    match change {
                        MetadataChange::Added { key, value } => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(theme.success)),
                                Span::styled(key, Style::default().add_modifier(Modifier::BOLD)),
                                Span::raw(format!(": {value}")),
                            ]));
                        }
                        MetadataChange::Removed { key, value } => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(theme.error)),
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
                                Span::styled("  ~ ", Style::default().fg(theme.warning)),
                                Span::styled(key, Style::default().add_modifier(Modifier::BOLD)),
                                Span::raw(format!(": {old_value} -> {new_value}")),
                            ]));
                        }
                    }
                }
                lines.push(Line::from(""));
            }

            if !structural.headings.is_empty() {
                lines.push(section_header("Headings", theme));
                for change in &structural.headings {
                    match change {
                        HeadingChange::Added { level, title } => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(theme.success)),
                                Span::raw(format!("Added H{level}: {title}")),
                            ]));
                        }
                        HeadingChange::Removed { level, title } => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(theme.error)),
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
                                Span::styled("  ↕ ", Style::default().fg(theme.secondary)),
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
                                Span::styled("  ~ ", Style::default().fg(theme.warning)),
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
                lines.push(section_header("Links", theme));
                for change in &structural.links {
                    match change {
                        LinkChange::Added(info) => {
                            lines.push(Line::from(vec![
                                Span::styled("  + ", Style::default().fg(theme.success)),
                                Span::raw(format!("@{}({})", info.kind.as_str(), info.target)),
                            ]));
                        }
                        LinkChange::Removed(info) => {
                            lines.push(Line::from(vec![
                                Span::styled("  - ", Style::default().fg(theme.error)),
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
                        Style::default().fg(theme.muted),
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
                append_line_diff_hunks(lines, &structural.line_diff, theme);
            } else if !structural.line_diff.is_empty() {
                lines.push(Line::from(Span::styled(
                    format!(
                        "Press [d] to expand line diff (+{} / -{} lines).",
                        structural.line_diff.added_count(),
                        structural.line_diff.removed_count()
                    ),
                    Style::default().fg(theme.muted),
                )));
            }
        }
        NoteDiff::Line(line_diff) => {
            if let Some(reason) = &line_diff.fallback_reason {
                lines.push(Line::from(Span::styled(
                    format!("Structural view unavailable ({reason})"),
                    Style::default().fg(theme.warning),
                )));
                lines.push(Line::from(""));
            }
            if line_diff.is_empty() {
                lines.push(Line::from(Span::styled(
                    "No content changes in this save point.",
                    Style::default().fg(theme.muted),
                )));
            } else {
                append_line_diff_hunks(lines, line_diff, theme);
            }
        }
    }
}

fn append_line_diff_hunks<'a>(lines: &mut Vec<Line<'a>>, line_diff: &'a LineDiff, theme: &Theme) {
    lines.push(section_header(
        &format!(
            "Line diff (+{} / -{})",
            line_diff.added_count(),
            line_diff.removed_count()
        ),
        theme,
    ));
    let hunks = line_diff.hunks(2);
    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        if hunk_idx > 0 {
            lines.push(Line::from(Span::styled(
                "  ...",
                Style::default().fg(theme.muted),
            )));
        }
        for diff_line in *hunk {
            let (prefix, style) = match diff_line.tag {
                LineTag::Added => ("+ ", Style::default().fg(theme.success)),
                LineTag::Removed => ("- ", Style::default().fg(theme.error)),
                LineTag::Context => ("  ", Style::default().fg(theme.muted)),
            };
            lines.push(Line::from(vec![
                Span::styled(prefix, style),
                Span::styled(&diff_line.text, style),
            ]));
        }
    }
}

fn draw_trash_view(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(area);

    // Left: Deleted notes list
    let list_focused = app.pane == Pane::TrashList;
    let list_block = theme.pane_block(format!(" Trash ({}) ", app.trash.len()), list_focused);
    let list_inner = list_block.inner(columns[0]);
    frame.render_widget(list_block, columns[0]);

    if app.trash.is_empty() {
        let p = Paragraph::new("Trash is empty — no deleted notes.")
            .style(Style::default().fg(theme.muted))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, list_inner);
    } else {
        let items: Vec<ListItem> = app
            .trash
            .iter()
            .enumerate()
            .map(|(idx, deleted)| {
                let selected = idx == app.selected_trash;
                let rel = format_relative_time(deleted.save_point.timestamp, app.now_unix);
                let abs = format_timestamp(deleted.save_point.timestamp);
                ListItem::new(vec![
                    Line::from(vec![
                        cursor_span(selected, list_focused, theme),
                        Span::styled(
                            deleted.path.display().to_string(),
                            item_title_style(selected, list_focused),
                        ),
                    ]),
                    Line::from(vec![
                        Span::raw("  "),
                        Span::styled(
                            format!("deleted {rel} ({abs}) · {}", deleted.save_point.author),
                            Style::default().fg(theme.muted),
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
    let preview_block = theme.pane_block(" Deleted Note Preview ", preview_focused);
    let preview_inner = preview_block.inner(columns[1]);
    frame.render_widget(preview_block, columns[1]);

    let Some(deleted) = app.current_trash_note() else {
        let p =
            Paragraph::new("Deleted notes appear here so you can review and restore them safely.")
                .style(Style::default().fg(theme.muted))
                .wrap(Wrap { trim: true });
        frame.render_widget(p, preview_inner);
        return;
    };

    let mut lines = Vec::new();
    lines.push(Line::from(vec![
        Span::styled("Deleted note: ", Style::default().fg(theme.muted)),
        Span::styled(
            deleted.path.display().to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Deleted when: ", Style::default().fg(theme.muted)),
        Span::styled(
            format!(
                "{} ({})",
                format_relative_time(deleted.save_point.timestamp, app.now_unix),
                format_timestamp(deleted.save_point.timestamp)
            ),
            Style::default().fg(theme.secondary),
        ),
    ]));

    if let Some(target) = &app.trash_restore_target {
        lines.push(Line::from(vec![
            Span::styled("Last saved version: ", Style::default().fg(theme.muted)),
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
        Style::default().fg(theme.success),
    )));
    lines.push(Line::from(Span::styled(
        "─".repeat(preview_inner.width.max(8) as usize),
        Style::default().fg(theme.muted),
    )));

    if let Some(view) = &app.trash_preview {
        match &view.content {
            NoteContent::Text { text, .. } => {
                for (idx, line) in text.lines().enumerate() {
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{:>4} │ ", idx + 1),
                            Style::default().fg(theme.muted),
                        ),
                        Span::raw(line),
                    ]));
                }
            }
            NoteContent::Binary { size, .. } => {
                lines.push(Line::from(Span::styled(
                    format!("Binary note ({size} bytes)"),
                    Style::default().fg(theme.warning),
                )));
            }
        }
    } else {
        lines.push(Line::from(Span::styled(
            "No earlier version available to preview.",
            Style::default().fg(theme.muted),
        )));
    }

    let p = Paragraph::new(lines)
        .scroll((app.trash_preview_scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(p, preview_inner);
}

fn draw_moments_view(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(48), Constraint::Percentage(52)])
        .split(area);

    // Left: Save points
    let list_focused = app.pane == Pane::MomentsList;
    let list_block = theme.pane_block(
        format!(" Save Points ({}) ", app.moments.len()),
        list_focused,
    );
    let list_inner = list_block.inner(columns[0]);
    frame.render_widget(list_block, columns[0]);

    if app.moments.is_empty() {
        let p = Paragraph::new("No save points yet.\nPress [s] to record a save point.")
            .style(Style::default().fg(theme.muted))
            .wrap(Wrap { trim: true });
        frame.render_widget(p, list_inner);
    } else {
        let items: Vec<ListItem> = app
            .moments
            .iter()
            .enumerate()
            .map(|(idx, sp)| {
                let selected = idx == app.selected_moment_global;
                let rel = format_relative_time(sp.timestamp, app.now_unix);
                ListItem::new(vec![
                    Line::from(vec![
                        cursor_span(selected, list_focused, theme),
                        Span::styled(rel, Style::default().fg(theme.secondary)),
                        Span::styled(
                            format!(" · {} ", sp.author),
                            Style::default().fg(Color::Gray),
                        ),
                        Span::styled(
                            format!("[{}]", sp.short_id),
                            Style::default().fg(theme.muted),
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
    let files_block = theme.pane_block(format!(" Changed Files ({}) ", files.len()), files_focused);
    let files_inner = files_block.inner(columns[1]);
    frame.render_widget(files_block, columns[1]);

    let Some(sp) = app.current_global_moment() else {
        let p = Paragraph::new("Select a save point to see which notes changed.")
            .style(Style::default().fg(theme.muted))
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
            Span::styled("Save point: ", Style::default().fg(theme.muted)),
            Span::styled(&sp.short_id, Style::default().fg(theme.secondary)),
            Span::styled(
                format!(" · {} · {}", format_timestamp(sp.timestamp), sp.author),
                Style::default().fg(theme.muted),
            ),
        ]),
        Line::from(vec![
            Span::styled("Summary: ", Style::default().fg(theme.muted)),
            Span::raw(&sp.summary),
        ]),
        Line::from(Span::styled(
            "─".repeat(files_inner.width.max(8) as usize),
            Style::default().fg(theme.muted),
        )),
    ]);
    frame.render_widget(header, rows[0]);

    if files.is_empty() {
        let p = Paragraph::new("No file changes recorded for this save point.")
            .style(Style::default().fg(theme.muted));
        frame.render_widget(p, rows[1]);
        return;
    }

    let file_items: Vec<ListItem> = files
        .iter()
        .enumerate()
        .map(|(idx, cf)| {
            let selected = idx == app.selected_moment_file;
            let (badge, badge_style) = match &cf.kind {
                ChangeKind::Added => ("+ added   ", Style::default().fg(theme.success)),
                ChangeKind::Modified => ("~ edited  ", Style::default().fg(theme.warning)),
                ChangeKind::Deleted => ("- deleted ", Style::default().fg(theme.error)),
                ChangeKind::Renamed { .. } => ("→ renamed ", Style::default().fg(theme.secondary)),
            };
            let mut spans = vec![
                cursor_span(selected, files_focused, theme),
                Span::styled(badge, badge_style),
                Span::styled(
                    cf.path.display().to_string(),
                    item_title_style(selected, files_focused),
                ),
            ];
            if let ChangeKind::Renamed { from } = &cf.kind {
                spans.push(Span::styled(
                    format!(" (from {})", from.display()),
                    Style::default().fg(theme.muted),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let mut state = ListState::default();
    state.select(Some(app.selected_moment_file));
    frame.render_stateful_widget(List::new(file_items), rows[1], &mut state);
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let base_hints = match app.view {
        View::Notes if app.filter_active => {
            "Type to filter notes · [Enter] Keep filter · [Esc] Clear · [Up/Down] Move"
        }
        View::Notes => {
            "[1-3/Tab] Views · [h/l] Panes · [j/k] Move · [/] Filter · [v] View moment · [d] Line diff · [r] Restore · [s] Save · [?] Help · [q] Quit"
        }
        View::Trash => {
            "[1-3/Tab] Views · [h/l] Panes · [j/k] Move · [Enter/r] Restore note · [s] Save · [?] Help · [q] Quit"
        }
        View::Moments => {
            "[1-3/Tab] Views · [h/l] Panes · [j/k] Move · [Enter] Open note · [s] Save · [?] Help · [q] Quit"
        }
    };
    let hints = if !app.filter_active && app.switch_context.is_some() {
        format!("{base_hints} · [x] Switch")
    } else {
        base_hints.to_owned()
    };

    let status = app.status.as_ref().map(|status| {
        let kind = match status.kind {
            StatusKind::Info => TuiStatusKind::Info,
            StatusKind::Success => TuiStatusKind::Success,
            StatusKind::Error => TuiStatusKind::Error,
        };
        StatusLine::new(kind, status.text.as_str())
    });

    let summary = format!(
        "Ready · {} notes · {} save points · {} in trash",
        app.notes.len(),
        app.moments.len(),
        app.trash.len()
    );

    FooterBar::new()
        .hint_text(hints)
        .status(status)
        .summary(summary)
        .render(frame, area, theme);
}

fn draw_dialog(frame: &mut Frame, area: Rect, app: &App, dialog: &Dialog, theme: &Theme) {
    match dialog {
        Dialog::ConfirmRestore(target) => {
            draw_confirm_restore_dialog(frame, area, app, target, theme);
        }
        Dialog::SavePrompt { input, error } => {
            draw_save_prompt_dialog(frame, area, input, error.as_deref(), theme);
        }
        Dialog::Help => draw_help_dialog(frame, area, theme),
    }
}

fn draw_confirm_restore_dialog(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    target: &RestoreTarget,
    theme: &Theme,
) {
    let inner = ModalFrame::new(" Confirm Restore ", 76, 45)
        .border_color(theme.warning)
        .render(frame, area, theme);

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
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("Note: ", Style::default().fg(theme.muted)),
            Span::styled(
                target.path.display().to_string(),
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Save point: ", Style::default().fg(theme.muted)),
            Span::styled(
                format!("{} ({rel}, {abs})", target.save_point.short_id),
                Style::default().fg(theme.secondary),
            ),
        ]),
        Line::from(vec![
            Span::styled("Summary: ", Style::default().fg(theme.muted)),
            Span::raw(&target.save_point.summary),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Restoring writes this version back and records a new save point.",
            Style::default().fg(Color::White),
        )),
        Line::from(Span::styled(
            "Nothing in your history is erased or overwritten.",
            Style::default().fg(theme.success),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "[y / Enter] ",
                Style::default()
                    .fg(theme.success)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("Restore & record save point    "),
            Span::styled(
                "[n / Esc] ",
                Style::default()
                    .fg(theme.warning)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("Cancel"),
        ]),
    ];

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_save_prompt_dialog(
    frame: &mut Frame,
    area: Rect,
    input: &str,
    error: Option<&str>,
    theme: &Theme,
) {
    let inner = ModalFrame::new(" New Save Point ", 68, 32).render(frame, area, theme);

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
                    .fg(theme.primary)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(input, Style::default().fg(Color::White)),
            Span::styled("█", Style::default().fg(theme.primary)),
        ]),
        Line::from(""),
    ];

    if let Some(err) = error {
        lines.push(Line::from(Span::styled(
            format!("! {err}"),
            Style::default()
                .fg(theme.error)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
    }

    lines.push(Line::from(vec![
        Span::styled(
            "[Enter] ",
            Style::default()
                .fg(theme.success)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("Save    "),
        Span::styled(
            "[Esc] ",
            Style::default()
                .fg(theme.warning)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("Cancel"),
    ]));

    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_help_dialog(frame: &mut Frame, area: Rect, theme: &Theme) {
    let sections = [
        HelpSection::new(
            "Navigation & Views",
            [
                HelpRow::new(
                    "1 / 2 / 3 / Tab",
                    "Switch or cycle between Notes, Trash, and Moments",
                ),
                HelpRow::new("h / l / ← / →", "Move focus between panes"),
                HelpRow::new(
                    "j / k / Up/Down",
                    "Move selection or scroll the focused preview",
                ),
                HelpRow::new("PageUp / PageDown", "Scroll detail or preview faster"),
                HelpRow::new("g / Home", "Jump to top of the current list or preview"),
                HelpRow::new("Enter", "Open selected pane item or restore from Trash"),
            ],
        ),
        HelpSection::new(
            "Notes, Save Points & Restore",
            [
                HelpRow::new("/", "Filter notes incrementally (Esc clears)"),
                HelpRow::new("v", "Toggle 'view this moment' (full note vs diff)"),
                HelpRow::new("d", "Expand or collapse line-by-line diff"),
                HelpRow::new("r", "Restore selected moment (records a new save point)"),
                HelpRow::new("s", "Record a new save point with a short message"),
                HelpRow::new("R", "Refresh vault history"),
                HelpRow::new("?", "Show or close this help overlay"),
                HelpRow::new("q / Esc / Ctrl-C", "Close dialog/filter or quit"),
            ],
        ),
    ];

    draw_help_modal(
        frame,
        area,
        " Help — sisho-history ",
        &sections,
        Some(
            "Note-taker terms: every change is a 'save point'; 'view this moment' reads a note as it was then; 'restore' records a new save point. Press [?], [Esc], or [q] to close.",
        ),
        theme,
    );
}

fn cursor_span(selected: bool, focused: bool, theme: &Theme) -> Span<'static> {
    let cursor = if selected { "> " } else { "  " };
    let color = if selected && focused {
        theme.primary
    } else {
        theme.muted
    };
    Span::styled(cursor, Style::default().fg(color))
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

fn section_header(title: &str, theme: &Theme) -> Line<'static> {
    Line::from(Span::styled(
        title.to_owned(),
        Style::default()
            .fg(theme.warning)
            .add_modifier(Modifier::BOLD),
    ))
}
