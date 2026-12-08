use std::io::{self, BufRead, IsTerminal, Write};

use clap::{Args, Subcommand};
use forager_core::Kernel;
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{fail, finish, invoke};

const NOT_HERE: &str =
    "the wallet key is exported only by a person at an interactive terminal, without --json";

#[derive(Subcommand)]
pub enum WalletCommand {
    Show(ShowArgs),
    Export(ExportArgs),
}

#[derive(Args)]
pub struct ShowArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct ExportArgs {
    #[arg(long, hide = true)]
    json: bool,
}

pub fn run(command: WalletCommand) -> Exit {
    match command {
        WalletCommand::Show(args) => invoke("wallet.show", json!({}), args.json, |value| {
            value["address"].as_str().unwrap_or("—").to_owned()
        }),
        WalletCommand::Export(args) => export(&args),
    }
}

fn ask(question: &str) -> Option<String> {
    print!("{question}");
    io::stdout().flush().ok()?;
    let mut answer = String::new();
    io::stdin().lock().read_line(&mut answer).ok()?;
    Some(answer.trim().to_owned())
}

fn export(args: &ExportArgs) -> Exit {
    if args.json || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return fail(&Failure::new("needs_action", NOT_HERE), false);
    }
    let shown = Kernel::start().and_then(|mut kernel| kernel.call("wallet.show", json!({})));
    let address = match shown {
        Ok(Ok(value)) => value["address"].as_str().unwrap_or_default().to_owned(),
        other => return finish(other, false, |_| String::new()),
    };
    println!(
        "Export the wallet key\nThis writes the private key of {address} to a file. Anyone with it can move your USDC.\nAgents cannot do this. Only a person at this keyboard can."
    );
    let Some(last4) =
        ask("Type the last 4 characters of the address: ").filter(|typed| !typed.is_empty())
    else {
        return fail(
            &Failure::new("needs_action", "cancelled; nothing was written"),
            false,
        );
    };
    let Some(path) = ask("Write it to which file? ").filter(|typed| !typed.is_empty()) else {
        return fail(
            &Failure::new("needs_action", "cancelled; nothing was written"),
            false,
        );
    };
    let outcome = Kernel::start().and_then(|mut kernel| {
        kernel.call(
            "wallet.export",
            json!({"path": path, "last4": last4, "confirmed": true}),
        )
    });
    finish(outcome, false, written)
}

fn written(value: &Value) -> String {
    format!(
        "Written to {} (owner-only). Keep it somewhere safe and offline.",
        value["path"].as_str().unwrap_or("—")
    )
}
