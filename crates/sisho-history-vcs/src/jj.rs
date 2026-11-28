//! Jujutsu (`jj`) backend implementation shelling out to `jj`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{
    Backend, ChangeKind, ChangedFile, DeletedNote, HistoryEntry, Kind, SavePoint,
    collect_deleted_notes, normalize_rel_path, parse_save_point_fields, process, rel_path_slash,
};

/// Ancestors of `@`, excluding the virtual root commit and an undescribed working copy.
const HISTORY_REVSET: &str = r#"::@ ~ root() ~ (@ & description(exact:""))"#;

const SAVE_POINT_TEMPLATE: &str = concat!(
    r#"commit_id ++ "\x1f" ++ change_id.short(8) ++ "\x1f" ++ author.name() ++ "\x1f" ++ "#,
    r#"author.timestamp().utc().format("%s") ++ "\x1f" ++ description.first_line() ++ "\x1e""#,
);

const DIFF_LIST_EXPR: &str = r#"self.diff().files().map(|e| e.status() ++ "\x1f" ++ e.path() ++ "\x1f" ++ e.source().path()).join("\x1d")"#;

const SAVE_POINT_WITH_DIFF_TEMPLATE: &str = concat!(
    r#"commit_id ++ "\x1f" ++ change_id.short(8) ++ "\x1f" ++ author.name() ++ "\x1f" ++ "#,
    r#"author.timestamp().utc().format("%s") ++ "\x1f" ++ description.first_line() ++ "\x1c" ++ "#,
    r#"self.diff().files().map(|e| e.status() ++ "\x1f" ++ e.path() ++ "\x1f" ++ e.source().path()).join("\x1d") ++ "\x1e""#,
);

const FILE_SEP: char = '\x1c';
const GROUP_SEP: char = '\x1d';
const RECORD_SEP: char = '\x1e';
const FIELD_SEP: char = '\x1f';

/// Version-control backend backed by the `jj` CLI.
pub(crate) struct JjBackend {
    root: PathBuf,
}

impl JjBackend {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn jj(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut full_args = Vec::with_capacity(args.len() + 3);
        full_args.extend_from_slice(&["--no-pager", "--color", "never"]);
        full_args.extend_from_slice(args);
        process::run(&self.root, "jj", &full_args)
    }

    fn log_with_diffs(&self, revset: &str) -> Result<Vec<(SavePoint, Vec<ChangedFile>)>> {
        let out = self
            .jj(&[
                "log",
                "--no-graph",
                "-r",
                revset,
                "-T",
                SAVE_POINT_WITH_DIFF_TEMPLATE,
            ])
            .context("failed to read jj history")?;
        let text = std::str::from_utf8(&out).context("jj log output is not valid UTF-8")?;

        let mut commits = Vec::new();
        for record in text.split(RECORD_SEP) {
            if record.is_empty() {
                continue;
            }
            let Some((header, diff_raw)) = record.split_once(FILE_SEP) else {
                bail!("malformed jj log record: missing diff separator");
            };
            let save_point = parse_save_point_fields(header)?;
            let changes = parse_diff_entries(diff_raw)?;
            commits.push((save_point, changes));
        }
        Ok(commits)
    }
}

impl Backend for JjBackend {
    fn kind(&self) -> Kind {
        Kind::Jj
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn list_save_points(&self, limit: Option<usize>) -> Result<Vec<SavePoint>> {
        if limit == Some(0) {
            return Ok(Vec::new());
        }

        let mut args = vec![
            "log",
            "--no-graph",
            "-r",
            HISTORY_REVSET,
            "-T",
            SAVE_POINT_TEMPLATE,
        ];
        let limit_str;
        if let Some(n) = limit {
            limit_str = n.to_string();
            args.push("-n");
            args.push(&limit_str);
        }

        let out = self.jj(&args).context("failed to list jj save points")?;
        parse_save_points(&out)
    }

    fn history_of(&self, path: &Path) -> Result<Vec<HistoryEntry>> {
        let mut target = normalize_rel_path(path)?;
        let commits = self.log_with_diffs(HISTORY_REVSET)?;

        let mut history = Vec::new();
        for (save_point, changes) in commits {
            let Some(matched) = changes.into_iter().find(|entry| entry.path == target) else {
                continue;
            };
            match matched.kind {
                ChangeKind::Added | ChangeKind::Modified => {
                    history.push(HistoryEntry {
                        save_point,
                        path: target.clone(),
                    });
                }
                ChangeKind::Renamed { from } => {
                    history.push(HistoryEntry {
                        save_point,
                        path: target.clone(),
                    });
                    target = from;
                }
                ChangeKind::Deleted => {
                    // Deletion commits have no readable note content at that save point;
                    // deleted notes are surfaced by `list_deleted_notes`.
                }
            }
        }
        Ok(history)
    }

    fn changed_files(&self, save_point: &SavePoint) -> Result<Vec<ChangedFile>> {
        let out = self
            .jj(&[
                "log",
                "--no-graph",
                "-r",
                &save_point.id,
                "-T",
                DIFF_LIST_EXPR,
            ])
            .with_context(|| format!("failed to list changed files at {}", save_point.short_id))?;
        let text = std::str::from_utf8(&out).context("jj diff output is not valid UTF-8")?;
        parse_diff_entries(text)
    }

    fn read_at(&self, save_point: &SavePoint, path: &Path) -> Result<Vec<u8>> {
        let rel = rel_path_slash(path)?;
        let fileset = format!("root-file:\"{}\"", escape_jj_string(&rel));
        self.jj(&["file", "show", "-r", &save_point.id, &fileset])
            .with_context(|| {
                format!(
                    "failed to read '{rel}' at save point {}",
                    save_point.short_id
                )
            })
    }

    fn list_deleted_notes(&self) -> Result<Vec<DeletedNote>> {
        let commits = self.log_with_diffs(HISTORY_REVSET)?;
        Ok(collect_deleted_notes(commits))
    }

    fn save(&self, message: &str) -> Result<SavePoint> {
        if message.trim().is_empty() {
            bail!("save point message cannot be empty");
        }

        let msg_arg = format!("--message={message}");
        self.jj(&["describe", &msg_arg])
            .context("failed to describe jj working copy")?;
        self.jj(&["new", "--quiet"])
            .context("failed to advance jj working copy")?;

        let out = self
            .jj(&["log", "--no-graph", "-r", "@-", "-T", SAVE_POINT_TEMPLATE])
            .context("failed to read newly created jj save point")?;
        let mut points = parse_save_points(&out)?;
        points
            .pop()
            .context("jj did not return the newly created save point")
    }
}

fn parse_save_points(raw: &[u8]) -> Result<Vec<SavePoint>> {
    let text = std::str::from_utf8(raw).context("jj log output is not valid UTF-8")?;
    let mut points = Vec::new();
    for record in text.split(RECORD_SEP) {
        if record.is_empty() {
            continue;
        }
        points.push(parse_save_point_fields(record)?);
    }
    Ok(points)
}

fn parse_diff_entries(raw: &str) -> Result<Vec<ChangedFile>> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }

    let mut changes = Vec::new();
    for item in raw.split(GROUP_SEP) {
        if item.is_empty() {
            continue;
        }
        let mut parts = item.splitn(3, FIELD_SEP);
        let status = parts.next().context("missing status in jj diff entry")?;
        let path = parts.next().context("missing path in jj diff entry")?;
        let source = parts
            .next()
            .context("missing source path in jj diff entry")?;

        let kind = match status {
            "added" | "copied" => ChangeKind::Added,
            "modified" => ChangeKind::Modified,
            "removed" => ChangeKind::Deleted,
            "renamed" => ChangeKind::Renamed {
                from: PathBuf::from(source),
            },
            other => bail!("unsupported jj diff status '{other}'"),
        };
        changes.push(ChangedFile {
            path: PathBuf::from(path),
            kind,
        });
    }
    Ok(changes)
}

fn escape_jj_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            other => out.push(other),
        }
    }
    out
}
