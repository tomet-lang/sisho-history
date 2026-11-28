use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sisho_history_vcs::{Backend, ChangeKind, Kind, open};
use tempfile::TempDir;

#[derive(Clone, Copy)]
enum RepoKind {
    Git,
    Jj,
}

fn run_checked(dir: &Path, program: &str, args: &[&str]) {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|err| panic!("required binary `{program}` failed to spawn: {err}"));
    assert!(
        out.status.success(),
        "`{program} {}` failed (status {}):\nstdout: {}\nstderr: {}",
        args.join(" "),
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}

fn init_repo(kind: RepoKind) -> (TempDir, Box<dyn Backend>) {
    let dir = tempfile::tempdir().expect("create tempdir");
    match kind {
        RepoKind::Git => {
            run_checked(dir.path(), "git", &["init", "-q"]);
            run_checked(dir.path(), "git", &["config", "user.name", "Alice"]);
            run_checked(
                dir.path(),
                "git",
                &["config", "user.email", "alice@example.com"],
            );
        }
        RepoKind::Jj => {
            run_checked(
                dir.path(),
                "jj",
                &["--no-pager", "--color", "never", "git", "init", "--quiet"],
            );
            run_checked(
                dir.path(),
                "jj",
                &[
                    "--no-pager",
                    "--color",
                    "never",
                    "config",
                    "set",
                    "--repo",
                    "user.name",
                    "Alice",
                ],
            );
            run_checked(
                dir.path(),
                "jj",
                &[
                    "--no-pager",
                    "--color",
                    "never",
                    "config",
                    "set",
                    "--repo",
                    "user.email",
                    "alice@example.com",
                ],
            );
            run_checked(
                dir.path(),
                "jj",
                &[
                    "--no-pager",
                    "--color",
                    "never",
                    "metaedit",
                    "--update-author",
                ],
            );
        }
    }
    let backend = open(dir.path()).expect("open initialized repo");
    assert_eq!(
        backend.kind(),
        match kind {
            RepoKind::Git => Kind::Git,
            RepoKind::Jj => Kind::Jj,
        }
    );
    (dir, backend)
}

fn for_each_backend(test: impl Fn(RepoKind)) {
    test(RepoKind::Git);
    test(RepoKind::Jj);
}

#[test]
fn detect_and_open_jj_wins_over_git() {
    let (_jj_dir, jj_backend) = init_repo(RepoKind::Jj);
    // `jj git init` creates both `.jj` and `.git` (colocated); jj must win.
    assert!(jj_backend.root().join(".jj").is_dir());
    assert!(jj_backend.root().join(".git").exists());
    assert_eq!(jj_backend.kind(), Kind::Jj);

    let git_only = tempfile::tempdir().unwrap();
    run_checked(git_only.path(), "git", &["init", "-q"]);
    let git_backend = open(git_only.path()).expect("open git repo");
    assert_eq!(git_backend.kind(), Kind::Git);

    let plain = tempfile::tempdir().unwrap();
    assert!(open(plain.path()).is_err());
}

#[test]
fn empty_repo_lists_no_save_points_or_deleted_notes() {
    for_each_backend(|kind| {
        let (_dir, backend) = init_repo(kind);
        assert!(backend.list_save_points(None).unwrap().is_empty());
        assert!(backend.list_save_points(Some(5)).unwrap().is_empty());
        assert!(backend.list_deleted_notes().unwrap().is_empty());
        assert!(
            backend
                .history_of(Path::new("missing.md"))
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn save_list_and_limit() {
    for_each_backend(|kind| {
        let (dir, backend) = init_repo(kind);

        fs::write(dir.path().join("note1.md"), "first\n").unwrap();
        let s1 = backend.save("first save point").unwrap();
        assert!(!s1.id.is_empty());
        assert!(!s1.short_id.is_empty());
        assert_eq!(s1.author, "Alice");
        assert!(s1.timestamp > 0);
        assert_eq!(s1.summary, "first save point");

        fs::write(dir.path().join("note2.md"), "second\n").unwrap();
        let s2 = backend.save("second save point").unwrap();

        fs::write(dir.path().join("note3.md"), "third\n").unwrap();
        let s3 = backend.save("third save point").unwrap();

        let all = backend.list_save_points(None).unwrap();
        assert_eq!(all, vec![s3.clone(), s2.clone(), s1]);

        let limited = backend.list_save_points(Some(2)).unwrap();
        assert_eq!(limited, vec![s3, s2]);

        let zero = backend.list_save_points(Some(0)).unwrap();
        assert!(zero.is_empty());
    });
}

#[test]
fn history_of_follows_renames_and_changed_files_reports_kinds() {
    for_each_backend(|kind| {
        let (dir, backend) = init_repo(kind);
        fs::create_dir_all(dir.path().join("notes")).unwrap();

        let original_body = "Line 1: Vault note\nLine 2: Important context\nLine 3: Details\n";
        fs::write(dir.path().join("notes/alpha.md"), original_body).unwrap();
        let s1 = backend.save("create alpha").unwrap();

        let edited_body =
            "Line 1: Vault note\nLine 2: Important context\nLine 3: Details\nLine 4: Added\n";
        fs::write(dir.path().join("notes/alpha.md"), edited_body).unwrap();
        let s2 = backend.save("edit alpha").unwrap();

        fs::rename(
            dir.path().join("notes/alpha.md"),
            dir.path().join("notes/beta.md"),
        )
        .unwrap();
        let s3 = backend.save("rename alpha to beta").unwrap();

        let final_body =
            "Line 1: Vault note\nLine 2: Important context\nLine 3: Updated\nLine 4: Added\n";
        fs::write(dir.path().join("notes/beta.md"), final_body).unwrap();
        let s4 = backend.save("edit beta").unwrap();

        fs::rename(
            dir.path().join("notes/beta.md"),
            dir.path().join("notes/gamma.md"),
        )
        .unwrap();
        let s5 = backend.save("rename beta to gamma").unwrap();

        // Check changed_files across all change kinds.
        let c1 = backend.changed_files(&s1).unwrap();
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].path, PathBuf::from("notes/alpha.md"));
        assert_eq!(c1[0].kind, ChangeKind::Added);

        let c2 = backend.changed_files(&s2).unwrap();
        assert_eq!(c2.len(), 1);
        assert_eq!(c2[0].path, PathBuf::from("notes/alpha.md"));
        assert_eq!(c2[0].kind, ChangeKind::Modified);

        let c3 = backend.changed_files(&s3).unwrap();
        assert_eq!(c3.len(), 1);
        assert_eq!(c3[0].path, PathBuf::from("notes/beta.md"));
        assert_eq!(
            c3[0].kind,
            ChangeKind::Renamed {
                from: PathBuf::from("notes/alpha.md"),
            }
        );

        // History of the twice-renamed note includes every prior path, newest first.
        let history = backend.history_of(Path::new("notes/gamma.md")).unwrap();
        assert_eq!(history.len(), 5);
        assert_eq!(history[0].save_point, s5);
        assert_eq!(history[0].path, PathBuf::from("notes/gamma.md"));
        assert_eq!(history[1].save_point, s4);
        assert_eq!(history[1].path, PathBuf::from("notes/beta.md"));
        assert_eq!(history[2].save_point, s3);
        assert_eq!(history[2].path, PathBuf::from("notes/beta.md"));
        assert_eq!(history[3].save_point, s2);
        assert_eq!(history[3].path, PathBuf::from("notes/alpha.md"));
        assert_eq!(history[4].save_point, s1);
        assert_eq!(history[4].path, PathBuf::from("notes/alpha.md"));

        // read_at retrieves exact bytes at each historical path.
        assert_eq!(
            backend.read_at(&s1, Path::new("notes/alpha.md")).unwrap(),
            original_body.as_bytes()
        );
        assert_eq!(
            backend.read_at(&s2, Path::new("notes/alpha.md")).unwrap(),
            edited_body.as_bytes()
        );
        assert_eq!(
            backend.read_at(&s3, Path::new("notes/beta.md")).unwrap(),
            edited_body.as_bytes()
        );
        assert_eq!(
            backend.read_at(&s4, Path::new("notes/beta.md")).unwrap(),
            final_body.as_bytes()
        );
        assert_eq!(
            backend.read_at(&s5, Path::new("notes/gamma.md")).unwrap(),
            final_body.as_bytes()
        );
    });
}

#[test]
fn read_at_preserves_raw_bytes_and_special_filenames() {
    for_each_backend(|kind| {
        let (dir, backend) = init_repo(kind);
        let rel = Path::new(r#"sub dir/note "quoted".bin"#);
        fs::create_dir_all(dir.path().join("sub dir")).unwrap();
        let raw_bytes: Vec<u8> = vec![0x00, 0x01, 0xff, b'h', b'i'];
        fs::write(dir.path().join(rel), &raw_bytes).unwrap();

        let sp = backend.save("add binary note").unwrap();
        assert_eq!(backend.read_at(&sp, rel).unwrap(), raw_bytes);
        assert!(
            backend
                .read_at(&sp, Path::new("does-not-exist.md"))
                .is_err()
        );
    });
}

#[test]
fn deleted_notes_and_restore_without_destroying_history() {
    for_each_backend(|kind| {
        let (dir, backend) = init_repo(kind);

        fs::create_dir_all(dir.path().join("archive")).unwrap();
        let v1 = b"original draft\n";
        let v2 = b"updated draft\n";
        fs::write(dir.path().join("archive/ephemeral.md"), v1).unwrap();
        let s1 = backend.save("add ephemeral").unwrap();

        fs::write(dir.path().join("archive/ephemeral.md"), v2).unwrap();
        let s2 = backend.save("update ephemeral").unwrap();

        fs::remove_file(dir.path().join("archive/ephemeral.md")).unwrap();
        let s3 = backend.save("delete ephemeral").unwrap();

        // changed_files reports Deleted.
        let c3 = backend.changed_files(&s3).unwrap();
        assert_eq!(c3.len(), 1);
        assert_eq!(c3[0].path, PathBuf::from("archive/ephemeral.md"));
        assert_eq!(c3[0].kind, ChangeKind::Deleted);

        // list_deleted_notes reports the deleted note and the save point that deleted it.
        let deleted = backend.list_deleted_notes().unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].path, PathBuf::from("archive/ephemeral.md"));
        assert_eq!(deleted[0].save_point, s3);

        // Restoring writes v1 into the working tree without destroying history or auto-saving.
        backend
            .restore(Path::new("archive/ephemeral.md"), &s1)
            .unwrap();
        assert_eq!(
            fs::read(dir.path().join("archive/ephemeral.md")).unwrap(),
            v1
        );
        // Save points list has NOT changed until caller calls save().
        assert_eq!(backend.list_save_points(None).unwrap().len(), 3);

        // Caller records the restore via save().
        let s4 = backend.save("restore ephemeral to v1").unwrap();
        let points = backend.list_save_points(None).unwrap();
        assert_eq!(points, vec![s4, s3, s2, s1]);

        // Once re-added by the restore save point, it is no longer listed as deleted.
        assert!(backend.list_deleted_notes().unwrap().is_empty());
    });
}
