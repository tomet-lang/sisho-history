//! Subprocess runner for `sisho-history-vcs`.
//!
//! This is the single point in the workspace where `std::process` is used.

use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};

/// Run `program` with `args` in `root`, returning the raw [`Output`].
pub(crate) fn run_output(root: &Path, program: &str, args: &[&str]) -> Result<Output> {
    Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("failed to spawn `{program}` in {}", root.display()))
}

/// Run `program` with `args` in `root`, failing if it exits non-zero, and return stdout.
pub(crate) fn run(root: &Path, program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let out = run_output(root, program, args)?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            bail!("{program} exited with status {}", out.status);
        }
        bail!("{program} failed: {detail}");
    }
    Ok(out.stdout)
}
