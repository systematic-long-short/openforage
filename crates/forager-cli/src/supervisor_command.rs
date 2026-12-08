use std::io::{BufRead, IsTerminal, Write};

use clap::{Args, Subcommand};
use forager_types::Exit;
use serde_json::{Value, json};

use crate::{JsonFlag, attached, invoke, pretty, text};

#[derive(Args)]
pub struct SupervisorArgs {
    #[command(subcommand)]
    pub action: Option<SupervisorCommand>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum SupervisorCommand {
    /// What the supervisor holds: the sandbox, the versions, today's spend and waiting proposals.
    Status(JsonFlag),
    /// Show recent supervisor decisions, automatic rollbacks and hosts read today.
    Log(JsonFlag),
    /// Accept a waiting change after interactive confirmation (person only).
    Accept(EntryArgs),
    /// Refuse a waiting change after interactive confirmation (person only).
    Refuse(EntryArgs),
}

#[derive(Args)]
pub struct EntryArgs {
    pub entry: String,
    #[arg(long)]
    pub json: bool,
}

pub fn run(args: &SupervisorArgs) -> Exit {
    match &args.action {
        None => {
            if !args.json && attached() {
                return forager_tui::run_at(forager_tui::StartTarget::Supervisor);
            }
            invoke("supervisor.status", json!({}), args.json, status_lines)
        }
        Some(SupervisorCommand::Status(flag)) => invoke(
            "supervisor.status",
            json!({}),
            flag.json || args.json,
            status_lines,
        ),
        Some(SupervisorCommand::Log(flag)) => {
            invoke("supervisor.log", json!({}), flag.json || args.json, pretty)
        }
        Some(SupervisorCommand::Accept(entry)) => {
            let confirmed = confirm_entry("Accept", &entry.entry);
            invoke(
                "supervisor.decide",
                json!({"entry": entry.entry, "accept": true, "confirmed": confirmed}),
                entry.json || args.json,
                pretty,
            )
        }
        Some(SupervisorCommand::Refuse(entry)) => {
            let confirmed = confirm_entry("Refuse", &entry.entry);
            invoke(
                "supervisor.decide",
                json!({"entry": entry.entry, "accept": false, "confirmed": confirmed}),
                entry.json || args.json,
                pretty,
            )
        }
    }
}

fn confirm_entry(verb: &str, entry: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{verb} waiting supervisor entry {entry}? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes")
}

fn status_lines(value: &Value) -> String {
    let reason = value["reason"]
        .as_str()
        .map_or_else(String::new, |reason| format!(" ({reason})"));
    let version = &value["version"];
    format!(
        "sandbox {}{reason}\nself-editing {}\nrelease {} · {} edits of its own\nplaybooks {}\nspent today {} of {}",
        text(value, &["sandbox"]),
        text(value, &["self_edit"]),
        text(version, &["release"]),
        version["own_edits"],
        playbooks(&version["playbooks"]),
        dollars(&value["spend"]["spent_usd"]),
        dollars(&value["spend"]["cap_usd"]),
    )
}

fn playbooks(versions: &Value) -> String {
    versions.as_object().map_or_else(
        || "—".to_owned(),
        |versions| {
            versions
                .iter()
                .map(|(miner, version)| format!("{miner} v{version}"))
                .collect::<Vec<_>>()
                .join(" · ")
        },
    )
}

fn dollars(amount: &Value) -> String {
    amount
        .as_f64()
        .map_or_else(|| "—".to_owned(), |amount| format!("${amount:.2}"))
}
