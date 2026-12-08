use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub const MINERS: [&str; 2] = ["signals", "views"];
const FILE: &str = "agent_registry.json";

/// The miners a person or the Lead stopped, each with the time it was stopped in milliseconds since 1970.
pub type Stopped = BTreeMap<String, i64>;

#[must_use]
pub fn path(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// Reads which miners are stopped; a missing file means none is.
///
/// # Errors
///
/// The reason the file exists but cannot be read as the registry.
pub fn stopped(home: &Path) -> Result<Stopped, String> {
    let target = path(home);
    let text = match std::fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Stopped::new()),
        Err(error) => return Err(format!("{}: {error}", target.display())),
    };
    parse(&text)
        .ok_or_else(|| format!("{}: the file is not the miners' registry", target.display()))
}

fn parse(text: &str) -> Option<Stopped> {
    let value: Value = serde_json::from_str(text).ok()?;
    value
        .get("stopped")?
        .as_object()?
        .iter()
        .map(|(name, at)| Some((name.clone(), at.as_i64()?)))
        .collect()
}

/// Marks the named miners stopped at `at_ms`, or releases them when `at_ms` is `None`, and returns the registry after the change.
///
/// # Errors
///
/// The reason the registry cannot be read or written.
pub fn mark(home: &Path, miners: &[String], at_ms: Option<i64>) -> Result<Stopped, String> {
    let mut stopped = stopped(home)?;
    for name in miners {
        match at_ms {
            Some(at) => {
                stopped.entry(name.clone()).or_insert(at);
            }
            None => {
                stopped.remove(name);
            }
        }
    }
    write(home, &stopped)?;
    Ok(stopped)
}

fn write(home: &Path, stopped: &Stopped) -> Result<(), String> {
    let target = path(home);
    let data = json!({"stopped": stopped}).to_string();
    crate::fs_util::atomic_write(&target, data.as_bytes(), false)
        .map_err(|error| format!("{}: {error}", target.display()))
}
