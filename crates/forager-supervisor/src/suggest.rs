use std::io::Write;
use std::path::Path;

use forager_core::fs_util::{create_dir_owner_only, open_owner_only_append};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::channel::Channel;
use crate::engine::Outcome;

const FILE: &str = "suggestions.jsonl";

/// Keeps one suggestion for the person about what an agent cannot change itself; the channel names its author.
pub(crate) fn record(supervisor: &Supervisor, channel: &Channel, args: &Value) -> Outcome {
    let text = text(args)?;
    let evidence = args.get("evidence").cloned().unwrap_or(Value::Null);
    let _held = supervisor.writing.lock().map_err(|_| {
        (
            "needs_action",
            "the supervisor's write lock was poisoned".to_owned(),
        )
    })?;
    let folder = supervisor.home.join("supervisor");
    let path = folder.join(FILE);
    let id = format!("S-{}", kept(&path)? + 1);
    let row = json!({"id": id, "text": text, "evidence": evidence, "author": channel.stamp(), "state": "waiting", "created_at": crate::judge::stamp()});
    append(&folder, &path, &row)?;
    Ok(json!({"suggestion_id": id}))
}

fn text(args: &Value) -> Result<String, (&'static str, String)> {
    match args.get("text").and_then(Value::as_str).map(str::trim) {
        Some(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err(("bad_input", "supervisor.suggest needs text".to_owned())),
    }
}

fn kept(path: &Path) -> Result<usize, (&'static str, String)> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().filter(|line| !line.trim().is_empty()).count()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(("needs_action", format!("{}: {error}", path.display()))),
    }
}

fn append(folder: &Path, path: &Path, row: &Value) -> Result<(), (&'static str, String)> {
    let failed = |error: std::io::Error| ("needs_action", format!("{}: {error}", path.display()));
    create_dir_owner_only(folder).map_err(failed)?;
    let mut file = open_owner_only_append(path, false).map_err(failed)?;
    writeln!(file, "{row}").map_err(failed)?;
    file.sync_data().map_err(failed)
}
