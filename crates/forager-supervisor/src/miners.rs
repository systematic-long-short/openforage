use std::sync::PoisonError;

use forager_core::registry::{self, Stopped};
use serde_json::{Value, json};

use crate::engine::Outcome;
use crate::{Supervisor, budget};

type Refused = (&'static str, String);

/// Which miners are stopped, from the registry the daemon reads before it wakes a miner.
pub(crate) fn read(supervisor: &Supervisor) -> Outcome {
    answer(registry::stopped(&supervisor.home))
}

/// Marks the named miners stopped, or releases them, in the registry.
pub(crate) fn mark(supervisor: &Supervisor, args: &Value) -> Outcome {
    let miners = names(args)?;
    let stop = args
        .get("stopped")
        .and_then(Value::as_bool)
        .ok_or_else(|| refused("miners.mark: stopped must be true or false".to_owned()))?;
    let _writing = supervisor
        .writing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let at_ms = stop.then(budget::now_ms);
    answer(registry::mark(&supervisor.home, &miners, at_ms))
}

fn answer(stopped: Result<Stopped, String>) -> Outcome {
    stopped
        .map(|stopped| json!({"stopped": stopped}))
        .map_err(|reason| ("needs_action", reason))
}

fn names(args: &Value) -> Result<Vec<String>, Refused> {
    args.get("miners")
        .and_then(Value::as_array)
        .ok_or_else(|| refused("miners.mark: miners must be a list".to_owned()))?
        .iter()
        .map(name)
        .collect()
}

fn name(value: &Value) -> Result<String, Refused> {
    match value.as_str() {
        Some(name) if registry::MINERS.contains(&name) => Ok(name.to_owned()),
        _ => Err(refused(format!(
            "unknown miner {value}; the miners are signals and views"
        ))),
    }
}

fn refused(message: String) -> Refused {
    ("bad_input", message)
}
