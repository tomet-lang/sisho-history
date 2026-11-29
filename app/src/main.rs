use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sisho_history_core::{History, NoteContent, format_timestamp};
use sisho_sdk::{Capabilities, ExtensionInfo};

/// Friendly history viewer for a Tomet vault, over git and jj.
#[derive(Parser)]
#[command(
    name = "sisho-history",
    version,
    about = "Friendly history viewer for a Tomet vault, over git and jj"
)]
struct Cli {
    /// Disclose extension metadata for sisho.
    #[arg(long = "sisho-extension-info", hide = true)]
    sisho_extension_info: bool,

    /// Output board pane JSON for sisho-board and exit.
    #[arg(
        long = "sisho-board-pane",
        value_name = "PATH",
        num_args = 0..=1,
        default_missing_value = ".",
        hide = true
    )]
    sisho_board_pane: Option<PathBuf>,

    /// Vault directory to look at (defaults to ".").
    #[arg(short = 'C', long = "vault", global = true, default_value = ".")]
    vault: PathBuf,

    /// Subcommand to run; omit to launch the interactive TUI.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Show vault-wide save points, or the timeline of one note.
    Log {
        /// Optional vault-relative note path to trace across renames.
        note: Option<PathBuf>,
        /// Maximum number of save points to show.
        #[arg(short = 'n', long = "limit")]
        limit: Option<usize>,
    },
    /// View a note at a past save point (`NOTE@ID`).
    Show {
        /// Note and save point identifier in `NOTE@ID` form.
        target: String,
    },
    /// List deleted notes that have not been restored yet.
    Trash,
    /// Restore a note from a past save point (`NOTE@ID`) and record a new save point.
    Restore {
        /// Note and save point identifier in `NOTE@ID` form.
        target: String,
    },
    /// Record current vault changes as a new save point.
    Save {
        /// Friendly message describing this save point.
        #[arg(short = 'm', long = "message")]
        message: String,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let code = if err.use_stderr() {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            };
            let _ = err.print();
            return code;
        }
    };

    if cli.sisho_extension_info {
        let mut capabilities = Capabilities::new().with_tui(true).with_interactive(true);
        capabilities
            .extra
            .insert("board_pane".to_owned(), serde_json::Value::Bool(true));
        let info = ExtensionInfo::new(
            "history",
            env!("CARGO_PKG_VERSION"),
            "Friendly history viewer for a Tomet vault, over git and jj",
        )
        .with_capabilities(capabilities);
        if let Err(error) = info.print() {
            eprintln!("sisho-history: failed to write extension info: {error}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    if let Some(ref path) = cli.sisho_board_pane {
        let history = match History::open(path) {
            Ok(history) => history,
            Err(error) => return fail(error),
        };
        let pane = match sisho_history_board_pane::build_board_pane(
            &history,
            sisho_history_board_pane::DEFAULT_RECENT_LIMIT,
        ) {
            Ok(pane) => pane,
            Err(error) => return fail(error),
        };
        if let Err(error) = pane.print() {
            eprintln!("sisho-history: failed to write board pane: {error}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let Some(command) = cli.command else {
        let history = match History::open(&cli.vault) {
            Ok(history) => history,
            Err(error) => return fail(error),
        };
        if let Err(error) = sisho_history_tui::run(history) {
            eprintln!("sisho-history: {error}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    };

    run_command(&cli.vault, command)
}

fn run_command(vault: &Path, command: Command) -> ExitCode {
    if let Command::Save { ref message } = command
        && message.trim().is_empty()
    {
        eprintln!("sisho-history: save message cannot be empty");
        return ExitCode::from(2);
    }

    let parsed_target = match &command {
        Command::Show { target } | Command::Restore { target } => match parse_note_at_id(target) {
            Ok(pair) => Some(pair),
            Err(msg) => {
                eprintln!("sisho-history: invalid target '{target}': {msg}");
                return ExitCode::from(2);
            }
        },
        _ => None,
    };

    let history = match History::open(vault) {
        Ok(history) => history,
        Err(error) => {
            eprintln!("sisho-history: {error}");
            return ExitCode::from(1);
        }
    };

    match command {
        Command::Log { note: None, limit } => match history.moments(limit) {
            Ok(moments) => {
                if moments.is_empty() {
                    println!("No save points yet.");
                } else {
                    for sp in moments {
                        println!(
                            "{}  {}  {}  {}",
                            sp.short_id,
                            format_timestamp(sp.timestamp),
                            sp.author,
                            sp.summary
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => fail(error),
        },
        Command::Log {
            note: Some(note),
            limit,
        } => match history.history_of(&note) {
            Ok(mut entries) => {
                if let Some(n) = limit {
                    entries.truncate(n);
                }
                if entries.is_empty() {
                    println!("No save points found for {}.", note.display());
                } else {
                    for entry in entries {
                        let sp = &entry.save_point;
                        let mut line = format!(
                            "{}  {}  {}  {}",
                            sp.short_id,
                            format_timestamp(sp.timestamp),
                            sp.author,
                            sp.summary
                        );
                        if entry.path != note {
                            line.push_str(&format!("  [at {}]", entry.path.display()));
                        }
                        if let Some(from) = &entry.renamed_from {
                            line.push_str(&format!("  (renamed from {})", from.display()));
                        }
                        println!("{line}");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => fail(error),
        },
        Command::Show { .. } => {
            let (note, id) = parsed_target.expect("parsed above");
            match history.view_note_at(&note, id) {
                Ok(view) => {
                    let date = format_timestamp(view.save_point.timestamp);
                    match view.content {
                        NoteContent::Text { text, lossy } => {
                            let lossy_note = if lossy { " [lossy UTF-8]" } else { "" };
                            println!(
                                "Note: {} @ {} ({}) — {}{lossy_note}",
                                view.path.display(),
                                view.save_point.short_id,
                                date,
                                view.save_point.summary
                            );
                            println!();
                            print!("{text}");
                            if !text.is_empty() && !text.ends_with('\n') {
                                println!();
                            }
                        }
                        NoteContent::Binary { size, .. } => {
                            println!(
                                "Binary note: {} @ {} ({}, {size} bytes)",
                                view.path.display(),
                                view.save_point.short_id,
                                date
                            );
                        }
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => fail(error),
            }
        }
        Command::Trash => match history.trash() {
            Ok(deleted) => {
                if deleted.is_empty() {
                    println!("Trash is empty.");
                } else {
                    for note in deleted {
                        println!(
                            "{}  deleted at {} ({})  {}",
                            note.path.display(),
                            note.save_point.short_id,
                            format_timestamp(note.save_point.timestamp),
                            note.save_point.summary
                        );
                    }
                }
                ExitCode::SUCCESS
            }
            Err(error) => fail(error),
        },
        Command::Restore { .. } => {
            let (note, id) = parsed_target.expect("parsed above");
            match history.restore_ref(&note, id) {
                Ok(outcome) => {
                    println!(
                        "Restored {} to {} ({})",
                        outcome.path.display(),
                        outcome.restored_from.short_id,
                        format_timestamp(outcome.restored_from.timestamp)
                    );
                    println!(
                        "Recorded save point {}: {}",
                        outcome.recorded.short_id, outcome.recorded.summary
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => fail(error),
            }
        }
        Command::Save { message } => match history.save(&message) {
            Ok(sp) => {
                println!("Saved {}: {}", sp.short_id, sp.summary);
                ExitCode::SUCCESS
            }
            Err(error) => fail(error),
        },
    }
}

fn parse_note_at_id(spec: &str) -> std::result::Result<(PathBuf, &str), &'static str> {
    let Some((note, id)) = spec.rsplit_once('@') else {
        return Err("expected NOTE@ID (for example: notes/intro.tmt@a1b2c3)");
    };
    let note = note.trim();
    let id = id.trim();
    if note.is_empty() || id.is_empty() {
        return Err("both NOTE and ID in NOTE@ID must be non-empty");
    }
    Ok((PathBuf::from(note), id))
}

fn fail(error: sisho_history_core::Error) -> ExitCode {
    eprintln!("sisho-history: {error}");
    ExitCode::from(1)
}
