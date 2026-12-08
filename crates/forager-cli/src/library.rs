use clap::{Args, Subcommand};
use forager_core::pypi_upgrade;
use forager_types::Exit;
use serde_json::Value;

#[derive(Subcommand)]
pub enum LibraryCommand {
    /// Shows the installed openforage library, newest `PyPI` release, deprecation status, mode, and any missing capabilities.
    Status(JsonOnly),
    /// Checks `PyPI` for updates and upgrades automatically if behind or deprecated.
    Check(UpdateOnly),
    /// Installs the newest compatible non-yanked openforage wheel from `PyPI` with smoke verification and automatic rollback.
    Update(UpdateOnly),
    /// Holds a specific openforage version until unpinned or deprecated by the server.
    Pin(PinArgs),
    /// Returns to automatic tracking of the newest compatible `PyPI` release.
    Unpin(JsonOnly),
    /// Returns to the version installed before the last upgrade.
    Rollback(JsonOnly),
}

#[derive(Args)]
pub struct JsonOnly {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct UpdateOnly {
    /// Force reinstall even if the target version is already installed or on cooldown.
    #[arg(long)]
    force: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct PinArgs {
    version: String,
    #[arg(long)]
    json: bool,
}

pub fn run(command: &LibraryCommand) -> Exit {
    let (json, outcome) = match command {
        LibraryCommand::Status(args) => (args.json, pypi_upgrade::status()),
        LibraryCommand::Check(args) | LibraryCommand::Update(args) => {
            (args.json, pypi_upgrade::ensure_current(None, args.force, false))
        }
        LibraryCommand::Pin(args) => (
            args.json,
            pypi_upgrade::ensure_current(Some(&args.version), false, false),
        ),
        LibraryCommand::Unpin(args) => (args.json, pypi_upgrade::unpin()),
        LibraryCommand::Rollback(args) => (args.json, pypi_upgrade::rollback()),
    };
    match outcome {
        Ok(value) => {
            print_value(&value, json);
            Exit::Done
        }
        Err(failure) => crate::fail(&failure, json),
    }
}

fn print_value(value: &Value, json: bool) {
    if json {
        println!("{value}");
        return;
    }
    if let Value::Object(fields) = value {
        for (name, field) in fields {
            println!("{name}: {field}");
        }
    }
}
