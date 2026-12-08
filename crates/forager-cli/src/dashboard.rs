use std::process::{Command, Stdio};

use forager_core::Kernel;
use forager_types::Exit;
use serde_json::{Value, json};

use crate::finish;

const SAID: &str = "The link works once and ends in 60 seconds. If no browser opens, copy it. Your key never leaves this machine.";

pub fn run(as_json: bool) -> Exit {
    let outcome = Kernel::start().and_then(|mut kernel| kernel.call("dashboard.link", json!({})));
    if let (false, Ok(Ok(value))) = (as_json, &outcome) {
        open(value["url"].as_str().unwrap_or_default());
    }
    finish(outcome, as_json, link_text)
}

pub fn open(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = Command::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn link_text(value: &Value) -> String {
    let until = value["expires_at"]
        .as_str()
        .and_then(|at| at.get(11..19))
        .unwrap_or("—");
    format!(
        "{}\n{SAID}\nexpires {until} UTC",
        value["url"].as_str().unwrap_or("—")
    )
}
