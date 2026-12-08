use clap::{Args, Subcommand};
use forager_core::Kernel;
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

use crate::{attached, fail, finish, invoke, text};

const STOP_NEEDS_PERSON: &str = "Only a person at the terminal may stop a research campaign.";
const OPEN_ONLY: &str = "pause, resume and stop move the open campaign; leave out --id";
const PAUSED_HERE: &str = "paused by a person at the terminal";
const RESUMED_HERE: &str = "resumed by a person at the terminal";
const STAGES: [&str; 5] = [
    "paper",
    "mechanism",
    "hypothesis",
    "algorithm",
    "comparison",
];

#[derive(Args)]
pub struct CampaignArgs {
    #[command(subcommand)]
    command: Option<CampaignVerb>,
    /// One campaign by its id, C- and a number; the open campaign when left out.
    #[arg(long, global = true)]
    id: Option<String>,
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum CampaignVerb {
    /// Open a research campaign on the live era.
    New { objective: String },
    /// Its state, baseline, preregistration, stages, counts, trials and pending results.
    Status,
    /// Pause the open campaign; it keeps the state it left.
    Pause,
    /// Resume the open campaign to the state it left.
    Resume,
    /// End the open campaign; a person at the terminal only.
    Stop,
    /// An ended campaign's report.
    Report,
    /// The open and ended campaigns, newest first.
    List,
}

pub fn run(args: &CampaignArgs) -> Exit {
    let id = json!(args.id);
    let moving = matches!(
        args.command,
        Some(CampaignVerb::Pause | CampaignVerb::Resume | CampaignVerb::Stop)
    );
    if moving && args.id.is_some() {
        return fail(&Failure::new("bad_input", OPEN_ONLY), args.json);
    }
    match &args.command {
        None | Some(CampaignVerb::Status) => invoke(
            "campaign.status",
            json!({"id": id}),
            args.json,
            status_lines,
        ),
        Some(CampaignVerb::New { objective }) => invoke(
            "campaign.open",
            json!({"objective": objective}),
            args.json,
            opened_line,
        ),
        Some(CampaignVerb::Pause) => moved("paused", PAUSED_HERE, args.json),
        Some(CampaignVerb::Resume) => resume(args.json),
        Some(CampaignVerb::Stop) if attached() => {
            moved("stopped", forager_types::STOP_REASON, args.json)
        }
        Some(CampaignVerb::Stop) => {
            fail(&Failure::new("needs_action", STOP_NEEDS_PERSON), args.json)
        }
        Some(CampaignVerb::Report) => invoke(
            "campaign.report",
            json!({"id": id}),
            args.json,
            report_lines,
        ),
        Some(CampaignVerb::List) => invoke("campaigns.list", json!({}), args.json, list_lines),
    }
}

fn moved(to: &str, reason: &str, as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| {
        kernel.call("campaign.transition", json!({"to": to, "reason": reason}))
    });
    match outcome {
        Ok(Ok(value)) if value["ok"] == json!(false) => refused(&value, as_json),
        other => finish(other, as_json, moved_line),
    }
}

fn refused(value: &Value, as_json: bool) -> Exit {
    if as_json {
        println!("{value}");
    } else {
        eprintln!(
            "forager: the campaign stays {}: {}'s guard did not pass. {}",
            text(value, &["from"]),
            text(value, &["guard", "id"]),
            text(value, &["guard", "why"])
        );
    }
    Exit::BadInput
}

fn resume(as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| kernel.call("campaign.status", json!({})));
    if let Ok(Ok(value)) = &outcome {
        if let Some(target) = value["resume_target"].as_str() {
            return moved(target, RESUMED_HERE, as_json);
        }
        let message = format!(
            "{} is {}; only a paused campaign, or one waiting for input, resumes",
            text(value, &["id"]),
            text(value, &["state"])
        );
        return fail(&Failure::new("bad_input", &message), as_json);
    }
    finish(outcome, as_json, status_lines)
}

fn opened_line(value: &Value) -> String {
    format!(
        "Opened {} · {} · owner {} · fencing token {}",
        text(value, &["id"]),
        text(value, &["state"]),
        text(value, &["owner"]),
        shown(&value["fencing_token"])
    )
}

fn moved_line(value: &Value) -> String {
    let mut line = format!(
        "Moved from {} to {} ({}). {}",
        text(value, &["from"]),
        text(value, &["to"]),
        text(value, &["transition_id"]),
        text(value, &["guard", "why"])
    );
    if text(value, &["to"]) == "stopped" {
        line.push_str(" Its end report: forager campaign report");
    }
    line
}

fn status_lines(value: &Value) -> String {
    let mut lines = vec![
        format!(
            "{} · {} · {} · {}",
            text(value, &["id"]),
            text(value, &["state"]),
            era(&value["era"]),
            text(value, &["objective"])
        ),
        format!(
            "baseline: target {} completed · {}",
            grouped(&value["baseline"]["target_completed"]),
            text(value, &["baseline", "reason"])
        ),
        registered(&value["preregistration"]),
        staged(&value["stages"]),
        format!("counts: {}", text(value, &["counts", "reason"])),
    ];
    lines.extend(trial_lines(&value["trials"]));
    lines.push(format!(
        "submissions: {}",
        text(value, &["submissions", "reason"])
    ));
    lines.push(format!(
        "coverage: {}",
        text(value, &["coverage", "reason"])
    ));
    lines.join("\n")
}

fn registered(value: &Value) -> String {
    if value.is_null() {
        return "preregistration: none recorded yet".to_owned();
    }
    format!(
        "preregistration: v{} · {} · {}",
        shown(&value["version"]),
        text(value, &["hash"]),
        text(value, &["recorded_at"])
    )
}

fn staged(value: &Value) -> String {
    let done = STAGES
        .iter()
        .filter(|stage| value[**stage] == json!(true))
        .count();
    let marks: Vec<String> = STAGES
        .iter()
        .map(|stage| {
            if value[*stage] == json!(true) {
                format!("{stage} ✓")
            } else {
                (*stage).to_owned()
            }
        })
        .collect();
    format!("stages: {} ({done} of 5)", marks.join(" · "))
}

fn trial_lines(value: &Value) -> Vec<String> {
    let rows = value.as_array().map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        return vec!["trials: none yet".to_owned()];
    }
    rows.iter()
        .map(|row| {
            format!(
                "trial {} · {} · {} · effect {} · {}",
                text(row, &["id"]),
                text(row, &["decision"]),
                text(row, &["label"]),
                shown(&row["effect"]),
                text(row, &["hypothesis"])
            )
        })
        .collect()
}

fn report_lines(value: &Value) -> String {
    let mut lines = vec![format!(
        "{} · {} · outcome {} · relaunch prevented: {}",
        text(value, &["id"]),
        text(value, &["state"]),
        text(value, &["outcome"]),
        shown(&value["relaunch_prevented"])
    )];
    lines.extend(trial_lines(&value["trials"]));
    lines.push(format!("pending: {}", text(value, &["pending", "reason"])));
    lines.join("\n")
}

fn list_lines(value: &Value) -> String {
    let rows = value["campaigns"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        return "No research campaign has been opened on this machine yet.".to_owned();
    }
    rows.iter()
        .map(|row| {
            format!(
                "{} · {} · {} · owner {} · opened {} · {}",
                text(row, &["id"]),
                text(row, &["state"]),
                era(&row["era"]),
                text(row, &["owner"]),
                text(row, &["opened_at"]),
                text(row, &["objective"])
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn era(value: &Value) -> String {
    format!(
        "market {} · era {}",
        shown(&value["market_id"]),
        shown(&value["era_number"])
    )
}

fn grouped(value: &Value) -> String {
    let digits = shown(value);
    if !digits.chars().all(|ch| ch.is_ascii_digit()) {
        return digits;
    }
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
