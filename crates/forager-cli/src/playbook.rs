use clap::{Args, Subcommand};
use forager_core::{Kernel, KernelError};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{finish, invoke, text};

const MINERS: [&str; 2] = ["signals", "views"];

#[derive(Subcommand)]
pub enum PlaybookCommand {
    Show(ShowArgs),
    Diff(DiffArgs),
    Rollback(RollbackArgs),
    Export(PathArgs),
    Import(PathArgs),
}

#[derive(Args)]
pub struct ShowArgs {
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct DiffArgs {
    miner: String,
    a: String,
    b: String,
}

#[derive(Args)]
pub struct RollbackArgs {
    id: String,
    #[arg(long)]
    miner: Option<String>,
}

#[derive(Args)]
pub struct PathArgs {
    path: String,
}

pub fn run(command: PlaybookCommand) -> Exit {
    match command {
        PlaybookCommand::Show(args) => invoke("playbook.show", json!({}), args.json, show_text),
        PlaybookCommand::Diff(args) => invoke(
            "playbook.diff",
            json!({"miner": args.miner, "a": args.a, "b": args.b}),
            false,
            diff_text,
        ),
        PlaybookCommand::Rollback(args) => confirmed(
            "playbook.rollback",
            &json!({"entry_id": args.id, "miner": args.miner}),
            rollback_text,
        ),
        PlaybookCommand::Export(args) => invoke(
            "playbook.export",
            json!({"path": args.path}),
            false,
            export_text,
        ),
        PlaybookCommand::Import(args) => {
            confirmed("playbook.import", &json!({"path": args.path}), import_text)
        }
    }
}

fn confirmed(name: &str, args: &Value, line: fn(&Value) -> String) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| ask_then_call(&mut kernel, name, args));
    finish(outcome, false, line)
}

fn ask_then_call(
    kernel: &mut Kernel,
    name: &str,
    args: &Value,
) -> Result<Result<Value, Failure>, KernelError> {
    match kernel.call(name, with_confirmed(args, false))? {
        Err(failure) if failure.kind == "needs_action" && person_agrees(&failure.message) => {
            kernel.call(name, with_confirmed(args, true))
        }
        other => Ok(other),
    }
}

fn with_confirmed(args: &Value, confirmed: bool) -> Value {
    let mut value = args.clone();
    value["confirmed"] = Value::Bool(confirmed);
    value
}

fn person_agrees(question: &str) -> bool {
    use std::io::{BufRead, IsTerminal, Write};
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("forager: {question}. Go ahead? [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok()
        && matches!(answer.trim(), "y" | "Y" | "yes")
}

fn show_text(value: &Value) -> String {
    let mut lines = Vec::new();
    for miner in MINERS {
        let book = &value[miner];
        lines.push(format!(
            "{miner} · playbook v{} · {} · starter v{} from release {}",
            book["version"],
            entries(&book["entry_count"]),
            book["starter"]["version"],
            text(book, &["starter", "release"]),
        ));
        for entry in book["entries"].as_array().into_iter().flatten() {
            lines.push(entry_line("", entry));
        }
    }
    lines.join("\n")
}

fn entries(count: &Value) -> String {
    match count.as_u64() {
        Some(1) => "1 entry".to_owned(),
        _ => format!("{count} entries"),
    }
}

fn entry_line(label: &str, entry: &Value) -> String {
    format!(
        "  {label}{:<8} {:<7} {}",
        text(entry, &["id"]),
        text(entry, &["kind"]),
        text(entry, &["title"]),
    )
}

fn diff_text(value: &Value) -> String {
    let mut lines = vec![format!(
        "{} playbook, v{} to v{}",
        text(value, &["miner"]),
        value["from"],
        value["to"],
    )];
    for entry in value["added"].as_array().into_iter().flatten() {
        lines.push(entry_line("added   ", entry));
        lines.push(content(entry));
    }
    for entry in value["removed"].as_array().into_iter().flatten() {
        lines.push(entry_line("removed ", entry));
    }
    for pair in value["changed"].as_array().into_iter().flatten() {
        lines.push(entry_line("changed ", &pair["after"]));
        lines.push(content(&pair["after"]));
    }
    if lines.len() == 1 {
        lines.push("  no change".to_owned());
    }
    lines.join("\n")
}

fn content(entry: &Value) -> String {
    text(entry, &["content"])
        .lines()
        .map(|line| format!("      {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn rollback_text(value: &Value) -> String {
    format!(
        "{} playbook: restored v{}, now v{}",
        text(value, &["miner"]),
        value["restored_version"],
        value["version"],
    )
}

fn export_text(value: &Value) -> String {
    format!(
        "wrote {} · signals v{} ({}) · views v{} ({})",
        text(value, &["path"]),
        value["signals"]["version"],
        entries(&value["signals"]["entry_count"]),
        value["views"]["version"],
        entries(&value["views"]["entry_count"]),
    )
}

fn import_text(value: &Value) -> String {
    format!(
        "imported · signals v{} ({}) · views v{} ({})",
        value["signals"]["version"],
        entries(&value["signals"]["entry_count"]),
        value["views"]["version"],
        entries(&value["views"]["entry_count"]),
    )
}
