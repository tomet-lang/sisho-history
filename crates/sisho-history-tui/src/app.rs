//! Pure state machine and action transitions for the `sisho-history` TUI.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use sisho_history_core::{
    ChangeKind, ChangedFile, DeletedNote, History, NoteContent, NoteDiff, NoteMoment, NoteView,
    SavePoint, now_unix,
};
use sisho_sdk::{SwitchContext, read_switch_context, write_switch_choice};
use sisho_tui::{SwitcherItem, SwitcherState};

const RECENT_SCAN_LIMIT: usize = 100;
const MOMENTS_LIMIT: usize = 200;

/// Top-level screens in the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// Note-centred view: Notes list, Timeline of selected note, and Detail pane.
    #[default]
    Notes,
    /// Deleted notes that have not been restored yet.
    Trash,
    /// Vault-wide save points with their changed files.
    Moments,
}

/// Focusable panes across all top-level views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    /// Filtered list of recently touched notes.
    #[default]
    NotesList,
    /// Save-point timeline of the selected note.
    Timeline,
    /// Structural diff / line diff / moment view for the selected moment.
    Detail,
    /// List of deleted notes in Trash.
    TrashList,
    /// Last saved content preview of the selected deleted note.
    TrashPreview,
    /// Vault-wide save points list.
    MomentsList,
    /// Files changed in the selected vault-wide save point.
    MomentFiles,
}

/// Display mode for the Detail pane in [`View::Notes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DetailMode {
    /// Show structural diff (expandable to line diff).
    #[default]
    Diff,
    /// Show the full decoded content of the note at the selected moment.
    ViewMoment,
}

/// Content prepared for the Detail pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailPayload {
    /// No moment is currently selected.
    Empty,
    /// Computed diff (against the previous moment or an empty initial note).
    Diff {
        /// `true` when this moment is the earliest recorded save point for the note.
        is_initial: bool,
        /// Structural or line-based diff.
        diff: NoteDiff,
    },
    /// The note is binary at either version and cannot be diffed as text.
    BinaryDiff {
        /// Byte size of the binary payload.
        size: usize,
    },
    /// Full content for "view this moment".
    MomentView(NoteView),
    /// Friendly error message if reading or diffing failed.
    Error(String),
}

/// Summary of a note derived from recent vault-wide save points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentNote {
    /// Current vault-relative path of the note.
    pub path: PathBuf,
    /// Most recent save point that touched this note.
    pub last_touched: SavePoint,
    /// Kind of change in `last_touched`.
    pub last_change: ChangeKind,
}

/// Target for a pending restore confirmation dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreTarget {
    /// Vault-relative path to restore.
    pub path: PathBuf,
    /// Save point whose content will be restored.
    pub save_point: SavePoint,
    /// `true` when restoring a deleted note from Trash.
    pub from_trash: bool,
}

/// Modal dialog or overlay currently open above the main workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// Confirmation prompt explaining non-destructive restore-then-save.
    ConfirmRestore(RestoreTarget),
    /// One-line prompt for recording a new save point.
    SavePrompt {
        /// Current message text entered by the user.
        input: String,
        /// Optional inline validation error (for example on empty message).
        error: Option<String>,
    },
    /// Keybinding and vocabulary help overlay.
    Help,
}

/// Severity of the status bar message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    /// Informational status.
    Info,
    /// Completed action.
    Success,
    /// Non-fatal operational or validation error.
    Error,
}

/// Message shown in the bottom status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    /// Severity level for styling.
    pub kind: StatusKind,
    /// Human-readable status text.
    pub text: String,
}

impl StatusMessage {
    /// Creates an informational status message.
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Info,
            text: text.into(),
        }
    }

    /// Creates a success status message.
    pub fn success(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Success,
            text: text.into(),
        }
    }

    /// Creates an error status message.
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Error,
            text: text.into(),
        }
    }
}

/// High-level user intents applied to [`App`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Quit the TUI immediately.
    Quit,
    /// Close an open dialog, cancel/clear filter, or quit if at top level.
    EscapeOrQuit,
    /// Switch to a top-level view (`1`, `2`, `3`).
    SelectView(View),
    /// Cycle to the next top-level view (`Tab`).
    NextView,
    /// Cycle to the previous top-level view (`Shift+Tab`).
    PrevView,
    /// Move focus to the next pane in the current view (`l` / `Right`).
    NextPane,
    /// Move focus to the previous pane in the current view (`h` / `Left`).
    PrevPane,
    /// Move selection up (or scroll up when a preview/detail pane is focused).
    MoveUp,
    /// Move selection down (or scroll down when a preview/detail pane is focused).
    MoveDown,
    /// Scroll the active detail/preview pane up by a page.
    PageUp,
    /// Scroll the active detail/preview pane down by a page.
    PageDown,
    /// Jump to the top of the current list or preview.
    JumpTop,
    /// Activate the current selection (`Enter`).
    Activate,
    /// Toggle between structural diff and full note view (`v`).
    ToggleViewMoment,
    /// Expand or collapse line-by-line diff in diff mode (`d`).
    ToggleLineDiff,
    /// Begin incremental filter input in the Notes list (`/`).
    StartFilter,
    /// Open the restore confirmation dialog (`r`).
    OpenRestore,
    /// Confirm the pending restore dialog.
    ConfirmRestore,
    /// Open the new save point prompt (`s`).
    OpenSave,
    /// Submit the save prompt message.
    SubmitSave,
    /// Open or toggle the help overlay (`?`).
    ToggleHelp,
    /// Append a character to the active text input (filter or save prompt).
    InputChar(char),
    /// Delete the last character from the active text input.
    InputBackspace,
    /// Reload vault data from the underlying [`History`] service.
    Refresh,
    /// Open the tool-switcher modal (`x`) when launched from `sisho`.
    OpenSwitcher,
    /// Close the tool-switcher modal (`Esc` / `x`).
    CloseSwitcher,
    /// Move the tool-switcher selection up (`k` / `Up`).
    SwitcherUp,
    /// Move the tool-switcher selection down (`j` / `Down`).
    SwitcherDown,
    /// Confirm the selected tool in the switcher (`Enter`).
    ConfirmSwitch,
}

/// Complete state of the interactive `sisho-history` TUI.
pub struct App {
    history: History,
    /// Reference timestamp (Unix seconds) used for relative time display.
    pub now_unix: i64,
    /// Active top-level view.
    pub view: View,
    /// Currently focused pane.
    pub pane: Pane,
    /// Recently touched notes derived from vault-wide save points.
    pub notes: Vec<RecentNote>,
    /// Indices into `notes` matching `note_filter` (in display order).
    pub filtered_note_indices: Vec<usize>,
    /// Current incremental filter query in the Notes pane.
    pub note_filter: String,
    /// Whether the user is actively typing into `note_filter`.
    pub filter_active: bool,
    /// Selected index within `filtered_note_indices`.
    pub selected_note: usize,
    /// Timeline of save points for the currently selected note, newest first.
    pub timeline: Vec<NoteMoment>,
    /// Selected index within `timeline`.
    pub selected_moment: usize,
    /// Detail mode (`Diff` or `ViewMoment`).
    pub detail_mode: DetailMode,
    /// Whether the line-by-line diff section is expanded below structural changes.
    pub show_line_diff: bool,
    /// Vertical scroll offset of the Detail pane.
    pub detail_scroll: u16,
    /// Computed payload rendered in the Detail pane.
    pub detail: DetailPayload,
    /// Deleted notes awaiting restore.
    pub trash: Vec<DeletedNote>,
    /// Selected index within `trash`.
    pub selected_trash: usize,
    /// Most recent pre-deletion moment for the selected Trash item.
    pub trash_restore_target: Option<NoteMoment>,
    /// Decoded preview of the selected deleted note at `trash_restore_target`.
    pub trash_preview: Option<NoteView>,
    /// Vertical scroll offset of the Trash preview pane.
    pub trash_preview_scroll: u16,
    /// Vault-wide save points, newest first.
    pub moments: Vec<SavePoint>,
    /// Selected index within `moments`.
    pub selected_moment_global: usize,
    /// Selected index within the changed files of the selected save point.
    pub selected_moment_file: usize,
    /// Cached changed files keyed by `SavePoint::id`.
    pub moment_files_cache: HashMap<String, Vec<ChangedFile>>,
    /// Active modal dialog, if any.
    pub dialog: Option<Dialog>,
    /// Tool-switcher context loaded from the environment, if launched via `sisho`.
    pub switch_context: Option<SwitchContext>,
    /// Interactive selection state for the tool-switcher modal.
    pub switcher: SwitcherState,
    /// Status bar message, if any.
    pub status: Option<StatusMessage>,
    /// Set to `true` when the user requests exit.
    pub should_quit: bool,
}

impl App {
    /// Initializes the TUI state from `history` using the current wall-clock time
    /// and loads any tool-switcher context from the environment.
    pub fn new(history: History) -> Self {
        Self::new_at(history, now_unix()).with_switch_context(read_switch_context())
    }

    /// Initializes the TUI state from `history` with an explicit reference
    /// timestamp `now_unix` (useful for deterministic relative-time tests).
    pub fn new_at(history: History, now_unix: i64) -> Self {
        let mut app = Self {
            history,
            now_unix,
            view: View::Notes,
            pane: Pane::NotesList,
            notes: Vec::new(),
            filtered_note_indices: Vec::new(),
            note_filter: String::new(),
            filter_active: false,
            selected_note: 0,
            timeline: Vec::new(),
            selected_moment: 0,
            detail_mode: DetailMode::Diff,
            show_line_diff: false,
            detail_scroll: 0,
            detail: DetailPayload::Empty,
            trash: Vec::new(),
            selected_trash: 0,
            trash_restore_target: None,
            trash_preview: None,
            trash_preview_scroll: 0,
            moments: Vec::new(),
            selected_moment_global: 0,
            selected_moment_file: 0,
            moment_files_cache: HashMap::new(),
            dialog: None,
            switch_context: None,
            switcher: SwitcherState::default(),
            status: None,
            should_quit: false,
        };
        app.refresh();
        app
    }

    /// Attaches an explicit [`SwitchContext`] (primarily for testing).
    pub fn with_switch_context(mut self, switch_context: Option<SwitchContext>) -> Self {
        self.switch_context = switch_context;
        self
    }

    /// Returns the vault root path for display.
    pub fn vault_root(&self) -> &Path {
        self.history.root()
    }

    /// Returns the currently selected note, if any.
    pub fn current_note(&self) -> Option<&RecentNote> {
        self.filtered_note_indices
            .get(self.selected_note)
            .and_then(|&idx| self.notes.get(idx))
    }

    /// Returns the currently selected moment in the note timeline, if any.
    pub fn current_timeline_moment(&self) -> Option<&NoteMoment> {
        self.timeline.get(self.selected_moment)
    }

    /// Returns the currently selected deleted note in Trash, if any.
    pub fn current_trash_note(&self) -> Option<&DeletedNote> {
        self.trash.get(self.selected_trash)
    }

    /// Returns the currently selected vault-wide save point in Moments, if any.
    pub fn current_global_moment(&self) -> Option<&SavePoint> {
        self.moments.get(self.selected_moment_global)
    }

    /// Returns the changed files for the currently selected vault-wide save point.
    pub fn current_moment_files(&self) -> &[ChangedFile] {
        self.current_global_moment()
            .and_then(|sp| self.moment_files_cache.get(&sp.id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Translates a terminal [`KeyEvent`] into an [`Action`] and applies it.
    pub fn handle_key(&mut self, key: KeyEvent) {
        if let Some(action) = key_to_action(self, key) {
            self.apply(action);
        }
    }

    /// Applies one [`Action`] to the state machine, performing any needed
    /// [`History`] calls and capturing errors into the status bar.
    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Quit => {
                self.should_quit = true;
            }
            Action::EscapeOrQuit => self.handle_escape_or_quit(),
            Action::SelectView(view) => self.switch_view(view),
            Action::NextView => self.cycle_view(true),
            Action::PrevView => self.cycle_view(false),
            Action::NextPane => self.cycle_pane(true),
            Action::PrevPane => self.cycle_pane(false),
            Action::MoveUp => self.move_vertical(-1),
            Action::MoveDown => self.move_vertical(1),
            Action::PageUp => self.scroll_active_preview(-10),
            Action::PageDown => self.scroll_active_preview(10),
            Action::JumpTop => self.jump_top(),
            Action::Activate => self.activate_selected(),
            Action::ToggleViewMoment => {
                if self.view == View::Notes {
                    self.detail_mode = match self.detail_mode {
                        DetailMode::Diff => DetailMode::ViewMoment,
                        DetailMode::ViewMoment => DetailMode::Diff,
                    };
                    self.detail_scroll = 0;
                    self.load_detail();
                }
            }
            Action::ToggleLineDiff => {
                if self.view == View::Notes {
                    if self.detail_mode == DetailMode::ViewMoment {
                        self.detail_mode = DetailMode::Diff;
                        self.show_line_diff = true;
                        self.detail_scroll = 0;
                        self.load_detail();
                    } else {
                        self.show_line_diff = !self.show_line_diff;
                    }
                }
            }
            Action::StartFilter => {
                self.switch_view(View::Notes);
                self.pane = Pane::NotesList;
                self.filter_active = true;
                self.status = Some(StatusMessage::info(
                    "Filter notes: type to match, Enter to keep, Esc to clear",
                ));
            }
            Action::OpenRestore => self.open_restore_dialog(),
            Action::ConfirmRestore => self.execute_restore(),
            Action::OpenSave => {
                self.dialog = Some(Dialog::SavePrompt {
                    input: String::new(),
                    error: None,
                });
            }
            Action::SubmitSave => self.execute_save(),
            Action::ToggleHelp => {
                if matches!(self.dialog, Some(Dialog::Help)) {
                    self.dialog = None;
                } else {
                    self.dialog = Some(Dialog::Help);
                }
            }
            Action::InputChar(ch) => self.push_input_char(ch),
            Action::InputBackspace => self.pop_input_char(),
            Action::Refresh => {
                self.refresh();
                self.status = Some(StatusMessage::info("Refreshed vault history."));
            }
            Action::OpenSwitcher => {
                if let Some(ctx) = &self.switch_context {
                    let items = build_switcher_items(ctx);
                    self.switcher.open(&items);
                }
            }
            Action::CloseSwitcher => {
                self.switcher.close();
            }
            Action::SwitcherUp => {
                let len = self
                    .switch_context
                    .as_ref()
                    .map_or(0, |ctx| ctx.manifest.targets.len());
                self.switcher.move_up(len);
            }
            Action::SwitcherDown => {
                let len = self
                    .switch_context
                    .as_ref()
                    .map_or(0, |ctx| ctx.manifest.targets.len());
                self.switcher.move_down(len);
            }
            Action::ConfirmSwitch => {
                if let Some(ctx) = &self.switch_context {
                    let items = build_switcher_items(ctx);
                    if let Some(word) = self.switcher.selected_target(&items) {
                        let word = word.to_owned();
                        match write_switch_choice(&ctx.out_path, &word) {
                            Ok(()) => self.should_quit = true,
                            Err(err) => {
                                self.switcher.close();
                                self.status = Some(StatusMessage::error(format!(
                                    "Failed to write switch choice: {err}"
                                )));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Reloads vault-wide save points, recently touched notes, trash, and active
    /// timeline/detail state from `History`.
    pub fn refresh(&mut self) {
        let prev_note_path = self.current_note().map(|n| n.path.clone());
        let prev_moment_id = self
            .current_timeline_moment()
            .map(|m| m.save_point.id.clone());

        self.moment_files_cache.clear();

        match self.history.moments(Some(MOMENTS_LIMIT)) {
            Ok(moments) => {
                self.moments = moments;
            }
            Err(err) => {
                self.moments.clear();
                self.status = Some(StatusMessage::error(format!(
                    "Could not load save points: {err}"
                )));
            }
        }

        self.notes = self.derive_recent_notes();
        self.rebuild_filter(prev_note_path.as_deref());

        match self.history.trash() {
            Ok(trash) => {
                self.trash = trash;
                if self.selected_trash >= self.trash.len() {
                    self.selected_trash = self.trash.len().saturating_sub(1);
                }
            }
            Err(err) => {
                self.trash.clear();
                self.selected_trash = 0;
                self.status = Some(StatusMessage::error(format!("Could not load trash: {err}")));
            }
        }

        if self.selected_moment_global >= self.moments.len() {
            self.selected_moment_global = self.moments.len().saturating_sub(1);
        }

        self.load_timeline(prev_moment_id.as_deref());
        self.load_trash_preview();
        self.ensure_selected_moment_files();
    }

    fn derive_recent_notes(&mut self) -> Vec<RecentNote> {
        let mut retired = HashSet::new();
        let mut recent = Vec::new();
        let scan_count = self.moments.len().min(RECENT_SCAN_LIMIT);

        for idx in 0..scan_count {
            let sp = self.moments[idx].clone();
            let changes = match self.history.moment_changes(&sp) {
                Ok(changes) => {
                    self.moment_files_cache
                        .insert(sp.id.clone(), changes.clone());
                    changes
                }
                Err(err) => {
                    self.status = Some(StatusMessage::error(format!(
                        "Could not read changes for {}: {err}",
                        sp.short_id
                    )));
                    continue;
                }
            };

            for change in changes {
                if retired.contains(&change.path) {
                    continue;
                }
                match &change.kind {
                    ChangeKind::Deleted => {
                        retired.insert(change.path);
                    }
                    ChangeKind::Added | ChangeKind::Modified => {
                        retired.insert(change.path.clone());
                        recent.push(RecentNote {
                            path: change.path,
                            last_touched: sp.clone(),
                            last_change: change.kind,
                        });
                    }
                    ChangeKind::Renamed { from } => {
                        retired.insert(change.path.clone());
                        retired.insert(from.clone());
                        recent.push(RecentNote {
                            path: change.path,
                            last_touched: sp.clone(),
                            last_change: change.kind,
                        });
                    }
                }
            }
        }

        recent
    }

    fn rebuild_filter(&mut self, preserve_path: Option<&Path>) {
        let query = self.note_filter.trim();
        if query.is_empty() {
            self.filtered_note_indices = (0..self.notes.len()).collect();
        } else {
            let mut scored: Vec<(u32, usize)> = self
                .notes
                .iter()
                .enumerate()
                .filter_map(|(idx, note)| {
                    let path_text = note.path.to_string_lossy();
                    fuzzy_match(&path_text, query).map(|score| (score, idx))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            self.filtered_note_indices = scored.into_iter().map(|(_, idx)| idx).collect();
        }

        if let Some(target) = preserve_path
            && let Some(pos) = self
                .filtered_note_indices
                .iter()
                .position(|&idx| self.notes[idx].path == target)
        {
            self.selected_note = pos;
        } else if self.selected_note >= self.filtered_note_indices.len() {
            self.selected_note = self.filtered_note_indices.len().saturating_sub(1);
        }
    }

    fn load_timeline(&mut self, preserve_moment_id: Option<&str>) {
        let Some(note_path) = self.current_note().map(|n| n.path.clone()) else {
            self.timeline.clear();
            self.selected_moment = 0;
            self.detail = DetailPayload::Empty;
            return;
        };

        match self.history.history_of(&note_path) {
            Ok(moments) => {
                self.timeline = moments;
                if let Some(id) = preserve_moment_id
                    && let Some(pos) = self.timeline.iter().position(|m| m.save_point.id == id)
                {
                    self.selected_moment = pos;
                } else {
                    self.selected_moment = 0;
                }
                self.detail_scroll = 0;
                self.load_detail();
            }
            Err(err) => {
                self.timeline.clear();
                self.selected_moment = 0;
                self.detail = DetailPayload::Error(err.to_string());
                self.status = Some(StatusMessage::error(format!(
                    "Could not load timeline for {}: {err}",
                    note_path.display()
                )));
            }
        }
    }

    fn load_detail(&mut self) {
        let Some(moment) = self.timeline.get(self.selected_moment).cloned() else {
            self.detail = DetailPayload::Empty;
            return;
        };

        match self.detail_mode {
            DetailMode::ViewMoment => {
                match self.history.view_moment(&moment.path, &moment.save_point) {
                    Ok(view) => self.detail = DetailPayload::MomentView(view),
                    Err(err) => {
                        let msg = err.to_string();
                        self.detail = DetailPayload::Error(msg.clone());
                        self.status = Some(StatusMessage::error(msg));
                    }
                }
            }
            DetailMode::Diff => {
                let new_view = match self.history.view_moment(&moment.path, &moment.save_point) {
                    Ok(view) => view,
                    Err(err) => {
                        let msg = err.to_string();
                        self.detail = DetailPayload::Error(msg.clone());
                        self.status = Some(StatusMessage::error(msg));
                        return;
                    }
                };

                let new_text = match &new_view.content {
                    NoteContent::Text { text, .. } => text.as_str(),
                    NoteContent::Binary { size, .. } => {
                        self.detail = DetailPayload::BinaryDiff { size: *size };
                        return;
                    }
                };

                if let Some(older) = self.timeline.get(self.selected_moment + 1) {
                    let old_view = match self.history.view_moment(&older.path, &older.save_point) {
                        Ok(view) => view,
                        Err(err) => {
                            let msg = err.to_string();
                            self.detail = DetailPayload::Error(msg.clone());
                            self.status = Some(StatusMessage::error(msg));
                            return;
                        }
                    };
                    let old_text = match &old_view.content {
                        NoteContent::Text { text, .. } => text.as_str(),
                        NoteContent::Binary { size, .. } => {
                            self.detail = DetailPayload::BinaryDiff { size: *size };
                            return;
                        }
                    };
                    let diff = self.history.diff_texts(&moment.path, old_text, new_text);
                    self.detail = DetailPayload::Diff {
                        is_initial: false,
                        diff,
                    };
                } else {
                    let diff = self.history.diff_texts(&moment.path, "", new_text);
                    self.detail = DetailPayload::Diff {
                        is_initial: true,
                        diff,
                    };
                }
            }
        }
    }

    fn load_trash_preview(&mut self) {
        let Some(deleted) = self.trash.get(self.selected_trash).cloned() else {
            self.trash_restore_target = None;
            self.trash_preview = None;
            return;
        };

        match self.history.history_of(&deleted.path) {
            Ok(moments) => {
                if let Some(last_moment) = moments.into_iter().next() {
                    let preview = self
                        .history
                        .view_moment(&last_moment.path, &last_moment.save_point)
                        .ok();
                    self.trash_restore_target = Some(last_moment);
                    self.trash_preview = preview;
                } else {
                    self.trash_restore_target = None;
                    self.trash_preview = None;
                }
            }
            Err(err) => {
                self.trash_restore_target = None;
                self.trash_preview = None;
                self.status = Some(StatusMessage::error(format!(
                    "Could not inspect deleted note {}: {err}",
                    deleted.path.display()
                )));
            }
        }
    }

    fn ensure_selected_moment_files(&mut self) {
        let Some(sp) = self.moments.get(self.selected_moment_global).cloned() else {
            return;
        };
        if self.moment_files_cache.contains_key(&sp.id) {
            return;
        }
        match self.history.moment_changes(&sp) {
            Ok(files) => {
                self.moment_files_cache.insert(sp.id, files);
            }
            Err(err) => {
                self.status = Some(StatusMessage::error(format!(
                    "Could not load changed files for {}: {err}",
                    sp.short_id
                )));
            }
        }
    }

    fn handle_escape_or_quit(&mut self) {
        if self.dialog.is_some() {
            self.dialog = None;
            return;
        }
        if self.filter_active {
            self.filter_active = false;
            if !self.note_filter.is_empty() {
                self.note_filter.clear();
                self.rebuild_filter(None);
                self.load_timeline(None);
            }
            self.status = None;
            return;
        }
        if self.view == View::Notes && !self.note_filter.is_empty() {
            let preserve = self.current_note().map(|n| n.path.clone());
            self.note_filter.clear();
            self.rebuild_filter(preserve.as_deref());
            self.load_timeline(None);
            self.status = Some(StatusMessage::info("Cleared note filter."));
            return;
        }
        self.should_quit = true;
    }

    fn switch_view(&mut self, view: View) {
        self.view = view;
        self.filter_active = false;
        self.pane = match view {
            View::Notes => match self.pane {
                Pane::NotesList | Pane::Timeline | Pane::Detail => self.pane,
                _ => Pane::NotesList,
            },
            View::Trash => Pane::TrashList,
            View::Moments => Pane::MomentsList,
        };
        match view {
            View::Notes => {}
            View::Trash => self.load_trash_preview(),
            View::Moments => self.ensure_selected_moment_files(),
        }
    }

    fn cycle_view(&mut self, forward: bool) {
        let next = match (self.view, forward) {
            (View::Notes, true) | (View::Moments, false) => View::Trash,
            (View::Trash, true) | (View::Notes, false) => View::Moments,
            (View::Moments, true) | (View::Trash, false) => View::Notes,
        };
        self.switch_view(next);
    }

    fn panes_for_view(&self) -> &'static [Pane] {
        match self.view {
            View::Notes => &[Pane::NotesList, Pane::Timeline, Pane::Detail],
            View::Trash => &[Pane::TrashList, Pane::TrashPreview],
            View::Moments => &[Pane::MomentsList, Pane::MomentFiles],
        }
    }

    fn cycle_pane(&mut self, forward: bool) {
        let panes = self.panes_for_view();
        let pos = panes.iter().position(|&p| p == self.pane).unwrap_or(0);
        let next = if forward {
            (pos + 1) % panes.len()
        } else {
            (pos + panes.len() - 1) % panes.len()
        };
        self.pane = panes[next];
    }

    fn move_vertical(&mut self, delta: isize) {
        match self.pane {
            Pane::NotesList => {
                if step_index(
                    &mut self.selected_note,
                    self.filtered_note_indices.len(),
                    delta,
                ) {
                    self.load_timeline(None);
                }
            }
            Pane::Timeline => {
                if step_index(&mut self.selected_moment, self.timeline.len(), delta) {
                    self.detail_scroll = 0;
                    self.load_detail();
                }
            }
            Pane::Detail => {
                self.detail_scroll = adjust_scroll(self.detail_scroll, delta);
            }
            Pane::TrashList => {
                if step_index(&mut self.selected_trash, self.trash.len(), delta) {
                    self.trash_preview_scroll = 0;
                    self.load_trash_preview();
                }
            }
            Pane::TrashPreview => {
                self.trash_preview_scroll = adjust_scroll(self.trash_preview_scroll, delta);
            }
            Pane::MomentsList => {
                if step_index(&mut self.selected_moment_global, self.moments.len(), delta) {
                    self.selected_moment_file = 0;
                    self.ensure_selected_moment_files();
                }
            }
            Pane::MomentFiles => {
                let len = self.current_moment_files().len();
                step_index(&mut self.selected_moment_file, len, delta);
            }
        }
    }

    fn scroll_active_preview(&mut self, delta: isize) {
        match self.view {
            View::Notes => self.detail_scroll = adjust_scroll(self.detail_scroll, delta),
            View::Trash => {
                self.trash_preview_scroll = adjust_scroll(self.trash_preview_scroll, delta);
            }
            View::Moments => {}
        }
    }

    fn jump_top(&mut self) {
        match self.pane {
            Pane::NotesList => {
                if self.selected_note != 0 {
                    self.selected_note = 0;
                    self.load_timeline(None);
                }
            }
            Pane::Timeline => {
                if self.selected_moment != 0 {
                    self.selected_moment = 0;
                    self.detail_scroll = 0;
                    self.load_detail();
                }
            }
            Pane::Detail => self.detail_scroll = 0,
            Pane::TrashList => {
                if self.selected_trash != 0 {
                    self.selected_trash = 0;
                    self.trash_preview_scroll = 0;
                    self.load_trash_preview();
                }
            }
            Pane::TrashPreview => self.trash_preview_scroll = 0,
            Pane::MomentsList => {
                if self.selected_moment_global != 0 {
                    self.selected_moment_global = 0;
                    self.selected_moment_file = 0;
                    self.ensure_selected_moment_files();
                }
            }
            Pane::MomentFiles => self.selected_moment_file = 0,
        }
    }

    fn activate_selected(&mut self) {
        if self.filter_active {
            self.filter_active = false;
            self.status = None;
            return;
        }
        match self.pane {
            Pane::NotesList => {
                if self.current_note().is_some() {
                    self.pane = Pane::Timeline;
                }
            }
            Pane::Timeline => {
                if self.current_timeline_moment().is_some() {
                    self.pane = Pane::Detail;
                }
            }
            Pane::Detail => {
                if self.detail_mode == DetailMode::Diff {
                    self.show_line_diff = !self.show_line_diff;
                }
            }
            Pane::TrashList | Pane::TrashPreview => {
                self.open_restore_dialog();
            }
            Pane::MomentsList => {
                if !self.current_moment_files().is_empty() {
                    self.pane = Pane::MomentFiles;
                }
            }
            Pane::MomentFiles => self.jump_from_moment_file(),
        }
    }

    fn jump_from_moment_file(&mut self) {
        let Some(sp) = self.current_global_moment().cloned() else {
            return;
        };
        let Some(file) = self
            .current_moment_files()
            .get(self.selected_moment_file)
            .cloned()
        else {
            return;
        };

        if matches!(file.kind, ChangeKind::Deleted) {
            self.switch_view(View::Trash);
            if let Some(pos) = self.trash.iter().position(|t| t.path == file.path) {
                self.selected_trash = pos;
                self.load_trash_preview();
            } else {
                self.status = Some(StatusMessage::info(format!(
                    "{} was deleted at {} and later restored.",
                    file.path.display(),
                    sp.short_id
                )));
            }
            return;
        }

        // Switch to Notes view and locate the note (even if hidden by a filter).
        self.switch_view(View::Notes);
        if !self.note_filter.is_empty()
            && !self
                .filtered_note_indices
                .iter()
                .any(|&idx| self.notes[idx].path == file.path)
        {
            self.note_filter.clear();
            self.rebuild_filter(None);
        }

        if let Some(pos) = self
            .filtered_note_indices
            .iter()
            .position(|&idx| self.notes[idx].path == file.path)
        {
            self.selected_note = pos;
            self.load_timeline(Some(&sp.id));
            self.pane = Pane::Timeline;
        } else {
            self.status = Some(StatusMessage::info(format!(
                "{} was later renamed or deleted.",
                file.path.display()
            )));
        }
    }

    fn open_restore_dialog(&mut self) {
        match self.view {
            View::Notes => {
                let Some(moment) = self.current_timeline_moment().cloned() else {
                    self.status = Some(StatusMessage::info("Select a save point to restore."));
                    return;
                };
                self.dialog = Some(Dialog::ConfirmRestore(RestoreTarget {
                    path: moment.path,
                    save_point: moment.save_point,
                    from_trash: false,
                }));
            }
            View::Trash => {
                let Some(deleted) = self.current_trash_note().cloned() else {
                    self.status = Some(StatusMessage::info("Trash is empty."));
                    return;
                };
                let Some(target) = self.trash_restore_target.clone() else {
                    self.status = Some(StatusMessage::error(format!(
                        "Could not find an earlier version of {} to restore.",
                        deleted.path.display()
                    )));
                    return;
                };
                self.dialog = Some(Dialog::ConfirmRestore(RestoreTarget {
                    path: target.path,
                    save_point: target.save_point,
                    from_trash: true,
                }));
            }
            View::Moments => {
                self.status = Some(StatusMessage::info(
                    "Open a note or Trash to restore from a save point.",
                ));
            }
        }
    }

    fn execute_restore(&mut self) {
        let Some(Dialog::ConfirmRestore(target)) = self.dialog.take() else {
            return;
        };

        match self
            .history
            .restore_ref(&target.path, &target.save_point.id)
        {
            Ok(outcome) => {
                let msg = format!(
                    "Restored {} from {} and recorded save point {}",
                    outcome.path.display(),
                    outcome.restored_from.short_id,
                    outcome.recorded.short_id
                );
                self.refresh();
                if target.from_trash
                    && let Some(pos) = self
                        .filtered_note_indices
                        .iter()
                        .position(|&idx| self.notes[idx].path == outcome.path)
                {
                    self.selected_note = pos;
                    self.load_timeline(None);
                }
                self.status = Some(StatusMessage::success(msg));
            }
            Err(err) => {
                self.status = Some(StatusMessage::error(format!("Could not restore: {err}")));
            }
        }
    }

    fn execute_save(&mut self) {
        let Some(Dialog::SavePrompt { input, .. }) = &self.dialog else {
            return;
        };
        let trimmed = input.trim().to_owned();
        if trimmed.is_empty() {
            let msg = "Please enter a short message for this save point.";
            self.dialog = Some(Dialog::SavePrompt {
                input: input.clone(),
                error: Some(msg.to_owned()),
            });
            self.status = Some(StatusMessage::error(msg));
            return;
        }

        self.dialog = None;
        match self.history.save(&trimmed) {
            Ok(sp) => {
                self.refresh();
                self.status = Some(StatusMessage::success(format!(
                    "Saved {}: {}",
                    sp.short_id, sp.summary
                )));
            }
            Err(err) => {
                self.status = Some(StatusMessage::error(format!("Could not save: {err}")));
            }
        }
    }

    fn push_input_char(&mut self, ch: char) {
        if let Some(Dialog::SavePrompt { input, error }) = &mut self.dialog {
            input.push(ch);
            *error = None;
            return;
        }
        if self.filter_active {
            self.note_filter.push(ch);
            self.selected_note = 0;
            self.rebuild_filter(None);
            self.load_timeline(None);
        }
    }

    fn pop_input_char(&mut self) {
        if let Some(Dialog::SavePrompt { input, error }) = &mut self.dialog {
            input.pop();
            *error = None;
            return;
        }
        if self.filter_active {
            self.note_filter.pop();
            self.selected_note = 0;
            self.rebuild_filter(None);
            self.load_timeline(None);
        }
    }
}

/// Maps a [`KeyEvent`] in the current [`App`] context to an [`Action`].
pub fn key_to_action(app: &App, key: KeyEvent) -> Option<Action> {
    if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
        return None;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('C'))
    {
        return Some(Action::Quit);
    }

    if app.switcher.is_open {
        return match key.code {
            KeyCode::Char('j') | KeyCode::Down => Some(Action::SwitcherDown),
            KeyCode::Char('k') | KeyCode::Up => Some(Action::SwitcherUp),
            KeyCode::Esc | KeyCode::Char('x') => Some(Action::CloseSwitcher),
            KeyCode::Enter => Some(Action::ConfirmSwitch),
            _ => None,
        };
    }

    if let Some(dialog) = &app.dialog {
        return match dialog {
            Dialog::Help => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::Enter => {
                    Some(Action::EscapeOrQuit)
                }
                _ => None,
            },
            Dialog::ConfirmRestore(_) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    Some(Action::ConfirmRestore)
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Char('q') | KeyCode::Esc => {
                    Some(Action::EscapeOrQuit)
                }
                _ => None,
            },
            Dialog::SavePrompt { .. } => match key.code {
                KeyCode::Enter => Some(Action::SubmitSave),
                KeyCode::Esc => Some(Action::EscapeOrQuit),
                KeyCode::Backspace => Some(Action::InputBackspace),
                KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    Some(Action::InputChar(ch))
                }
                _ => None,
            },
        };
    }

    if app.filter_active {
        return match key.code {
            KeyCode::Esc => Some(Action::EscapeOrQuit),
            KeyCode::Enter => Some(Action::Activate),
            KeyCode::Up => Some(Action::MoveUp),
            KeyCode::Down => Some(Action::MoveDown),
            KeyCode::Backspace => Some(Action::InputBackspace),
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(Action::InputChar(ch))
            }
            _ => None,
        };
    }

    match key.code {
        KeyCode::Char('q') => Some(Action::Quit),
        KeyCode::Esc => Some(Action::EscapeOrQuit),
        KeyCode::Char('1') => Some(Action::SelectView(View::Notes)),
        KeyCode::Char('2') => Some(Action::SelectView(View::Trash)),
        KeyCode::Char('3') => Some(Action::SelectView(View::Moments)),
        KeyCode::Tab => Some(Action::NextView),
        KeyCode::BackTab => Some(Action::PrevView),
        KeyCode::Char('h') | KeyCode::Left => Some(Action::PrevPane),
        KeyCode::Char('l') | KeyCode::Right => Some(Action::NextPane),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::MoveUp),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::MoveDown),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::PageDown => Some(Action::PageDown),
        KeyCode::Home | KeyCode::Char('g') => Some(Action::JumpTop),
        KeyCode::Enter => Some(Action::Activate),
        KeyCode::Char('v') => Some(Action::ToggleViewMoment),
        KeyCode::Char('d') => Some(Action::ToggleLineDiff),
        KeyCode::Char('/') => Some(Action::StartFilter),
        KeyCode::Char('r') => Some(Action::OpenRestore),
        KeyCode::Char('s') => Some(Action::OpenSave),
        KeyCode::Char('?') => Some(Action::ToggleHelp),
        KeyCode::Char('R') => Some(Action::Refresh),
        KeyCode::Char('x') if app.switch_context.is_some() => Some(Action::OpenSwitcher),
        _ => None,
    }
}

/// Builds [`SwitcherItem`] entries from a resolved [`SwitchContext`].
pub(crate) fn build_switcher_items(ctx: &SwitchContext) -> Vec<SwitcherItem<'_>> {
    ctx.manifest
        .targets
        .iter()
        .map(|target| {
            let mut item = SwitcherItem::new(target.word.as_str())
                .is_current(target.word == ctx.manifest.current);
            if let Some(version) = &target.version {
                item = item.version(version.as_str());
            }
            if let Some(about) = &target.about {
                item = item.about(about.as_str());
            }
            item
        })
        .collect()
}

/// Scores how well `needle` matches `haystack` (case-insensitive, token-wise
/// substring or ordered subsequence). Returns `None` if any token fails to match.
pub fn fuzzy_match(haystack: &str, needle: &str) -> Option<u32> {
    let tokens: Vec<String> = needle
        .split_whitespace()
        .map(|t| t.to_ascii_lowercase())
        .collect();
    if tokens.is_empty() {
        return Some(0);
    }

    let hay_lower = haystack.to_ascii_lowercase();
    let mut total_score = 0u32;

    for token in tokens {
        if let Some(pos) = hay_lower.find(&token) {
            // Prefer prefix/early substring matches over late ones.
            total_score += 200u32.saturating_sub(pos.min(100) as u32);
        } else if is_subsequence(&hay_lower, &token) {
            total_score += 25;
        } else {
            return None;
        }
    }

    Some(total_score)
}

fn is_subsequence(haystack: &str, needle: &str) -> bool {
    let mut chars = needle.chars();
    let Some(mut current) = chars.next() else {
        return true;
    };
    for ch in haystack.chars() {
        if ch == current {
            match chars.next() {
                Some(next) => current = next,
                None => return true,
            }
        }
    }
    false
}

fn step_index(index: &mut usize, len: usize, delta: isize) -> bool {
    if len == 0 {
        *index = 0;
        return false;
    }
    let next = (*index as isize + delta).clamp(0, len as isize - 1) as usize;
    if next == *index {
        false
    } else {
        *index = next;
        true
    }
}

fn adjust_scroll(current: u16, delta: isize) -> u16 {
    if delta < 0 {
        current.saturating_sub(delta.unsigned_abs() as u16)
    } else {
        current.saturating_add(delta as u16)
    }
}
