use std::path::Path;

use forager_core::registry::MINERS;
use forager_core::sandbox::Sandbox;
use serde_json::{Map, Value, json};

use crate::engine::Outcome;
use crate::{Supervisor, serve, settings};

const RELEASE: &str = env!("CARGO_PKG_VERSION");
const NO_EARNED: &str = "this build's supervisor does not read earnings from the server";

/// What the supervisor holds: whether the sandbox runs, the versions, today's spend, and the parts this build does not keep.
pub(crate) fn status(supervisor: &Supervisor) -> Outcome {
    let settings = settings::read(&supervisor.home).map_err(|reason| ("needs_action", reason))?;
    let budget = serve::current_budget(supervisor, &settings);
    let cap = budget.caps_usd.values().fold(0.0, |total, cap| total + cap);
    let playbooks = playbooks(&supervisor.home).map_err(|reason| ("needs_action", reason))?;
    let (sandbox, reason) = match Sandbox::find() {
        Ok(_) => ("on", None),
        Err(reason) => ("off", Some(reason)),
    };
    let last_good = read_json(&supervisor.home.join("previous").join("manifest.json"));
    let waiting = read_json(&supervisor.home.join("supervisor").join("waiting.json"))
        .and_then(|val| val.as_array().cloned())
        .unwrap_or_default();
    let hosts_today = read_json(&supervisor.home.join("supervisor").join("hosts_today.json"))
        .and_then(|val| val.as_array().map(|rows| rows.len() as u64))
        .unwrap_or(0);
    let went_back = read_jsonl(&supervisor.home.join("supervisor").join("went_back.jsonl"));
    let self_edit = if sandbox == "on" { "on" } else { "off" };
    Ok(json!({
        "sandbox": sandbox,
        "reason": reason,
        "self_edit": self_edit,
        "version": {"release": RELEASE, "own_edits": 0, "playbooks": playbooks},
        "last_good": last_good,
        "went_back": went_back,
        "waiting": waiting,
        "spend": {"spent_usd": budget.spent_total_usd, "cap_usd": cap},
        "earned": null,
        "hosts_today": hosts_today,
        "not_built": {"earned": NO_EARNED},
    }))
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .ok()
        .map_or_else(Default::default, |text| {
            text.lines()
                .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
                .collect()
        })
}

fn playbooks(home: &Path) -> Result<Map<String, Value>, String> {
    MINERS
        .iter()
        .map(|miner| Ok(((*miner).to_owned(), json!(version(home, miner)?))))
        .collect()
}

fn version(home: &Path, miner: &str) -> Result<u64, String> {
    let path = home
        .join("playbook")
        .join(miner)
        .join("playbook_history.jsonl");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let Some(last) = text.lines().rev().find(|line| !line.trim().is_empty()) else {
        return Ok(0);
    };
    serde_json::from_str::<Value>(last)
        .ok()
        .and_then(|row| row.get("version")?.as_u64())
        .ok_or_else(|| format!("{}: the last row has no version", path.display()))
}
