//! Git backend implementation shelling out to `git`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::{
    Backend, ChangeKind, ChangedFile, DeletedNote, HistoryEntry, Kind, SavePoint,
    collect_deleted_notes, parse_save_point_fields, process, rel_path_slash,
};

const COMMIT_FORMAT: &str = "%H%x1f%h%x1f%an%x1f%at%x1f%s";
const COMMIT_CHANGES_FORMAT: &str = "%x1d%H%x1f%h%x1f%an%x1f%at%x1f%s%x1e";

const GROUP_SEP: u8 = 0x1d;
const RECORD_SEP: u8 = 0x1e;

/// Version-control backend backed by the `git` CLI.
pub(crate) struct GitBackend {
    root: PathBuf,
}

impl GitBackend {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        process::run(&self.root, "git", args)
    }

    /// Return `true` if the repository has at least one commit on `HEAD`.
    fn has_head(&self) -> Result<bool> {
        let out = process::run_output(
            &self.root,
            "git",
            &["rev-parse", "--verify", "--quiet", "HEAD"],
        )?;
        if out.status.success() {
            return Ok(true);
        }
        // Verify this is actually a working git repository rather than masking an invalid repo.
        self.git(&["rev-parse", "--git-dir"])
            .context("invalid git repository")?;
        Ok(false)
    }
}

impl Backend for GitBackend {
    fn kind(&self) -> Kind {
        Kind::Git
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn list_save_points(&self, limit: Option<usize>) -> Result<Vec<SavePoint>> {
        if limit == Some(0) || !self.has_head()? {
            return Ok(Vec::new());
        }

        let format_arg = format!("--format={COMMIT_FORMAT}");
        let mut args = vec!["log", "-z", &format_arg];
        let limit_str;
        if let Some(n) = limit {
            limit_str = n.to_string();
            args.push("-n");
            args.push(&limit_str);
        }

        let out = self.git(&args).context("failed to list git save points")?;
        parse_save_points_z(&out)
    }

    fn history_of(&self, path: &Path) -> Result<Vec<HistoryEntry>> {
        let rel = rel_path_slash(path)?;
        if !self.has_head()? {
            return Ok(Vec::new());
        }

        let format_arg = format!("--format={COMMIT_CHANGES_FORMAT}");
        let out = self
            .git(&[
                "log",
                "--follow",
                "--diff-filter=AMRC",
                "-z",
                "--name-status",
                &format_arg,
                "--",
                &rel,
            ])
            .with_context(|| format!("failed to read git history for '{rel}'"))?;

        let commits = parse_commits_with_changes_z(&out)?;
        let entries = commits
            .into_iter()
            .filter_map(|(save_point, changes)| {
                changes.into_iter().next().map(|change| HistoryEntry {
                    save_point,
                    path: change.path,
                })
            })
            .collect();
        Ok(entries)
    }

    fn changed_files(&self, save_point: &SavePoint) -> Result<Vec<ChangedFile>> {
        let out = self
            .git(&[
                "diff-tree",
                "--no-commit-id",
                "-r",
                "--root",
                "-M",
                "--first-parent",
                "-m",
                "--name-status",
                "-z",
                &save_point.id,
            ])
            .with_context(|| format!("failed to list changed files at {}", save_point.short_id))?;

        parse_name_status_z(&out)
    }

    fn read_at(&self, save_point: &SavePoint, path: &Path) -> Result<Vec<u8>> {
        let rel = rel_path_slash(path)?;
        let spec = format!("{}:{rel}", save_point.id);
        self.git(&["cat-file", "blob", &spec]).with_context(|| {
            format!(
                "failed to read '{rel}' at save point {}",
                save_point.short_id
            )
        })
    }

    fn list_deleted_notes(&self) -> Result<Vec<DeletedNote>> {
        if !self.has_head()? {
            return Ok(Vec::new());
        }

        let format_arg = format!("--format={COMMIT_CHANGES_FORMAT}");
        let out = self
            .git(&[
                "log",
                "-M",
                "--first-parent",
                "-m",
                "-z",
                "--name-status",
                &format_arg,
            ])
            .context("failed to scan git history for deleted notes")?;

        let commits = parse_commits_with_changes_z(&out)?;
        Ok(collect_deleted_notes(commits))
    }

    fn save(&self, message: &str) -> Result<SavePoint> {
        if message.trim().is_empty() {
            bail!("save point message cannot be empty");
        }

        self.git(&["add", "-A"])
            .context("failed to stage vault changes")?;
        self.git(&["commit", "-m", message])
            .context("failed to record git save point")?;

        let format_arg = format!("--format={COMMIT_FORMAT}");
        let out = self
            .git(&["log", "-n", "1", "-z", &format_arg, "HEAD"])
            .context("failed to read newly created git save point")?;
        let mut points = parse_save_points_z(&out)?;
        points
            .pop()
            .context("git did not return the newly created save point")
    }
}

fn parse_save_points_z(raw: &[u8]) -> Result<Vec<SavePoint>> {
    let mut points = Vec::new();
    for chunk in raw.split(|&b| b == 0) {
        if chunk.is_empty() {
            continue;
        }
        let text =
            std::str::from_utf8(chunk).context("git save point metadata is not valid UTF-8")?;
        points.push(parse_save_point_fields(text)?);
    }
    Ok(points)
}

fn parse_commits_with_changes_z(raw: &[u8]) -> Result<Vec<(SavePoint, Vec<ChangedFile>)>> {
    let mut commits = Vec::new();
    for group in raw.split(|&b| b == GROUP_SEP) {
        if group.is_empty() {
            continue;
        }
        let Some(rec_pos) = group.iter().position(|&b| b == RECORD_SEP) else {
            bail!("malformed git log record: missing header separator");
        };
        let header = std::str::from_utf8(&group[..rec_pos])
            .context("git commit metadata is not valid UTF-8")?;
        let save_point = parse_save_point_fields(header)?;

        let mut rest = &group[rec_pos + 1..];
        while let Some(&first) = rest.first() {
            if first == b'\n' || first == 0 {
                rest = &rest[1..];
            } else {
                break;
            }
        }
        let changes = parse_name_status_z(rest)?;
        commits.push((save_point, changes));
    }
    Ok(commits)
}

fn parse_name_status_z(raw: &[u8]) -> Result<Vec<ChangedFile>> {
    let tokens: Vec<&str> = raw
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| std::str::from_utf8(slice).context("git path output is not valid UTF-8"))
        .collect::<Result<_>>()?;

    let mut changes = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status = tokens[i];
        i += 1;

        if status.starts_with('R') {
            let from = tokens
                .get(i)
                .context("missing source path in git rename status")?;
            let to = tokens
                .get(i + 1)
                .context("missing destination path in git rename status")?;
            i += 2;
            changes.push(ChangedFile {
                path: PathBuf::from(to),
                kind: ChangeKind::Renamed {
                    from: PathBuf::from(from),
                },
            });
        } else if status.starts_with('C') {
            let _from = tokens
                .get(i)
                .context("missing source path in git copy status")?;
            let to = tokens
                .get(i + 1)
                .context("missing destination path in git copy status")?;
            i += 2;
            changes.push(ChangedFile {
                path: PathBuf::from(to),
                kind: ChangeKind::Added,
            });
        } else {
            let path = tokens
                .get(i)
                .with_context(|| format!("missing path for git status '{status}'"))?;
            i += 1;
            let kind = match status {
                "A" => ChangeKind::Added,
                "M" | "T" => ChangeKind::Modified,
                "D" => ChangeKind::Deleted,
                other => bail!("unsupported git diff status '{other}'"),
            };
            changes.push(ChangedFile {
                path: PathBuf::from(path),
                kind,
            });
        }
    }
    Ok(changes)
}
