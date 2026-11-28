use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use sisho_sdk::{Capabilities, ExtensionInfo};

/// A friendly history viewer for a Tomet vault, over git and jj.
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

    /// Vault directory to look at (defaults to ".").
    #[arg(default_value = ".")]
    path: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if cli.sisho_extension_info {
        let info = ExtensionInfo::new(
            "history",
            env!("CARGO_PKG_VERSION"),
            "Friendly history viewer for a Tomet vault, over git and jj",
        )
        .with_capabilities(Capabilities::new().with_tui(true).with_interactive(true));
        if let Err(error) = info.print() {
            eprintln!("sisho-history: failed to write extension info: {error}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    match sisho_history_vcs::detect(&cli.path) {
        Ok(kind) => {
            println!("{kind:?} vault at {} (interface not built yet)", cli.path.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("sisho-history: {error}");
            ExitCode::from(1)
        }
    }
}
