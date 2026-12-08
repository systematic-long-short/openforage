use std::fs;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{fail, invoke, text};

#[derive(Args)]
pub struct AlgorithmsArgs {
    #[command(subcommand)]
    command: Option<AlgorithmsVerb>,
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum AlgorithmsVerb {
    /// Every search algorithm, the two templates included, with its state.
    List,
    /// One algorithm's versions, trials and results.
    Inspect { id: String },
    /// Fork a template or an active algorithm from a Python file.
    New {
        #[arg(long)]
        from: String,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        hypothesis: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    /// Add a version of an algorithm from a Python file.
    Edit {
        id: String,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Start an experiment against the best active algorithm.
    Trial {
        id: String,
        #[arg(long)]
        share: Option<f64>,
        #[arg(long)]
        reason: Option<String>,
    },
    /// End an algorithm; its threads move to the best active one.
    Retire {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
}

pub fn run(args: &AlgorithmsArgs) -> Exit {
    match &args.command {
        None | Some(AlgorithmsVerb::List) => {
            invoke("algorithm.list", json!({}), args.json, list_lines)
        }
        Some(AlgorithmsVerb::Inspect { id }) => invoke(
            "algorithm.inspect",
            json!({"id": id}),
            args.json,
            inspect_lines,
        ),
        Some(AlgorithmsVerb::New {
            from,
            file,
            hypothesis,
            name,
        }) => {
            let source = match read_source(file, args.json) {
                Ok(text) => text,
                Err(exit) => return exit,
            };
            let note = hypothesis
                .clone()
                .unwrap_or_else(|| format!("forked from {from}"));
            invoke(
                "algorithm.create",
                json!({"from": from, "source": source, "hypothesis": note, "name": name}),
                args.json,
                created_line,
            )
        }
        Some(AlgorithmsVerb::Edit { id, file, reason }) => {
            let source = match read_source(file, args.json) {
                Ok(text) => text,
                Err(exit) => return exit,
            };
            let note = reason.clone().unwrap_or_else(|| "edited from CLI".to_owned());
            invoke(
                "algorithm.edit",
                json!({"id": id, "source": source, "reason": note}),
                args.json,
                created_line,
            )
        }
        Some(AlgorithmsVerb::Trial { id, share, reason }) => invoke(
            "algorithm.trial",
            json!({"id": id, "share": share, "reason": reason}),
            args.json,
            trial_line,
        ),
        Some(AlgorithmsVerb::Retire { id, reason }) => invoke(
            "algorithm.retire",
            json!({"id": id, "reason": reason.as_deref().unwrap_or("retired from CLI")}),
            args.json,
            retired_line,
        ),
    }
}

fn read_source(path: &PathBuf, as_json: bool) -> Result<String, Exit> {
    fs::read_to_string(path).map_err(|error| {
        fail(
            &Failure::new("bad_input", &format!("{}: {error}", path.display())),
            as_json,
        )
    })
}

fn created_line(value: &Value) -> String {
    format!(
        "{} v{} · {} · hash {}",
        text(value, &["id"]),
        shown(&value["version"]),
        text(value, &["state"]),
        text(value, &["source_hash"])
    )
}

fn trial_line(value: &Value) -> String {
    format!(
        "experiment {} · against {} · {}",
        text(value, &["experiment"]),
        text(value, &["against"]),
        text(value, &["state"])
    )
}

fn retired_line(value: &Value) -> String {
    format!("{} · {}", text(value, &["id"]), text(value, &["state"]))
}

fn list_lines(value: &Value) -> String {
    let mut lines: Vec<String> = value["algorithms"]
        .as_array()
        .map_or_else(Default::default, |rows| {
            rows.iter()
                .map(|row| {
                    format!(
                        "{:<16} {:<16} v{} {:<8} share {} · index {} · accepted {}",
                        text(row, &["id"]),
                        text(row, &["parent"]),
                        shown(&row["version"]),
                        text(row, &["state"]),
                        shown(&row["share"]),
                        shown(&row["index"]),
                        shown(&row["accepted"])
                    )
                })
                .collect()
        });
    lines.extend(not_built_lines(&value["not_built"]));
    lines.join("\n")
}

fn inspect_lines(value: &Value) -> String {
    let mut lines = vec![
        format!(
            "{} · parent {} · {}",
            text(value, &["id"]),
            text(value, &["parent"]),
            text(value, &["state"])
        ),
        format!("hypothesis: {}", text(value, &["hypothesis"])),
    ];
    for version in value["versions"].as_array().into_iter().flatten() {
        lines.push(format!(
            "v{} · {} · {} · {}",
            shown(&version["version"]),
            text(version, &["source_hash"]),
            text(version, &["created_at"]),
            text(version, &["reason"])
        ));
    }
    let trials = value["trials"].as_array().map_or(0, Vec::len);
    lines.push(format!("trials: {trials}"));
    lines.extend(not_built_lines(&value["not_built"]));
    lines.join("\n")
}

fn not_built_lines(value: &Value) -> Vec<String> {
    value
        .as_object()
        .map_or_else(Default::default, |reasons| {
            reasons
                .iter()
                .map(|(field, reason)| format!("{field}: {}", reason.as_str().unwrap_or("—")))
                .collect()
        })
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
