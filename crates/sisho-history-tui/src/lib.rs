//! Ratatui terminal UI for `sisho-history`.
//!
//! This crate sits in Layer 2 and is the sole owner of `ratatui` and
//! `crossterm` in `crates/*`. Terminal setup/teardown lives in [`screen`], the
//! pure state machine in [`app`], and pure buffer rendering in [`ui`].

#![warn(missing_docs)]

pub mod app;
pub mod screen;
pub mod ui;

#[cfg(test)]
mod tests;

use std::io::{self, IsTerminal};
use std::time::Duration;

use crossterm::event::{self, Event};
use sisho_history_core::History;

pub use app::{
    Action, App, DetailMode, DetailPayload, Dialog, Pane, RecentNote, RestoreTarget, StatusKind,
    StatusMessage, View, key_to_action,
};
pub use screen::{Screen, restore_terminal};

/// Launches the interactive `sisho-history` TUI for `history`.
///
/// Requires both standard input and standard output to be interactive
/// terminals; otherwise returns a friendly error without altering terminal
/// state.
pub fn run(history: History) -> anyhow::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        anyhow::bail!(
            "interactive TUI requires a terminal (use `sisho-history --help` for non-interactive commands)"
        );
    }

    let mut screen = Screen::enter()?;
    let mut app = App::new(history);

    while !app.should_quit {
        screen.terminal.draw(|frame| ui::draw(frame, &app))?;

        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
        {
            app.handle_key(key);
        }
    }

    Ok(())
}
