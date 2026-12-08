use clap::{Args, Subcommand};
use forager_core::Kernel;
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{attached, fail, finish, invoke, text};

const STOP_NEEDS_PERSON: &str = "Only a person at the terminal may stop an experiment from here.";

#[derive(Args)]
pub struct ExperimentsArgs {
    #[command(subcommand)]
    command: Option<ExperimentsVerb>,
    /// One miner only: signals or views.
    #[arg(long, global = true)]
    miner: Option<String>,
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum ExperimentsVerb {
    /// Each miner's experiments, newest first, with the proposals waiting.
    List,
    /// One experiment: its plan, its guards and its result so far.
    Inspect { id: String },
    /// End an experiment and revert it; a person at the terminal only.
    Stop { id: String },
    /// The proposals waiting, best first.
    Queue,
}

pub fn run(args: &ExperimentsArgs) -> Exit {
    let miner = json!(args.miner);
    match &args.command {
        None | Some(ExperimentsVerb::List) => invoke(
            "experiment.list",
            json!({"miner": miner}),
            args.json,
            list_lines,
        ),
        Some(ExperimentsVerb::Inspect { id }) => invoke(
            "experiment.status",
            json!({"id": id, "miner": miner}),
            args.json,
            inspect_lines,
        ),
        Some(ExperimentsVerb::Stop { id }) => stop(id, args.json),
        Some(ExperimentsVerb::Queue) => finish(
            Kernel::start().and_then(|mut kernel| {
                kernel
                    .call("experiment.list", json!({"miner": miner}))
                    .map(|answer| answer.map(|value| value["queue"].clone()))
            }),
            args.json,
            queue_lines,
        ),
    }
}

fn stop(id: &str, as_json: bool) -> Exit {
    if !attached() {
        return fail(&Failure::new("needs_action", STOP_NEEDS_PERSON), as_json);
    }
    invoke(
        "experiment.decide",
        json!({"id": id, "decision": "revert", "reason": forager_types::STOP_REASON}),
        as_json,
        decided_line,
    )
}

fn list_lines(value: &Value) -> String {
    let mut lines: Vec<String> = value["experiments"]
        .as_array()
        .map_or_else(Default::default, |rows| rows.iter().map(experiment_line).collect());
    if lines.is_empty() {
        lines.push("No experiment has started on this machine yet.".to_owned());
    }
    lines.push(queue_lines(&value["queue"]));
    lines.join("\n")
}

fn experiment_line(row: &Value) -> String {
    format!(
        "{} · {} · {} · arm B {} · share {} · {} · {}",
        text(row, &["id"]),
        text(row, &["miner"]),
        text(row, &["state"]),
        compact(&row["b"]),
        compact(&row["share"]),
        effect(&row["effect"]),
        text(row, &["label"]),
    )
}

fn inspect_lines(value: &Value) -> String {
    [
        format!(
            "{} · {} · {} · {}",
            text(value, &["id"]),
            text(value, &["miner"]),
            text(value, &["state"]),
            text(value, &["label"])
        ),
        format!("hypothesis: {}", text(value, &["hypothesis"])),
        format!("arms: {}", compact(&value["arms"])),
        format!(
            "share {} · sample {}",
            compact(&value["share"]),
            compact(&value["sample"])
        ),
        format!("effect: {}", effect(&value["effect"])),
        format!("guards: {}", compact(&value["guards"])),
        format!(
            "decision: {} · by {} · {}",
            text(value, &["decision"]),
            text(value, &["decided_by"]),
            text(value, &["reason"])
        ),
        format!("plan recorded at {}", text(value, &["plan_recorded_at"])),
    ]
    .join("\n")
}

fn queue_lines(queue: &Value) -> String {
    let Some(miners) = queue.as_object() else {
        return "queue: —".to_owned();
    };
    miners
        .iter()
        .map(|(miner, rows)| {
            let waiting: Vec<String> = rows
                .as_array()
                .map_or_else(Default::default, |rows| {
                    rows.iter()
                        .map(|row| {
                            format!(
                                "{} ({}) {}",
                                text(row, &["entry"]),
                                compact(&row["expected"]),
                                text(row, &["title"])
                            )
                        })
                        .collect()
                });
            if waiting.is_empty() {
                format!("queue · {miner}: nothing waiting")
            } else {
                format!("queue · {miner}: {}", waiting.join(" · "))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn decided_line(value: &Value) -> String {
    format!(
        "{} {} · {}",
        text(value, &["id"]),
        text(value, &["state"]),
        text(value, &["reason"])
    )
}

fn effect(value: &Value) -> String {
    let fraction = |key: &str| value[key].as_f64();
    match (fraction("delta"), fraction("low"), fraction("high")) {
        (Some(delta), Some(low), Some(high)) => format!(
            "{:+.1}% ({:+.1}% to {:+.1}%)",
            delta * 100.0,
            low * 100.0,
            high * 100.0
        ),
        _ if value.is_null() => "no result yet".to_owned(),
        _ => format!("no relative size: {}", text(value, &["reason"])),
    }
}

fn compact(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
