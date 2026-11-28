use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use sisho_history_core::History;
use sisho_history_core::testing::FakeBackend;
use sisho_sdk::{SwitchContext, SwitchManifest, SwitchTarget};
use tempfile::NamedTempFile;

use crate::app::{
    Action, App, DetailMode, DetailPayload, Dialog, Pane, StatusKind, View, fuzzy_match,
};
use crate::ui;

const TEST_NOW: i64 = 1_700_010_000;

struct TestVault {
    backend: FakeBackend,
}

impl TestVault {
    fn new() -> Self {
        Self {
            backend: FakeBackend::new(),
        }
    }

    fn write(&self, rel: &str, content: &str) {
        self.backend.set_file(rel, content.as_bytes());
    }

    fn read_working(&self, rel: &str) -> String {
        String::from_utf8(self.backend.read_working_tree(rel).unwrap()).unwrap()
    }

    fn remove(&self, rel: &str) {
        self.backend.remove_file(rel);
    }

    fn rename(&self, from: &str, to: &str) {
        self.backend.rename_file(from, to);
    }

    fn save_at(&self, msg: &str, timestamp: i64) {
        self.backend.save_at(msg, timestamp).unwrap();
    }

    fn app(&self) -> App {
        let history = History::new(Box::new(self.backend.clone()));
        App::new_at(history, TEST_NOW)
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn render_to_string(app: &App, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| ui::draw(frame, app)).unwrap();
    terminal.backend().to_string()
}

fn assert_no_dev_jargon(text: &str) {
    let lower = text.to_ascii_lowercase();
    for forbidden in ["commit", "checkout", "revert", "stage"] {
        assert!(
            !lower.contains(forbidden),
            "forbidden developer word '{forbidden}' found in UI:\n{text}"
        );
    }
    assert!(
        !text.contains("HEAD"),
        "forbidden developer word 'HEAD' found in UI:\n{text}"
    );
}

#[test]
fn fuzzy_match_ranks_substrings_and_subsequences() {
    assert_eq!(fuzzy_match("notes/alpha.tmt", ""), Some(0));
    let sub = fuzzy_match("notes/alpha.tmt", "alpha").unwrap();
    let seq = fuzzy_match("notes/alpha.tmt", "nla").unwrap();
    assert!(sub > seq);
    assert!(fuzzy_match("notes/alpha.tmt", "notes alp").is_some());
    assert!(fuzzy_match("notes/alpha.tmt", "zzz").is_none());
}

#[test]
fn derives_recent_notes_with_rename_dedup_and_trash_exclusion() {
    let vault = TestVault::new();
    vault.write("notes/alpha.tmt", "=[ Alpha ]\nv1\n");
    vault.write("notes/discard.tmt", "=[ Discard ]\ntemp\n");
    vault.save_at("create notes", TEST_NOW - 3_600);

    vault.rename("notes/alpha.tmt", "notes/beta.tmt");
    vault.save_at("rename alpha to beta", TEST_NOW - 1_800);

    vault.remove("notes/discard.tmt");
    vault.save_at("remove discard", TEST_NOW - 600);

    let app = vault.app();
    let paths: Vec<_> = app.notes.iter().map(|n| n.path.clone()).collect();
    assert_eq!(paths, vec![PathBuf::from("notes/beta.tmt")]);
    assert_eq!(app.trash.len(), 1);
    assert_eq!(app.trash[0].path, PathBuf::from("notes/discard.tmt"));
    assert_eq!(app.timeline.len(), 2);
    assert_eq!(
        app.timeline[0].renamed_from,
        Some(PathBuf::from("notes/alpha.tmt"))
    );
}

#[test]
fn filter_navigation_and_detail_modes_work_without_terminal() {
    let vault = TestVault::new();
    vault.write("notes/alpha.tmt", "=[ Alpha ]\nHello\n");
    vault.save_at("start alpha", TEST_NOW - 3_600);

    vault.write(
        "notes/journal.tmt",
        "::id(journal)\n\n=[ Morning ]\nSee @link(notes/alpha.tmt)\n",
    );
    vault.save_at("start journal", TEST_NOW - 2_400);

    vault.write(
        "notes/journal.tmt",
        "::id(journal-v2)\n\n=[ Morning ]\nUpdated body\n\n==[ Evening ]\nSee @embed(pic.png)\n",
    );
    vault.save_at("expand journal", TEST_NOW - 300);

    let mut app = vault.app();
    assert_eq!(app.notes.len(), 2);
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/journal.tmt")
    );

    // Incremental filter narrows Notes list and Enter keeps filter for navigation.
    app.handle_key(key(KeyCode::Char('/')));
    assert!(app.filter_active);
    for ch in ['a', 'l', 'p'] {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    assert_eq!(app.filtered_note_indices.len(), 1);
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/alpha.tmt")
    );

    app.handle_key(key(KeyCode::Enter));
    assert!(!app.filter_active);
    assert_eq!(app.note_filter, "alp");

    // Esc clears locked-in filter before quitting, preserving the selected note.
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.should_quit);
    assert!(app.note_filter.is_empty());
    assert_eq!(app.filtered_note_indices.len(), 2);
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/alpha.tmt")
    );

    // Move up to journal.tmt, then move right to Timeline.
    app.handle_key(key(KeyCode::Char('k')));
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/journal.tmt")
    );
    app.handle_key(key(KeyCode::Char('l')));
    assert_eq!(app.pane, Pane::Timeline);
    assert_eq!(app.selected_moment, 0);

    // Toggle line diff and view-this-moment.
    assert_eq!(app.detail_mode, DetailMode::Diff);
    assert!(!app.show_line_diff);
    app.handle_key(key(KeyCode::Char('d')));
    assert!(app.show_line_diff);

    app.handle_key(key(KeyCode::Char('v')));
    assert_eq!(app.detail_mode, DetailMode::ViewMoment);
    assert!(matches!(app.detail, DetailPayload::MomentView(_)));

    app.handle_key(key(KeyCode::Char('v')));
    assert_eq!(app.detail_mode, DetailMode::Diff);

    // Navigate down timeline to older moment.
    app.handle_key(key(KeyCode::Char('j')));
    assert_eq!(app.selected_moment, 1);
    assert!(matches!(
        app.detail,
        DetailPayload::Diff {
            is_initial: true,
            ..
        }
    ));

    // Ctrl-C always quits.
    app.handle_key(ctrl('c'));
    assert!(app.should_quit);
}

#[test]
fn restore_flow_from_timeline_and_trash_records_new_save_point() {
    let vault = TestVault::new();
    vault.write("notes/diary.tmt", "=[ Diary ]\nDay 1\n");
    vault.save_at("day 1", TEST_NOW - 3_600);

    vault.write("notes/diary.tmt", "=[ Diary ]\nDay 2\n");
    vault.save_at("day 2", TEST_NOW - 1_800);

    vault.write("notes/ephemeral.tmt", "=[ Ephemeral ]\nKeep me\n");
    vault.save_at("add ephemeral", TEST_NOW - 1_200);

    vault.remove("notes/ephemeral.tmt");
    vault.save_at("delete ephemeral", TEST_NOW - 600);

    let mut app = vault.app();

    // Select diary.tmt (first active note) and go to older moment ("day 1").
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/diary.tmt")
    );
    app.apply(Action::NextPane);
    assert_eq!(app.pane, Pane::Timeline);
    app.apply(Action::MoveDown);
    assert_eq!(
        app.timeline[app.selected_moment].save_point.summary,
        "day 1"
    );

    // Open restore confirm, cancel first, then reopen and confirm.
    app.handle_key(key(KeyCode::Char('r')));
    assert!(matches!(app.dialog, Some(Dialog::ConfirmRestore(_))));
    app.handle_key(key(KeyCode::Char('n')));
    assert!(app.dialog.is_none());

    app.handle_key(key(KeyCode::Char('r')));
    app.handle_key(key(KeyCode::Char('y')));
    assert!(app.dialog.is_none());
    assert_eq!(vault.read_working("notes/diary.tmt"), "=[ Diary ]\nDay 1\n");
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Success);
    assert!(
        app.status
            .as_ref()
            .unwrap()
            .text
            .contains("Restored notes/diary.tmt")
    );

    // Switch to Trash and restore ephemeral.tmt via Enter -> Enter.
    app.handle_key(key(KeyCode::Char('2')));
    assert_eq!(app.view, View::Trash);
    assert_eq!(app.trash.len(), 1);
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(app.dialog, Some(Dialog::ConfirmRestore(_))));
    app.handle_key(key(KeyCode::Enter));
    assert!(app.trash.is_empty());
    assert_eq!(
        vault.read_working("notes/ephemeral.tmt"),
        "=[ Ephemeral ]\nKeep me\n"
    );
}

#[test]
fn save_flow_validates_empty_messages_and_surfaces_backend_errors_in_status_bar() {
    let vault = TestVault::new();
    vault.write("notes/idea.tmt", "=[ Idea ]\nv1\n");
    vault.save_at("initial", TEST_NOW - 1_200);

    let mut app = vault.app();

    // Empty message is rejected gently without closing the prompt.
    app.handle_key(key(KeyCode::Char('s')));
    assert!(matches!(app.dialog, Some(Dialog::SavePrompt { .. })));
    app.handle_key(key(KeyCode::Enter));
    assert!(matches!(
        app.dialog,
        Some(Dialog::SavePrompt { error: Some(_), .. })
    ));
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Error);

    // Backend error on save surfaces in the status bar without crashing.
    vault.backend.fail_next_save("nothing to save");
    for ch in ['n', 'o', 'o', 'p'] {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none());
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Error);
    assert!(
        app.status
            .as_ref()
            .unwrap()
            .text
            .contains("nothing to save")
    );
    assert!(!app.should_quit);

    // Modify a note and save successfully.
    vault.write("notes/idea.tmt", "=[ Idea ]\nv2\n");
    app.handle_key(key(KeyCode::Char('s')));
    for ch in "update idea".chars() {
        app.handle_key(key(KeyCode::Char(ch)));
    }
    app.handle_key(key(KeyCode::Enter));
    assert!(app.dialog.is_none());
    assert_eq!(app.status.as_ref().unwrap().kind, StatusKind::Success);
    assert_eq!(app.moments[0].summary, "update idea");
}

#[test]
fn moments_view_jumps_to_selected_note_and_moment() {
    let vault = TestVault::new();
    vault.write("notes/one.tmt", "=[ One ]\nA\n");
    vault.save_at("save one", TEST_NOW - 1_800);

    vault.write("notes/two.tmt", "=[ Two ]\nB\n");
    vault.save_at("save two", TEST_NOW - 900);

    let mut app = vault.app();
    app.handle_key(key(KeyCode::Char('3')));
    assert_eq!(app.view, View::Moments);
    assert_eq!(app.moments.len(), 2);

    // Move to the older save point ("save one") and jump into its file.
    app.handle_key(key(KeyCode::Char('j')));
    assert_eq!(app.moments[app.selected_moment_global].summary, "save one");
    app.handle_key(key(KeyCode::Char('l')));
    assert_eq!(app.pane, Pane::MomentFiles);
    app.handle_key(key(KeyCode::Enter));

    assert_eq!(app.view, View::Notes);
    assert_eq!(
        app.current_note().unwrap().path,
        PathBuf::from("notes/one.tmt")
    );
    assert_eq!(
        app.current_timeline_moment().unwrap().save_point.summary,
        "save one"
    );
}

#[test]
fn renders_empty_vault_and_help_overlay_cleanly() {
    let vault = TestVault::new();
    let mut app = vault.app();

    let empty_screen = render_to_string(&app, 110, 30);
    assert!(empty_screen.contains("sisho-history"), "{empty_screen}");
    assert!(empty_screen.contains("[1] Notes"), "{empty_screen}");
    assert!(empty_screen.contains("[1-3/Tab] Views"), "{empty_screen}");
    assert!(empty_screen.contains("[h/l] Panes"), "{empty_screen}");
    assert!(
        empty_screen.contains("No save points yet"),
        "{empty_screen}"
    );
    assert_no_dev_jargon(&empty_screen);

    app.handle_key(key(KeyCode::Char('?')));
    let help_screen = render_to_string(&app, 110, 34);
    assert!(
        help_screen.contains("Help — sisho-history"),
        "{help_screen}"
    );
    assert!(help_screen.contains("1 / 2 / 3 / Tab"), "{help_screen}");
    assert!(help_screen.contains("h / l / ← / →"), "{help_screen}");
    assert!(help_screen.contains("save point"), "{help_screen}");
    assert!(help_screen.contains("view this moment"), "{help_screen}");
    assert_no_dev_jargon(&help_screen);

    app.handle_key(key(KeyCode::Char('q')));
    assert!(app.dialog.is_none());
    assert!(!app.should_quit);
}

#[test]
fn renders_notes_structural_diff_line_diff_and_view_moment_snapshots() {
    let vault = TestVault::new();
    let old = "\
::id(guide-v1)
::meta(status: draft)

=[ Intro ]
See @link(old.tmt)[Old].

==[ Details ]
Original text.
";
    let new = "\
::id(guide-v2)
::meta(status: ready)

=[ Overview ]
See @embed(diagram.png)[Diagram].

==[ Details ]
Updated text.

==[ Next Steps ]
More details.
";
    vault.write("notes/guide.tmt", old);
    vault.save_at("draft guide", TEST_NOW - 7_200);

    vault.write("notes/guide.tmt", new);
    vault.save_at("revise guide", TEST_NOW - 3_600);

    let mut app = vault.app();
    let diff_view = render_to_string(&app, 120, 36);
    assert!(diff_view.contains("notes/guide.tmt"), "{diff_view}");
    assert!(diff_view.contains("1h ago"), "{diff_view}");
    assert!(diff_view.contains("revise guide"), "{diff_view}");
    assert!(diff_view.contains("Metadata changes"), "{diff_view}");
    assert!(
        diff_view.contains("::id: guide-v1 -> guide-v2"),
        "{diff_view}"
    );
    assert!(diff_view.contains("Headings"), "{diff_view}");
    assert!(
        diff_view.contains("Renamed H1 \"Intro\" -> H1 \"Overview\""),
        "{diff_view}"
    );
    assert!(diff_view.contains("Added H2: Next Steps"), "{diff_view}");
    assert!(diff_view.contains("Links"), "{diff_view}");
    assert!(diff_view.contains("@embed(diagram.png)"), "{diff_view}");
    assert!(
        diff_view.contains("Press [d] to expand line diff"),
        "{diff_view}"
    );
    assert_no_dev_jargon(&diff_view);

    // Expand line diff
    app.handle_key(key(KeyCode::Char('d')));
    let line_diff_view = render_to_string(&app, 120, 48);
    assert!(line_diff_view.contains("Line diff"), "{line_diff_view}");
    assert!(
        line_diff_view.contains("+ Updated text."),
        "{line_diff_view}"
    );
    assert_no_dev_jargon(&line_diff_view);

    // Toggle "view this moment"
    app.handle_key(key(KeyCode::Char('v')));
    let moment_view = render_to_string(&app, 120, 36);
    assert!(
        moment_view.contains("Detail — View This Moment"),
        "{moment_view}"
    );
    assert!(moment_view.contains("Viewing this moment"), "{moment_view}");
    assert!(moment_view.contains("=[ Overview ]"), "{moment_view}");
    assert_no_dev_jargon(&moment_view);
}

#[test]
fn renders_trash_moments_and_dialogs_without_jargon() {
    let vault = TestVault::new();
    vault.write("notes/keep.tmt", "=[ Keep ]\nbody\n");
    vault.write("notes/old.tmt", "=[ Old ]\ngoodbye\n");
    vault.save_at("seed vault", TEST_NOW - 3_600);

    vault.remove("notes/old.tmt");
    vault.save_at("tidy old note", TEST_NOW - 900);

    let mut app = vault.app();

    // Trash view
    app.handle_key(key(KeyCode::Char('2')));
    let trash_view = render_to_string(&app, 110, 32);
    assert!(trash_view.contains("Trash (1)"), "{trash_view}");
    assert!(trash_view.contains("notes/old.tmt"), "{trash_view}");
    assert!(trash_view.contains("Deleted Note Preview"), "{trash_view}");
    assert!(trash_view.contains("=[ Old ]"), "{trash_view}");
    assert_no_dev_jargon(&trash_view);

    // Confirm restore dialog
    app.handle_key(key(KeyCode::Enter));
    let confirm_view = render_to_string(&app, 110, 32);
    assert!(confirm_view.contains("Confirm Restore"), "{confirm_view}");
    assert!(
        confirm_view.contains("records a new save point"),
        "{confirm_view}"
    );
    assert_no_dev_jargon(&confirm_view);
    app.handle_key(key(KeyCode::Esc));

    // Moments view
    app.handle_key(key(KeyCode::Char('3')));
    let moments_view = render_to_string(&app, 110, 32);
    assert!(moments_view.contains("Save Points (2)"), "{moments_view}");
    assert!(moments_view.contains("tidy old note"), "{moments_view}");
    assert!(
        moments_view.contains("- deleted notes/old.tmt"),
        "{moments_view}"
    );
    assert_no_dev_jargon(&moments_view);

    // Save prompt dialog with empty error
    app.handle_key(key(KeyCode::Char('s')));
    app.handle_key(key(KeyCode::Enter));
    let save_view = render_to_string(&app, 110, 32);
    assert!(save_view.contains("New Save Point"), "{save_view}");
    assert!(
        save_view.contains("Please enter a short message"),
        "{save_view}"
    );
    assert_no_dev_jargon(&save_view);
}

#[test]
fn tab_and_backtab_cycle_views_and_h_l_cycle_panes() {
    let vault = TestVault::new();
    vault.write("notes/alpha.tmt", "=[ Alpha ]\nHello\n");
    vault.save_at("seed", TEST_NOW - 600);

    let mut app = vault.app();
    assert_eq!(app.view, View::Notes);
    assert_eq!(app.pane, Pane::NotesList);

    // Tab cycles views forward: Notes -> Trash -> Moments -> Notes.
    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.view, View::Trash);
    assert_eq!(app.pane, Pane::TrashList);

    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.view, View::Moments);
    assert_eq!(app.pane, Pane::MomentsList);

    app.handle_key(key(KeyCode::Tab));
    assert_eq!(app.view, View::Notes);
    assert_eq!(app.pane, Pane::NotesList);

    // BackTab cycles views in reverse: Notes -> Moments -> Trash -> Notes.
    app.handle_key(key(KeyCode::BackTab));
    assert_eq!(app.view, View::Moments);
    app.handle_key(key(KeyCode::BackTab));
    assert_eq!(app.view, View::Trash);
    app.handle_key(key(KeyCode::BackTab));
    assert_eq!(app.view, View::Notes);

    // l / Right cycle panes forward with wrap-around.
    assert_eq!(app.pane, Pane::NotesList);
    app.handle_key(key(KeyCode::Char('l')));
    assert_eq!(app.pane, Pane::Timeline);
    app.handle_key(key(KeyCode::Right));
    assert_eq!(app.pane, Pane::Detail);
    app.handle_key(key(KeyCode::Char('l')));
    assert_eq!(app.pane, Pane::NotesList);

    // h / Left cycle panes backward with wrap-around.
    app.handle_key(key(KeyCode::Char('h')));
    assert_eq!(app.pane, Pane::Detail);
    app.handle_key(key(KeyCode::Left));
    assert_eq!(app.pane, Pane::Timeline);
    app.handle_key(key(KeyCode::Char('h')));
    assert_eq!(app.pane, Pane::NotesList);
}

fn sample_switch_context(out_path: PathBuf) -> SwitchContext {
    SwitchContext {
        manifest: SwitchManifest {
            current: "history".to_owned(),
            targets: vec![
                SwitchTarget {
                    word: "history".to_owned(),
                    version: Some("0.1.0".to_owned()),
                    about: Some("Note-centred history viewer".to_owned()),
                },
                SwitchTarget {
                    word: "board".to_owned(),
                    version: Some("0.2.0".to_owned()),
                    about: Some("Kanban board for Tomet notes".to_owned()),
                },
                SwitchTarget {
                    word: "desk".to_owned(),
                    version: Some("0.3.0".to_owned()),
                    about: Some("Distraction-free writing desk".to_owned()),
                },
            ],
        },
        out_path,
    }
}

#[test]
fn switcher_hint_and_modal_render_when_switch_context_present() {
    let vault = TestVault::new();
    vault.write("notes/alpha.tmt", "=[ Alpha ]\nHello\n");
    vault.save_at("seed", TEST_NOW - 600);

    // Without switch_context, [x] Switch is absent and pressing x does nothing.
    let mut app_no_ctx = vault.app();
    let footer_no_ctx = render_to_string(&app_no_ctx, 160, 30);
    assert!(
        !footer_no_ctx.contains("[x] Switch"),
        "expected no [x] Switch hint without switch_context:\n{footer_no_ctx}"
    );
    app_no_ctx.handle_key(key(KeyCode::Char('x')));
    assert!(!app_no_ctx.switcher.is_open);

    // With switch_context, [x] Switch renders in the footer and x opens the modal.
    let out_file = NamedTempFile::new().unwrap();
    let mut app = vault
        .app()
        .with_switch_context(Some(sample_switch_context(out_file.path().to_path_buf())));

    let rendered = render_to_string(&app, 180, 30);
    assert!(
        rendered.contains("[x] Switch"),
        "expected [x] Switch hint in footer:\n{rendered}"
    );

    // Pressing x in filter mode or help modal does not open the switcher.
    app.handle_key(key(KeyCode::Char('/')));
    app.handle_key(key(KeyCode::Char('x')));
    assert!(!app.switcher.is_open);
    app.handle_key(key(KeyCode::Esc));

    app.handle_key(key(KeyCode::Char('?')));
    app.handle_key(key(KeyCode::Char('x')));
    assert!(!app.switcher.is_open);
    app.handle_key(key(KeyCode::Esc));

    // In normal mode, pressing x opens the switcher modal.
    app.handle_key(key(KeyCode::Char('x')));
    assert!(app.switcher.is_open);
    assert_eq!(app.switcher.selected, 1); // Skips "history" (is_current)

    let modal_rendered = render_to_string(&app, 120, 30);
    assert!(modal_rendered.contains("Switch Tool"));
    assert!(modal_rendered.contains("history"));
    assert!(modal_rendered.contains("board"));
    assert!(modal_rendered.contains("desk"));

    // Esc and x both close the switcher modal.
    app.handle_key(key(KeyCode::Esc));
    assert!(!app.switcher.is_open);
    app.handle_key(key(KeyCode::Char('x')));
    assert!(app.switcher.is_open);
    app.handle_key(key(KeyCode::Char('x')));
    assert!(!app.switcher.is_open);
}

#[test]
fn switcher_enter_writes_target_and_skips_current_tool() {
    let vault = TestVault::new();
    vault.write("notes/alpha.tmt", "=[ Alpha ]\nHello\n");
    vault.save_at("seed", TEST_NOW - 600);

    let out_file = NamedTempFile::new().unwrap();
    let out_path = out_file.path().to_path_buf();
    let mut app = vault
        .app()
        .with_switch_context(Some(sample_switch_context(out_path.clone())));

    app.handle_key(key(KeyCode::Char('x')));
    assert!(app.switcher.is_open);
    assert_eq!(app.switcher.selected, 1); // "board"

    // Move up to "history" (is_current) and press Enter: should neither write nor exit.
    app.handle_key(key(KeyCode::Char('k')));
    assert_eq!(app.switcher.selected, 0);
    app.handle_key(key(KeyCode::Enter));
    assert!(!app.should_quit);
    assert!(app.switcher.is_open);
    assert_eq!(std::fs::read_to_string(&out_path).unwrap(), "");

    // Move down twice to "desk" using j and Down, then back up/down, and confirm.
    app.handle_key(key(KeyCode::Char('j')));
    assert_eq!(app.switcher.selected, 1);
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.switcher.selected, 2); // "desk"
    app.handle_key(key(KeyCode::Up));
    assert_eq!(app.switcher.selected, 1); // "board"
    app.handle_key(key(KeyCode::Down));
    assert_eq!(app.switcher.selected, 2); // "desk"

    app.handle_key(key(KeyCode::Enter));
    assert!(app.should_quit);
    assert_eq!(std::fs::read_to_string(&out_path).unwrap(), "desk");
}
