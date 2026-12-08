use clap::{Args, Subcommand};
use forager_core::Kernel;
use forager_types::Exit;
use serde_json::{Value, json};

use crate::{finish, invoke, text};

const PAUSED_HERE: &str = "paused by a person at the terminal";
const RETIRED_HERE: &str = "retired by a person at the terminal";

#[derive(Args)]
pub struct PipelinesArgs {
    #[command(subcommand)]
    command: Option<PipelinesVerb>,
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum PipelinesVerb {
    /// Each part of the views stack with its state, last run, checks and cadence.
    List,
    /// One part's versions, spec, runs and checks; for a model, its fit and backtest.
    Inspect { id: String },
    /// Run one part now, outside its schedule.
    Run { id: String },
    /// Stop one pipeline's schedule.
    Pause {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// Restart one pipeline's schedule.
    Resume { id: String },
    /// End one part; a part that another part still uses is refused.
    Retire {
        id: String,
        #[arg(long)]
        reason: Option<String>,
    },
    /// The rung, the next rung's experiment and the ladder.
    Ladder,
    /// While views are locked, build the stack and run it in shadow.
    Prepare,
}

pub fn run(args: &PipelinesArgs) -> Exit {
    match &args.command {
        None | Some(PipelinesVerb::List) => {
            invoke("pipeline.list", json!({}), args.json, list_lines)
        }
        Some(PipelinesVerb::Inspect { id }) => inspect(id, args.json),
        Some(PipelinesVerb::Run { id }) => run_part(id, args.json),
        Some(PipelinesVerb::Pause { id, reason }) => {
            let reason = reason.as_deref().unwrap_or(PAUSED_HERE);
            let args_json = json!({"id": id, "state": "paused", "reason": reason});
            invoke("pipeline.set", args_json, args.json, set_line)
        }
        Some(PipelinesVerb::Resume { id }) => invoke(
            "pipeline.set",
            json!({"id": id, "state": "running"}),
            args.json,
            set_line,
        ),
        Some(PipelinesVerb::Retire { id, reason }) => {
            retire(id, reason.as_deref().unwrap_or(RETIRED_HERE), args.json)
        }
        Some(PipelinesVerb::Ladder) => ladder(args.json),
        Some(PipelinesVerb::Prepare) => prepare(args.json),
    }
}

fn run_part(id: &str, as_json: bool) -> Exit {
    if id.starts_with("M-") {
        return invoke("model.fit", json!({"id": id}), as_json, fit_line);
    }
    invoke("pipeline.run", json!({"id": id}), as_json, run_line)
}

fn prepare(as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| {
        let listed = match kernel.call("pipeline.list", json!({}))? {
            Ok(v) => v,
            Err(f) => return Ok(Err(f)),
        };
        let mut ran = Vec::new();
        for row in rows(&listed["data"]) {
            if row["state"].as_str() == Some("running")
                && let Some(id) = row["id"].as_str()
                && let Ok(res) = kernel.call("pipeline.run", json!({"id": id}))?
            {
                ran.push(res);
            }
        }
        let mut fitted = Vec::new();
        for row in rows(&listed["models"]) {
            if let Some(id) = row["id"].as_str()
                && let Ok(res) = kernel.call("model.fit", json!({"id": id}))?
            {
                fitted.push(res);
            }
        }
        Ok(Ok(json!({"shadow": true, "pipelines_ran": ran, "models_fitted": fitted})))
    });
    finish(outcome, as_json, prepare_line)
}

fn inspect(id: &str, as_json: bool) -> Exit {
    if id.starts_with("M-") {
        return invoke("model.inspect", json!({"id": id}), as_json, model_lines);
    }
    invoke(
        "pipeline.inspect",
        json!({"id": id}),
        as_json,
        pipeline_lines,
    )
}

fn retire(id: &str, reason: &str, as_json: bool) -> Exit {
    let tool = if id.starts_with("M-") {
        "model.retire"
    } else {
        "pipeline.retire"
    };
    invoke(
        tool,
        json!({"id": id, "reason": reason}),
        as_json,
        retire_line,
    )
}

fn ladder(as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| kernel.call("pipeline.list", json!({})));
    let rung = outcome.map(|answer| answer.map(|listed| listed["rung"].clone()));
    finish(rung, as_json, ladder_lines)
}

fn run_line(value: &Value) -> String {
    format!(
        "{}: ok {} · rows {} · drafts {}",
        text(value, &["id"]),
        shown(&value["ok"]),
        shown(&value["rows"]),
        shown(&value["drafts"])
    )
}

fn fit_line(value: &Value) -> String {
    format!(
        "{}: fitted at {}",
        text(value, &["id"]),
        text(value, &["fitted_at"])
    )
}

fn prepare_line(value: &Value) -> String {
    format!(
        "shadow prepare: {} pipelines ran · {} models fitted",
        rows(&value["pipelines_ran"]).count(),
        rows(&value["models_fitted"]).count()
    )
}

fn list_lines(value: &Value) -> String {
    let mut lines = vec![rung_line(&value["rung"])];
    for row in rows(&value["data"]) {
        lines.push(format!(
            "{:<8} {:<24} {:<8} every {} min · last run {}",
            text(row, &["id"]),
            text(row, &["name"]),
            text(row, &["state"]),
            shown(&row["cadence_minutes"]),
            text(row, &["last_run"])
        ));
    }
    for row in rows(&value["models"]) {
        lines.push(format!(
            "{:<8} {:<24} refit {}",
            text(row, &["id"]),
            text(row, &["kind"]),
            text(row, &["refit"])
        ));
    }
    for row in rows(&value["views"]) {
        lines.push(format!(
            "{:<8} {:<24} {:<8} every {} min · drafted {} · checked {} · submitted {}",
            text(row, &["id"]),
            format!("view pipeline on {}", text(row, &["model"])),
            text(row, &["state"]),
            shown(&row["cadence_minutes"]),
            shown(&row["drafted"]),
            shown(&row["checked"]),
            shown(&row["submitted"])
        ));
    }
    lines.join("\n")
}

fn pipeline_lines(value: &Value) -> String {
    let mut lines = vec![format!(
        "{} · {} · {}",
        text(value, &["id"]),
        text(value, &["kind"]),
        text(value, &["state"])
    )];
    lines.extend(version_lines(&value["versions"]));
    for run in rows(&value["runs"]) {
        lines.push(format!(
            "run {} · ok {} · {}",
            text(run, &["at"]),
            shown(&run["ok"]),
            shown(&run["error"])
        ));
    }
    lines.push(format!("checks: {}", shown(&value["checks"])));
    lines.join("\n")
}

fn model_lines(value: &Value) -> String {
    let mut lines = vec![format!(
        "{} · {}",
        text(value, &["id"]),
        text(value, &["kind"])
    )];
    lines.extend(version_lines(&value["versions"]));
    lines.push(format!("fit: {}", shown(&value["fit"])));
    lines.push(format!("backtest: {}", shown(&value["backtest"])));
    lines.push(format!("rung: {}", shown(&value["rung"])));
    lines.join("\n")
}

fn set_line(value: &Value) -> String {
    format!(
        "{}: {}, checked every {} minutes",
        text(value, &["id"]),
        text(value, &["state"]),
        shown(&value["cadence_minutes"])
    )
}

fn retire_line(value: &Value) -> String {
    let paused: Vec<&str> = rows(&value["paused"]).filter_map(Value::as_str).collect();
    if paused.is_empty() {
        return format!("{}: retired", text(value, &["id"]));
    }
    format!(
        "{}: retired; paused {}",
        text(value, &["id"]),
        paused.join(", ")
    )
}

fn ladder_lines(value: &Value) -> String {
    [
        rung_line(value),
        format!("settled at the rung: {}", shown(&value["settled_at_rung"])),
        format!("points at the rung: {}", shown(&value["points_at_rung"])),
        format!(
            "next rung's experiment: {}",
            shown(&value["next_rung_experiment"])
        ),
        format!("next: {}", shown(&value["next"])),
    ]
    .join("\n")
}

fn rung_line(rung: &Value) -> String {
    format!(
        "rung: {} pairs of {} · model {}",
        shown(&rung["pairs"]),
        shown(&rung["of"]),
        shown(&rung["model"])
    )
}

fn version_lines(versions: &Value) -> Vec<String> {
    rows(versions)
        .map(|version| {
            format!(
                "v{} · {} · {} · {}",
                shown(&version["version"]),
                text(version, &["source_hash"]),
                text(version, &["created_at"]),
                text(version, &["reason"])
            )
        })
        .collect()
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
