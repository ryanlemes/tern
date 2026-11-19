use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tern::{config, routing::Request};

#[cfg(all(target_os = "macos", feature = "desktop"))]
mod desktop;

#[derive(Parser)]
#[command(version, about = "Tern — Every link, the right browser.")]
struct Cli {
    /// Override ~/.config/tern/config.toml.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Validate configuration without launching a browser.
    Validate,
    /// Explain the matching rule and target without launching a browser.
    Explain {
        url: String,
        #[arg(long)]
        source: Option<String>,
    },
    /// Print a starter TOML configuration to stdout.
    ExampleConfig,
    /// Launch the menu bar app and show its status window.
    Status,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Tern: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    // Finder/Launch Services may append a legacy process-serial-number argument.
    let cli = Cli::parse_from(
        std::env::args_os().filter(|arg| !arg.to_string_lossy().starts_with("-psn_")),
    );
    let config_path = || cli.config.map_or_else(config::default_path, Ok);
    match cli.command {
        Some(Command::ExampleConfig) => print!("{}", config::EXAMPLE),
        Some(Command::Validate) => {
            let router = config::read(&config_path()?)?;
            println!(
                "Valid: {} targets, {} rules. Fallback: {}",
                router.targets().len(),
                router.rule_count(),
                router.fallback()
            );
        }
        Some(Command::Explain { url, source }) => {
            let router = config::read(&config_path()?)?;
            let request = Request::parse(&url, source.as_deref())?;
            let decision = router.route(&request);
            println!("Rule: {}", decision.rule_name.unwrap_or("(fallback)"));
            println!(
                "Target: {} ({})",
                decision.target_name, decision.target.bundle_id
            );
            if let Some(profile) = &decision.target.profile {
                println!("Profile: {profile}");
            }
            println!("Incognito: {}", decision.target.incognito);
        }
        command => launch(config_path()?, matches!(command, Some(Command::Status)))
            .context("Cannot start the desktop app")?,
    }
    Ok(())
}

#[cfg(all(target_os = "macos", feature = "desktop"))]
fn launch(path: PathBuf, show_status: bool) -> Result<()> {
    desktop::run(path, show_status)
}

#[cfg(not(all(target_os = "macos", feature = "desktop")))]
fn launch(_: PathBuf, _: bool) -> Result<()> {
    anyhow::bail!(
        "The desktop app requires macOS and the desktop feature. The validate/explain commands work without it."
    )
}
