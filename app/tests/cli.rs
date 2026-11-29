use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use tempfile::TempDir;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_sisho-history")
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git binary must run");
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_git_vault() -> TempDir {
    let dir = tempfile::tempdir().expect("create tempdir");
    run_git(dir.path(), &["init", "-q"]);
    run_git(dir.path(), &["config", "user.name", "Alice"]);
    run_git(dir.path(), &["config", "user.email", "alice@example.com"]);
    dir
}

fn run_cli(cwd: &Path, args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("sisho-history binary must run")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn no_args_requires_terminal_and_rejects_non_vault() {
    let vault = init_git_vault();
    let non_tty = run_cli(vault.path(), &[]);
    assert_eq!(non_tty.status.code(), Some(1));
    assert!(
        stderr(&non_tty).contains("requires a terminal"),
        "got stderr: {}",
        stderr(&non_tty)
    );

    let plain = tempfile::tempdir().unwrap();
    let err = run_cli(plain.path(), &[]);
    assert_eq!(err.status.code(), Some(1));
    assert!(!stderr(&err).is_empty());
}

#[test]
fn extension_info_discloses_history_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let out = run_cli(dir.path(), &["--sisho-extension-info"]);
    assert_eq!(out.status.code(), Some(0));
    let text = stdout(&out);
    assert!(text.contains("\"word\": \"history\""), "got: {text}");
    assert!(text.contains("\"board_pane\": true"), "got: {text}");
}

#[test]
fn save_log_show_trash_and_restore_workflow() {
    let vault = init_git_vault();
    fs::create_dir_all(vault.path().join("notes")).unwrap();

    fs::write(vault.path().join("notes/alpha.tmt"), "=[ Alpha ]\nv1\n").unwrap();
    let s1_out = run_cli(vault.path(), &["save", "-m", "initial note"]);
    assert_eq!(s1_out.status.code(), Some(0), "{}", stderr(&s1_out));
    let s1_text = stdout(&s1_out);
    assert!(s1_text.starts_with("Saved "), "got: {s1_text}");
    let s1_id = s1_text
        .strip_prefix("Saved ")
        .unwrap()
        .split(':')
        .next()
        .unwrap()
        .trim()
        .to_owned();

    fs::write(vault.path().join("notes/alpha.tmt"), "=[ Alpha ]\nv2\n").unwrap();
    let s2_out = run_cli(vault.path(), &["save", "-m", "update note"]);
    assert_eq!(s2_out.status.code(), Some(0), "{}", stderr(&s2_out));

    // Vault-wide log lists both save points.
    let vault_log = run_cli(vault.path(), &["log"]);
    assert_eq!(vault_log.status.code(), Some(0));
    let vault_log_text = stdout(&vault_log);
    assert!(vault_log_text.contains("initial note"));
    assert!(vault_log_text.contains("update note"));

    // Note log with limit shows newest first.
    let note_log = run_cli(vault.path(), &["log", "notes/alpha.tmt", "-n", "1"]);
    assert_eq!(note_log.status.code(), Some(0));
    let note_log_text = stdout(&note_log);
    assert!(note_log_text.contains("update note"));
    assert!(!note_log_text.contains("initial note"));

    // Show past moment.
    let show_arg = format!("notes/alpha.tmt@{s1_id}");
    let show_out = run_cli(vault.path(), &["show", &show_arg]);
    assert_eq!(show_out.status.code(), Some(0), "{}", stderr(&show_out));
    let show_text = stdout(&show_out);
    assert!(show_text.contains("=[ Alpha ]\nv1\n"));

    // Delete the note and verify trash.
    fs::remove_file(vault.path().join("notes/alpha.tmt")).unwrap();
    let s3_out = run_cli(vault.path(), &["save", "-m", "remove alpha"]);
    assert_eq!(s3_out.status.code(), Some(0));

    let trash_out = run_cli(vault.path(), &["trash"]);
    assert_eq!(trash_out.status.code(), Some(0));
    assert!(stdout(&trash_out).contains("notes/alpha.tmt"));

    // Restore deleted note from s1 and verify a new save point was recorded.
    let restore_out = run_cli(vault.path(), &["restore", &show_arg]);
    assert_eq!(
        restore_out.status.code(),
        Some(0),
        "{}",
        stderr(&restore_out)
    );
    let restore_text = stdout(&restore_out);
    assert!(restore_text.contains("Restored notes/alpha.tmt to"));
    assert!(restore_text.contains("Recorded save point"));
    assert!(restore_text.contains("Restore notes/alpha.tmt to"));
    assert_eq!(
        fs::read_to_string(vault.path().join("notes/alpha.tmt")).unwrap(),
        "=[ Alpha ]\nv1\n"
    );

    // Trash is now empty again.
    let trash_after = run_cli(vault.path(), &["trash"]);
    assert_eq!(trash_after.status.code(), Some(0));
    assert!(stdout(&trash_after).contains("Trash is empty."));

    // Rename note and verify `log` + `show` follow the rename.
    fs::rename(
        vault.path().join("notes/alpha.tmt"),
        vault.path().join("notes/omega.tmt"),
    )
    .unwrap();
    let rename_save = run_cli(vault.path(), &["save", "-m", "rename alpha to omega"]);
    assert_eq!(rename_save.status.code(), Some(0));

    let omega_log = run_cli(vault.path(), &["log", "notes/omega.tmt"]);
    assert_eq!(omega_log.status.code(), Some(0));
    let omega_log_text = stdout(&omega_log);
    assert!(omega_log_text.contains("renamed from notes/alpha.tmt"));
    assert!(omega_log_text.contains("initial note"));

    let show_renamed = run_cli(vault.path(), &["show", &format!("notes/omega.tmt@{s1_id}")]);
    assert_eq!(show_renamed.status.code(), Some(0));
    assert!(stdout(&show_renamed).contains("=[ Alpha ]\nv1\n"));
}

#[test]
fn exit_codes_distinguish_usage_and_operational_errors() {
    let vault = init_git_vault();

    // Usage errors -> exit code 2.
    for args in [
        vec!["unknown-subcommand"],
        vec!["save"],
        vec!["save", "-m", "   "],
        vec!["show", "missing_at"],
        vec!["show", "@id"],
        vec!["restore", "note@"],
    ] {
        let out = run_cli(vault.path(), &args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit code 2 for args {args:?}, got {:?} (stderr: {})",
            out.status.code(),
            stderr(&out)
        );
    }

    // Operational errors -> exit code 1.
    fs::write(vault.path().join("a.tmt"), "=[ A ]\n").unwrap();
    let save_out = run_cli(vault.path(), &["save", "-m", "add a"]);
    assert_eq!(save_out.status.code(), Some(0));

    let missing_moment = run_cli(vault.path(), &["show", "a.tmt@deadbeef"]);
    assert_eq!(missing_moment.status.code(), Some(1));

    let missing_note = run_cli(vault.path(), &["restore", "missing.tmt@HEAD"]);
    assert_eq!(missing_note.status.code(), Some(1));
}

#[test]
fn board_pane_outputs_recent_save_points_json() {
    let vault = init_git_vault();

    // Empty vault yields placeholder item.
    let empty_out = run_cli(vault.path(), &["--sisho-board-pane"]);
    assert_eq!(empty_out.status.code(), Some(0), "{}", stderr(&empty_out));
    let empty_json = stdout(&empty_out);
    assert!(
        empty_json.contains("\"title\": \"Recent Save Points\""),
        "got: {empty_json}"
    );
    assert!(
        empty_json.contains("No save points yet"),
        "got: {empty_json}"
    );

    // Save a note and query with explicit path from another directory.
    fs::write(vault.path().join("note.tmt"), "=[ Note ]\nhello\n").unwrap();
    let save_out = run_cli(vault.path(), &["save", "-m", "first save point"]);
    assert_eq!(save_out.status.code(), Some(0), "{}", stderr(&save_out));

    let other_dir = tempfile::tempdir().unwrap();
    let path_str = vault.path().to_str().unwrap();
    let pane_out = run_cli(other_dir.path(), &["--sisho-board-pane", path_str]);
    assert_eq!(pane_out.status.code(), Some(0), "{}", stderr(&pane_out));
    let pane_json = stdout(&pane_out);
    assert!(
        pane_json.contains("\"title\": \"Recent Save Points\""),
        "got: {pane_json}"
    );
    assert!(
        pane_json.contains("\"value\": \"first save point\""),
        "got: {pane_json}"
    );
}
