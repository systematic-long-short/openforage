use clap::Args;
use forager_types::Exit;
use serde_json::{Value, json};

use crate::invoke;

const FIELDS: [(&str, &str); 3] = [
    ("label", "label"),
    ("what it means", "description"),
    ("what to do", "recovery"),
];

#[derive(Args)]
pub struct WhyArgs {
    id: String,
    #[arg(long)]
    json: bool,
}

pub fn run(args: &WhyArgs) -> Exit {
    invoke("why.any", json!({"ref": args.id}), args.json, why_text)
}

fn why_text(value: &Value) -> String {
    let reason = &value["reason"];
    let mut lines = vec![title(value)];
    if reason.is_null() {
        lines.push("The server gave this submission no reason: it was not rejected.".to_owned());
    }
    for (label, key) in FIELDS {
        if let Some(said) = reason[key].as_str() {
            lines.push(format!("{label:<15}{said}"));
        }
    }
    lines.extend(measured_line(&reason["machine"]));
    lines.push(playbook(value));
    lines.join("\n")
}

fn measured_line(machine: &Value) -> Option<String> {
    let metric = machine["metric"].as_str()?;
    let mut line = format!("{:<15}{}", "measured", metric.replace('_', " "));
    if !machine["value"].is_null() {
        line.push(' ');
        line.push_str(&number_text(&machine["value"]));
    }
    if !machine["threshold"].is_null() {
        line.push_str(" · limit ");
        line.push_str(&number_text(&machine["threshold"]));
    }
    Some(line)
}

fn number_text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), ToOwned::to_owned)
}

fn title(value: &Value) -> String {
    match value["submission"].as_str() {
        Some(id) => format!(
            "Signal {} · {}",
            id.get(..4).unwrap_or(id),
            value["status"].as_str().unwrap_or("—").replace('_', " ")
        ),
        None => format!("Reason {}", value["reason"]["key"].as_str().unwrap_or("—")),
    }
}

fn playbook(value: &Value) -> String {
    let entries: Vec<&str> = value["playbook"]
        .as_array()
        .map_or_else(Default::default, |ids| ids.iter().filter_map(Value::as_str).collect());
    if entries.is_empty() {
        "No playbook entry covers this reason yet.".to_owned()
    } else {
        format!("{:<15}{}", "playbook", entries.join(", "))
    }
}
