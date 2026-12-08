use clap::{Args, Subcommand};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{attached, fail, invoke, text};

#[derive(Args)]
pub struct AgentsArgs {
    #[command(subcommand)]
    pub action: Option<AgentsAction>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum AgentsAction {
    /// List the Lead, Signals and Views sessions.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Export one agent's local session to a file; never leaves this machine.
    Export {
        id: String,
        #[arg(long)]
        out: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct AttachArgs {
    /// Agent session to attach to: lead, signals or views.
    pub agent: String,
}

#[derive(Args)]
pub struct ScheduleArgs {
    #[command(subcommand)]
    pub action: Option<ScheduleAction>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand)]
pub enum ScheduleAction {
    /// List scheduled runs.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Schedule an agent run on a 5-field cron expression.
    Add {
        cron: String,
        #[arg(long, default_value = "signals")]
        agent: String,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Remove a scheduled run by id.
    Remove {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub fn run_agents(args: &AgentsArgs) -> Exit {
    match &args.action {
        None => invoke("agents.list", json!({}), args.json, agents_table),
        Some(AgentsAction::List { json }) => {
            invoke("agents.list", json!({}), *json || args.json, agents_table)
        }
        Some(AgentsAction::Export { id, out, json }) => invoke(
            "agents.export",
            json!({"agent_id": id, "out": out}),
            *json || args.json,
            export_line,
        ),
    }
}

pub fn run_attach(args: &AttachArgs) -> Exit {
    let target = match args.agent.trim().to_ascii_lowercase().as_str() {
        "lead" => forager_tui::StartTarget::Lead,
        "signals" => forager_tui::StartTarget::Signals,
        "views" => forager_tui::StartTarget::Views,
        other => {
            return fail(
                &Failure::new(
                    "bad_input",
                    &format!("unknown agent {other:?}; choose lead, signals or views"),
                ),
                false,
            );
        }
    };
    if !attached() {
        return fail(
            &Failure::new(
                "needs_action",
                "forager attach needs an interactive terminal.",
            ),
            false,
        );
    }
    forager_tui::run_at(target)
}

pub fn run_resume(target: Option<&str>) -> Exit {
    let chosen = match target.map(str::trim).filter(|value| !value.is_empty()) {
        None | Some("lead") => forager_tui::StartTarget::Lead,
        Some("signals") => forager_tui::StartTarget::Signals,
        Some("views") => forager_tui::StartTarget::Views,
        Some(path) if std::path::Path::new(path).exists() => forager_tui::StartTarget::Lead,
        Some(other) => {
            return fail(
                &Failure::new(
                    "bad_input",
                    &format!("no saved session or file matches {other:?}"),
                ),
                false,
            );
        }
    };
    if !attached() {
        return fail(
            &Failure::new(
                "needs_action",
                "forager --resume needs an interactive terminal.",
            ),
            false,
        );
    }
    forager_tui::run_at(chosen)
}

pub fn run_schedule(args: &ScheduleArgs) -> Exit {
    match &args.action {
        None => invoke("schedule.list", json!({}), args.json, schedules_table),
        Some(ScheduleAction::List { json }) => invoke(
            "schedule.list",
            json!({}),
            *json || args.json,
            schedules_table,
        ),
        Some(ScheduleAction::Add {
            cron,
            agent,
            prompt,
            json,
        }) => invoke(
            "schedule.add",
            json!({"cron": cron, "agent": agent, "prompt": prompt}),
            *json || args.json,
            schedule_added,
        ),
        Some(ScheduleAction::Remove { id, json }) => invoke(
            "schedule.remove",
            json!({"schedule_id": id}),
            *json || args.json,
            schedule_removed,
        ),
    }
}

fn agents_table(value: &Value) -> String {
    let rows: Vec<String> = value["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            format!(
                "{:<8} {:<8} {:<8} model {:<28} restarts {}  inbox {}",
                text(row, &["id"]),
                text(row, &["kind"]),
                text(row, &["state"]),
                text(row, &["model"]),
                row["restarts"].as_u64().unwrap_or(0),
                row["inbox"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    if rows.is_empty() {
        "no sessions".to_owned()
    } else {
        rows.join("\n")
    }
}

fn export_line(value: &Value) -> String {
    format!(
        "exported {} session ({} messages) to {}",
        text(value, &["agent"]),
        value["messages"].as_u64().unwrap_or(0),
        text(value, &["path"]),
    )
}

fn schedules_table(value: &Value) -> String {
    let rows: Vec<String> = value["schedules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            format!(
                "{:<6} {:<16} {:<8} {}",
                text(row, &["id"]),
                text(row, &["cron"]),
                text(row, &["agent"]),
                row["prompt"].as_str().unwrap_or(""),
            )
        })
        .collect();
    if rows.is_empty() {
        "no schedules configured".to_owned()
    } else {
        rows.join("\n")
    }
}

fn schedule_added(value: &Value) -> String {
    format!(
        "scheduled {} ({}) for {}",
        text(value, &["schedule", "id"]),
        text(value, &["schedule", "cron"]),
        text(value, &["schedule", "agent"]),
    )
}

fn schedule_removed(value: &Value) -> String {
    format!("removed schedule {}", text(value, &["id"]))
}
