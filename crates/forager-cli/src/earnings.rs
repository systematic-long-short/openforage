use forager_core::Kernel;
use forager_types::Exit;
use serde_json::{Value, json};

use crate::finish;

const FORAGE_NOTE: &str = "FORAGE: Discretionary quarterly bonus. Not guaranteed.";

pub fn run(as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| kernel.call("earnings.summary", json!({})));
    let unavailable = match &outcome {
        Ok(Ok(value)) if value["state"] == "unavailable" => {
            Some(value["set_up"].as_bool() == Some(true))
        }
        _ => None,
    };
    let exit = finish(outcome, as_json, earnings_text);
    match (unavailable, exit) {
        (Some(true), Exit::Done) => Exit::ServerUnavailable,
        (Some(false), Exit::Done) => Exit::NeedsAction,
        _ => exit,
    }
}

fn said<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn earnings_text(value: &Value) -> String {
    if value["state"] == "unavailable" {
        return format!(
            "Earnings: unavailable\nReason: {}\nPayouts: {}",
            said(value, "error"),
            said(&value["payouts"], "reason")
        );
    }
    let owed = value["owed"]["display"].as_str().unwrap_or("—");
    let earned = value["payouts"]["paid_on_chain_usdc"]
        .as_str()
        .unwrap_or("—");
    let mut lines = vec![
        format!("{:<8}{:>20}{:>12}", "", "earned · lifetime", "owed"),
        format!("{:<8}{:>20}{:>12}", "USDC", earned, owed),
        format!(
            "{:<8}{:>20}{:>12}",
            "FORAGE",
            value["forage"]["earned"]["display"].as_str().unwrap_or("—"),
            "—"
        ),
        FORAGE_NOTE.to_owned(),
        said(&value["payouts"], "reason").to_owned(),
        said(&value["forage"], "reason").to_owned(),
        source_line(value),
    ];
    lines.retain(|line| !line.is_empty());
    if !said(value, "error").is_empty() {
        lines.push(format!(
            "Warning: the central ledger did not answer, so this is the last answer kept: {}",
            said(value, "error")
        ));
    }
    lines.join("\n")
}

fn source_line(value: &Value) -> String {
    let entries = value["records"].as_array().map_or(0, Vec::len);
    let freshness = value["freshnessState"]
        .as_str()
        .unwrap_or("freshness not reported");
    let kept = if value["fromCache"].as_bool() == Some(true) {
        "kept answer of the central ledger"
    } else {
        "central ledger"
    };
    let stale = if value["stale"].as_bool() == Some(true) {
        " · stale"
    } else {
        ""
    };
    let at = value["sourceAsOfUtc"]
        .as_str()
        .map_or_else(String::new, |at| format!(" · as of {at}"));
    format!("Source: {kept} · {freshness}{stale}{at} · {entries} ledger entries")
}
