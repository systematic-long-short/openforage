use clap::Args;
use forager_core::Kernel;
use forager_types::Exit;
use serde_json::{Value, json};

use crate::finish;

#[derive(Args)]
pub struct RulesArgs {
    #[arg(value_parser = ["list", "check", "reload"], default_value = "list")]
    action: String,
    #[arg(long)]
    json: bool,
}

pub fn run(args: &RulesArgs) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| kernel.call("rules.read", json!({})));
    let ignored = matches!(&outcome, Ok(Ok(value)) if files(value).iter().any(|file| file["state"] == "ignored"));
    let line: fn(&Value) -> String = match args.action.as_str() {
        "check" => check_text,
        "reload" => reload_text,
        _ => list_text,
    };
    let exit = finish(outcome, args.json, line);
    if args.action == "check" && ignored && exit == Exit::Done {
        Exit::NeedsAction
    } else {
        exit
    }
}

fn files(value: &Value) -> &[Value] {
    value["files"].as_array().map_or(&[][..], Vec::as_slice)
}

fn agents(file: &Value) -> String {
    file["applies_to"]
        .as_array()
        .map_or_else(String::new, |names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
}

fn list_text(value: &Value) -> String {
    let found = files(value);
    if found.is_empty() {
        return format!(
            "No rules in {}. Write AGENTS.md, rules/<name>.md (front matter applies_to: lead, signals, views or all) or skills/<name>/SKILL.md there; agents read them at their next turn.",
            value["folder"].as_str().unwrap_or("~/.forager")
        );
    }
    let mut lines = vec![format!(
        "{:<32}{:<18}{:<18}{}",
        "file", "for", "state", "what it says"
    )];
    for file in found {
        lines.push(format!(
            "{:<32}{:<18}{:<18}{}",
            file["path"].as_str().unwrap_or("—"),
            agents(file),
            state(file),
            file["says"].as_str().unwrap_or_default()
        ));
    }
    lines.join("\n")
}

fn state(file: &Value) -> String {
    match file["line"].as_u64() {
        Some(line) if file["state"] == "ignored" => format!("line {line} ignored"),
        _ => file["state"].as_str().unwrap_or("—").to_owned(),
    }
}

fn check_text(value: &Value) -> String {
    let flagged: Vec<String> = files(value)
        .iter()
        .filter(|file| file["state"] == "ignored")
        .map(|file| {
            format!(
                "{}: {}, {}",
                file["path"].as_str().unwrap_or("—"),
                state(file),
                file["meets"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if flagged.is_empty() {
        return "Nothing in your rules asks for what a tool refuses.".to_owned();
    }
    flagged.join("\n")
}

fn reload_text(value: &Value) -> String {
    format!(
        "{}\nRead again. Each agent uses them from its next turn.",
        list_text(value)
    )
}
