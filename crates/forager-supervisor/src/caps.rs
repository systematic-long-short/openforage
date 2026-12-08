use std::collections::BTreeMap;
use std::path::Path;
use std::sync::PoisonError;

use serde_json::{Value, json};
use toml::Table;

use crate::engine::Outcome;
use crate::settings::Settings;
use crate::{Supervisor, budget};

const AGENTS: [&str; 3] = ["lead", "signals", "views"];
const SLACK_USD: f64 = 1e-9;
const OWNER: &str = "the owner cap is a person's to change: run `forager settings set budget.owner_cap_usd <amount>`";

type Refused = (&'static str, String);

/// Sets one agent's daily cap in the settings, unless the agents' caps would then add up to more than the owner cap.
pub(crate) fn set(supervisor: &Supervisor, args: &Value) -> Outcome {
    let agent = agent(args)?;
    let cap = cap(args)?;
    let _writing = supervisor
        .writing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let path = supervisor.home.join("settings.toml");
    let mut table = read(&path)?;
    place(&mut table, agent, cap)?;
    check(&table, &path)?;
    write(&path, &table)?;
    Ok(json!({"agent": agent, "cap_usd": cap}))
}

fn agent(args: &Value) -> Result<&str, Refused> {
    match args.get("agent").and_then(Value::as_str) {
        Some(name) if AGENTS.contains(&name) => Ok(name),
        Some("owner") => Err(("needs_action", OWNER.to_owned())),
        _ => Err((
            "bad_input",
            "budget.set: agent must be lead, signals or views".to_owned(),
        )),
    }
}

fn cap(args: &Value) -> Result<f64, Refused> {
    match args.get("cap_usd").and_then(Value::as_f64) {
        Some(cap) if cap >= 0.0 => Ok(cap),
        _ => Err((
            "bad_input",
            "budget.set: cap_usd must be a number of US dollars a day, zero or more".to_owned(),
        )),
    }
}

fn read(path: &Path) -> Result<Table, Refused> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(("needs_action", format!("{}: {error}", path.display()))),
    };
    text.parse()
        .map_err(|error| ("needs_action", format!("{}: {error}", path.display())))
}

fn place(table: &mut Table, agent: &str, cap: f64) -> Result<(), Refused> {
    let caps = section(section(table, "budget")?, "caps")?;
    caps.insert(agent.to_owned(), toml::Value::Float(cap));
    Ok(())
}

fn section<'a>(table: &'a mut Table, name: &str) -> Result<&'a mut Table, Refused> {
    table
        .entry(name)
        .or_insert_with(|| toml::Value::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| {
            (
                "needs_action",
                format!("settings.toml: {name} is not a section"),
            )
        })
}

fn check(table: &Table, path: &Path) -> Result<(), Refused> {
    let settings: Settings = table
        .clone()
        .try_into()
        .map_err(|error| ("needs_action", format!("{}: {error}", path.display())))?;
    let owner = settings.owner_cap();
    let asked: BTreeMap<String, f64> = budget::asked(&settings, owner).into_iter().collect();
    let total = asked.values().fold(0.0, |total, cap| total + cap);
    if total > owner + SLACK_USD {
        return Err((
            "bad_input",
            format!("the agents' caps add up to ${total:.2}, above the owner cap of ${owner:.2}"),
        ));
    }
    Ok(())
}

fn write(path: &Path, table: &Table) -> Result<(), Refused> {
    let text = toml::to_string(table).map_err(|error| ("failed", error.to_string()))?;
    forager_core::fs_util::atomic_write(path, text.as_bytes(), false)
        .map_err(|error| ("failed", format!("{}: {error}", path.display())))
}
