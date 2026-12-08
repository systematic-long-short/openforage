use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::sync::PoisonError;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::channel::Channel;
use crate::engine::Outcome;
use crate::{Supervisor, budget};

const ALPHA: f64 = 0.10;
const TARGET_PAIRS: f64 = 24.0;
const FIRST_PAIR: u32 = 5;
const LIVE: [&str; 2] = ["smoke", "running"];
const APPLIED: [(&str, &str); 3] = [("prompt", "PR-"), ("memory", "ME-"), ("skill", "SK-")];
const LOWER_IS_WORSE: [&str; 2] = ["local_check_pass_share", "novelty"];
const HIGHER_IS_WORSE: [&str; 4] = [
    "too_similar_rate",
    "model_spend",
    "calibration_error",
    "own_correlation",
];

type Refused = (&'static str, String);

#[derive(Clone, Copy)]
struct Interval {
    pairs: u32,
    delta: f64,
    low: f64,
    high: f64,
}

struct Measured {
    score: Option<Interval>,
    mean_a: f64,
    guards: Vec<Value>,
    worse: Vec<String>,
}

/// Decides one experiment by the keep rule, which no agent's code can change: keep only when the interval's low end is above zero and no guard is worse.
pub(crate) fn decide(supervisor: &Supervisor, channel: &Channel, args: &Value) -> Outcome {
    let id = text(args, "id")?;
    let decision = text(args, "decision")?;
    let reason = text(args, "reason")?;
    let _writing = supervisor
        .writing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let root = supervisor.home.join("playbook");
    let record = latest(&root.join("experiments.jsonl"), &id)?.ok_or_else(|| {
        refused(format!(
            "experiment.decide: no experiment {id} on this machine"
        ))
    })?;
    allowed(channel, &record, &id, &decision)?;
    let state = record.get("state").and_then(Value::as_str).unwrap_or("");
    if !LIVE.contains(&state) {
        return Err(refused(format!(
            "experiment.decide: {id} is already {state}"
        )));
    }
    let measured = measure(&root, &id)?;
    let decided = Decided {
        root: &root,
        by: Value::from(channel.stamp()),
        id: &id,
        record: &record,
        reason: &reason,
        measured: &measured,
    };
    let enough = measured
        .score
        .is_some_and(|score| score.pairs >= FIRST_PAIR);
    let harm = enough
        && (measured.score.is_some_and(|score| score.high < 0.0) || !measured.worse.is_empty());
    match (harm, decision.as_str()) {
        (_, "revert") => decided.close("reverted", "revert", &Value::from(channel.stamp())),
        (true, _) => decided.close("stopped", "revert", &Value::from("judge")),
        (false, "keep") => decided.keep(),
        (false, "extend") => decided.extend(args),
        (false, other) => Err(refused(format!(
            "experiment.decide: decision must be keep, revert or extend, not {other}"
        ))),
    }
}

/// Reads one experiment as the judge would measure it now, and writes nothing: the pairs so far, the gain with its interval, and each guard.
pub(crate) fn progress(supervisor: &Supervisor, args: &Value) -> Outcome {
    let id = text(args, "id")?;
    let _writing = supervisor
        .writing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let root = supervisor.home.join("playbook");
    let record = latest(&root.join("experiments.jsonl"), &id)?.ok_or_else(|| {
        refused(format!(
            "experiment.progress: no experiment {id} on this machine"
        ))
    })?;
    let measured = measure(&root, &id)?;
    let read = Decided {
        root: &root,
        by: Value::Null,
        id: &id,
        record: &record,
        reason: "",
        measured: &measured,
    };
    Ok(
        json!({"id": id, "pairs": measured.score.map_or(0, |score| score.pairs), "effect": read.effect(), "guards": measured.guards}),
    )
}

struct Decided<'a> {
    root: &'a Path,
    by: Value,
    id: &'a str,
    record: &'a Map<String, Value>,
    reason: &'a str,
    measured: &'a Measured,
}

impl Decided<'_> {
    fn effect(&self) -> Value {
        let name = if miner(self.record) == "views" {
            "view_score"
        } else {
            "signal_score"
        };
        self.measured.score.map_or(Value::Null, |score| {
            let absolute = json!({"delta": score.delta, "low": score.low, "high": score.high});
            let base = self.measured.mean_a;
            if base.abs() > f64::EPSILON {
                json!({"name": name, "delta": score.delta / base, "low": score.low / base, "high": score.high / base, "absolute": absolute, "pairs": score.pairs, "first_pair": FIRST_PAIR})
            } else {
                json!({"name": name, "delta": null, "low": null, "high": null, "reason": "arm A's mean score is zero, so the change has no relative size", "absolute": absolute, "pairs": score.pairs, "first_pair": FIRST_PAIR})
            }
        })
    }

    fn row(&self, state: &str, decision: &str, decided_by: &Value) -> Value {
        json!({"id": self.id, "state": state, "decision": decision, "decided_by": decided_by, "reason": self.reason, "effect": self.effect(), "guards": self.measured.guards, "decided_at": stamp()})
    }

    fn close(&self, state: &str, decision: &str, decided_by: &Value) -> Outcome {
        let row = self.row(state, decision, decided_by);
        append(&self.root.join("experiments.jsonl"), &row)?;
        if let Some(proposal) = proposal_id(self.record) {
            append(
                &self.root.join("proposals.jsonl"),
                &json!({"id": proposal, "state": state, "experiment": self.id}),
            )?;
        }
        Ok(row)
    }

    fn keep(&self) -> Outcome {
        let score = self.measured.score.ok_or_else(|| {
            refused(format!(
                "experiment.decide: {} has no finished pair, so it cannot be kept",
                self.id
            ))
        })?;
        if score.pairs < FIRST_PAIR {
            return Err(refused(format!(
                "experiment.decide: {} has {} pairs; a keep needs at least {FIRST_PAIR}",
                self.id, score.pairs
            )));
        }
        if score.low <= 0.0 {
            return Err(refused(format!(
                "experiment.decide: {} is not kept: its interval's low end is {} (a keep needs it above zero)",
                self.id, score.low
            )));
        }
        if !self.measured.worse.is_empty() {
            return Err(refused(format!(
                "experiment.decide: {} is not kept: a guard is worse ({})",
                self.id,
                self.measured.worse.join(", ")
            )));
        }
        let proposal = self.applicable()?;
        let decided = self.row("kept", "keep", &self.by);
        let version = commit(self.root, miner(self.record), &proposal, self.id, &decided)?;
        let row = json!({"id": self.id, "state": "kept", "decision": "keep", "decided_by": self.by, "reason": self.reason, "effect": self.effect(), "guards": self.measured.guards, "version": version, "decided_at": stamp()});
        append(&self.root.join("experiments.jsonl"), &row)?;
        append(
            &self.root.join("proposals.jsonl"),
            &json!({"id": proposal.get("id"), "state": "kept", "experiment": self.id, "version": version}),
        )?;
        Ok(row)
    }

    fn applicable(&self) -> Result<Map<String, Value>, Refused> {
        let wanted = proposal_id(self.record).ok_or_else(|| refused(format!("experiment.decide: {}'s arm B is not a playbook proposal, and this build applies only proposals", self.id)))?;
        let proposal = latest(&self.root.join("proposals.jsonl"), &wanted)?.ok_or_else(|| {
            refused(format!(
                "experiment.decide: {}'s proposal {wanted} is not in the queue",
                self.id
            ))
        })?;
        let kind = proposal.get("kind").and_then(Value::as_str).unwrap_or("");
        if APPLIED.iter().any(|(name, _)| *name == kind) {
            Ok(proposal)
        } else {
            Err(refused(format!(
                "experiment.decide: this build cannot apply a {kind} change, so {} cannot be kept",
                self.id
            )))
        }
    }

    fn extend(&self, args: &Value) -> Outcome {
        let wanted = args
            .get("sample")
            .and_then(|sample| sample.get("target"))
            .and_then(Value::as_u64);
        let current = self
            .record
            .get("sample")
            .and_then(|sample| sample.get("target"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        match wanted {
            Some(target) if target > current => {
                let mut sample = self
                    .record
                    .get("sample")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                sample.insert("target".to_owned(), Value::from(target));
                let row = json!({"id": self.id, "state": "running", "decision": "extend", "decided_by": self.by, "reason": self.reason, "sample": sample, "effect": self.effect(), "guards": self.measured.guards, "decided_at": stamp()});
                append(&self.root.join("experiments.jsonl"), &row)?;
                Ok(row)
            }
            _ => Err(refused(format!(
                "experiment.decide: an extend names a sample target above {current}"
            ))),
        }
    }
}

fn measure(root: &Path, id: &str) -> Result<Measured, Refused> {
    let path = root.join("experiments").join(id).join("pairs.jsonl");
    let pairs = lines(&path)?;
    let names = guard_names(&pairs);
    let mut arm_a = Vec::new();
    let mut differences = Vec::new();
    let mut changes: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
    let mut arms: Vec<(Vec<f64>, Vec<f64>)> = vec![(Vec::new(), Vec::new()); names.len()];
    for (index, pair) in pairs.iter().enumerate() {
        let (Some(a), Some(b)) = (number(pair, "a"), number(pair, "b")) else {
            return Err(unreadable(&path, index, "a and b must both be numbers"));
        };
        arm_a.push(a);
        differences.push(b - a);
        for ((name, list), (on_a, on_b)) in
            names.iter().zip(changes.iter_mut()).zip(arms.iter_mut())
        {
            let (a, b) = guard_arms(pair, name).ok_or_else(|| {
                unreadable(
                    &path,
                    index,
                    &format!("guard {name} must be [a, b], two numbers"),
                )
            })?;
            list.push(b - a);
            on_a.push(a);
            on_b.push(b);
        }
    }
    let mut guards = Vec::new();
    let mut worse = Vec::new();
    for ((name, list), (on_a, on_b)) in names.iter().zip(&changes).zip(&arms) {
        let lower_is_worse = direction(id, name)?;
        let found = interval(list);
        let bad = found.is_some_and(|found| {
            found.pairs >= FIRST_PAIR
                && if lower_is_worse {
                    found.high < 0.0
                } else {
                    found.low > 0.0
                }
        });
        if bad {
            worse.push(name.clone());
        }
        guards.push(json!({"name": name, "a": mean(on_a), "b": mean(on_b), "delta": found.map(|found| found.delta), "low": found.map(|found| found.low), "high": found.map(|found| found.high), "worse": bad}));
    }
    Ok(Measured {
        score: interval(&differences),
        mean_a: mean(&arm_a),
        guards,
        worse,
    })
}

fn direction(id: &str, name: &str) -> Result<bool, Refused> {
    if LOWER_IS_WORSE.contains(&name) {
        Ok(true)
    } else if HIGHER_IS_WORSE.contains(&name) {
        Ok(false)
    } else {
        Err((
            "needs_action",
            format!("experiment {id} names a guard this judge does not know: {name}"),
        ))
    }
}

fn unreadable(path: &Path, index: usize, what: &str) -> Refused {
    (
        "needs_action",
        format!(
            "{}: pair {} is not readable ({what}), so nothing is decided",
            path.display(),
            index + 1
        ),
    )
}

fn interval(values: &[f64]) -> Option<Interval> {
    let pairs = u32::try_from(values.len())
        .ok()
        .filter(|count| *count > 0)?;
    let n = f64::from(pairs);
    let delta = values.iter().sum::<f64>() / n;
    let variance =
        (values.iter().map(|value| value * value).sum::<f64>() / n - delta * delta).max(0.0);
    let rho2 = (-2.0 * ALPHA.ln() + (-2.0 * ALPHA.ln() + 1.0).ln()) / TARGET_PAIRS;
    let half = variance.sqrt()
        * (2.0 * (n * rho2 + 1.0) / (n * n * rho2) * ((n * rho2 + 1.0).sqrt() / ALPHA).ln()).sqrt();
    Some(Interval {
        pairs,
        delta,
        low: delta - half,
        high: delta + half,
    })
}

fn mean(values: &[f64]) -> f64 {
    u32::try_from(values.len())
        .ok()
        .filter(|count| *count > 0)
        .map_or(0.0, |count| values.iter().sum::<f64>() / f64::from(count))
}

fn commit(
    root: &Path,
    miner: &str,
    proposal: &Map<String, Value>,
    experiment: &str,
    decided: &Value,
) -> Result<i64, Refused> {
    let history = root.join(miner).join("playbook_history.jsonl");
    let rows = lines(&history)?;
    let last = rows.last().and_then(|row| row.get("version")).and_then(Value::as_i64).ok_or_else(|| ("needs_action", format!("the {miner} playbook has not been loaded on this machine yet; read it once (forager playbook show) and decide again")))?;
    let version = last + 1;
    let kind = proposal.get("kind").and_then(Value::as_str).unwrap_or("");
    let operation = proposal
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or("");
    let entry_id = match proposal.get("target_id").and_then(Value::as_str) {
        Some(target) => target.to_owned(),
        None => next_id(&rows, kind),
    };
    let at = stamp();
    let evidence = proposal
        .get("evidence")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let kept = json!({"id": experiment, "effect": decided.get("effect"), "guards": decided.get("guards"), "decision": "keep", "decided_by": decided.get("decided_by"), "reason": decided.get("reason")});
    let earlier = match current(&rows).remove(&entry_id) {
        Some(Value::Object(entry)) => Some(entry),
        _ => None,
    };
    if operation != "create" && earlier.is_none() {
        return Err(refused(format!(
            "experiment.decide: the {miner} playbook has no entry {entry_id} to change any more"
        )));
    }
    let (entries, removed) = if operation == "delete" {
        (Vec::new(), vec![Value::String(entry_id.clone())])
    } else {
        let mut entry = earlier.unwrap_or_else(|| {
            let mut fresh = Map::new();
            fresh.insert("created_at".to_owned(), Value::from(at.clone()));
            fresh.insert("source".to_owned(), Value::from(miner));
            fresh.insert("scope".to_owned(), Value::from("global"));
            fresh
        });
        for (key, value) in [
            ("id", Value::from(entry_id.clone())),
            ("kind", Value::from(kind)),
            (
                "content",
                proposal.get("content").cloned().unwrap_or(Value::Null),
            ),
            ("owner_miner", Value::from(miner)),
            ("evidence", evidence.clone()),
            ("experiment", kept.clone()),
            ("version", Value::from(version)),
            ("updated_at", Value::from(at.clone())),
        ] {
            entry.insert(key.to_owned(), value);
        }
        (vec![Value::Object(entry)], Vec::new())
    };
    let changes = match operation {
        "create" => "created",
        "update" => "updated",
        _ => "deleted",
    };
    let row = json!({"version": version, "outcome": "kept", "trigger": "experiment", "id": entry_id, "kind": kind, "owner_miner": miner, "changes": changes, "evidence": evidence, "experiment": kept, "proposal": proposal.get("id"), "entries": entries, "removed": removed, "created_at": at});
    append(&history, &row)?;
    Ok(version)
}

/// The playbook's entries as its history now holds them: each row's entries replace, and its removed ids drop, in order, as the runtime's `_state` folds them.
fn current(rows: &[Map<String, Value>]) -> Map<String, Value> {
    let mut entries = Map::new();
    for row in rows {
        for entry in row
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(id), Some(body)) =
                (entry.get("id").and_then(Value::as_str), entry.as_object())
            {
                entries.insert(id.to_owned(), Value::Object(body.clone()));
            }
        }
        for gone in row
            .get("removed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(id) = gone.as_str() {
                entries.remove(id);
            }
        }
    }
    entries
}

fn next_id(rows: &[Map<String, Value>], kind: &str) -> String {
    let prefix = APPLIED
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or("ME-", |(_, prefix)| prefix);
    let highest = rows
        .iter()
        .filter_map(|row| row.get("entries").and_then(Value::as_array))
        .flatten()
        .filter_map(|entry| entry.get("id").and_then(Value::as_str))
        .filter_map(|id| {
            id.strip_prefix(prefix)
                .and_then(|tail| tail.parse::<u64>().ok())
        })
        .max()
        .unwrap_or(0);
    format!("{prefix}{}", highest + 1)
}

fn guard_names(pairs: &[Map<String, Value>]) -> Vec<String> {
    let mut names: Vec<String> = pairs
        .iter()
        .filter_map(|pair| pair.get("guards").and_then(Value::as_object))
        .flat_map(|guards| guards.keys().cloned())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn guard_arms(pair: &Map<String, Value>, name: &str) -> Option<(f64, f64)> {
    let arms = pair.get("guards")?.get(name)?.as_array()?;
    match arms.as_slice() {
        [a, b] => Some((a.as_f64()?, b.as_f64()?)),
        _ => None,
    }
}

fn number(pair: &Map<String, Value>, name: &str) -> Option<f64> {
    pair.get(name).and_then(Value::as_f64)
}

/// Who may decide what: on the local channel a decision is a person's stop, a revert only; a miner's channel decides only its own miner's experiments.
fn allowed(
    channel: &Channel,
    record: &Map<String, Value>,
    id: &str,
    decision: &str,
) -> Result<(), Refused> {
    match channel {
        Channel::Local if decision != "revert" => Err(refused(format!(
            "experiment.decide: from the local channel a decision is a person's stop, a revert only; {id} is kept or extended from its miner's own channel"
        ))),
        Channel::Wake(agent) if agent.as_str() != miner(record) => Err(refused(format!(
            "experiment.decide: {id} is the {} miner's experiment, not the {agent} miner's",
            miner(record)
        ))),
        _ => Ok(()),
    }
}

fn proposal_id(record: &Map<String, Value>) -> Option<String> {
    record
        .get("b")
        .and_then(|b| b.get("proposal"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn miner(record: &Map<String, Value>) -> &str {
    record
        .get("miner")
        .and_then(Value::as_str)
        .unwrap_or("signals")
}

fn latest(path: &Path, id: &str) -> Result<Option<Map<String, Value>>, Refused> {
    let mut found: Option<Map<String, Value>> = None;
    for row in lines(path)? {
        if row.get("id").and_then(Value::as_str) == Some(id) {
            let mut merged = found.take().unwrap_or_default();
            merged.extend(row);
            found = Some(merged);
        }
    }
    Ok(found)
}

fn lines(path: &Path) -> Result<Vec<Map<String, Value>>, Refused> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(("needs_action", format!("{}: {error}", path.display()))),
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match serde_json::from_str::<Value>(line) {
            Ok(Value::Object(row)) => Ok(row),
            _ => Err((
                "needs_action",
                format!("{} has a line that cannot be read", path.display()),
            )),
        })
        .collect()
}

fn append(path: &Path, row: &Value) -> Result<(), Refused> {
    let mut text = python_style(row);
    text.push('\n');
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|error| ("needs_action", format!("{}: {error}", path.display())))
}

/// Writes a row as Python's `json.dumps(row, sort_keys=True)` does: sorted keys, ", " and ": " between items.
fn python_style(row: &Value) -> String {
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, PythonStyle);
    match row.serialize(&mut serializer) {
        Ok(()) => String::from_utf8(out).unwrap_or_default(),
        Err(_) => row.to_string(),
    }
}

struct PythonStyle;

impl serde_json::ser::Formatter for PythonStyle {
    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        if first {
            Ok(())
        } else {
            writer.write_all(b", ")
        }
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
        writer.write_all(b": ")
    }
}

fn text(args: &Value, name: &str) -> Result<String, Refused> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| refused(format!("experiment.decide needs {name}")))
}

fn refused(message: String) -> Refused {
    ("bad_input", message)
}

/// The time now as `%Y-%m-%dT%H:%M:%SZ` in UTC, the form the runtime's `settings.now()` writes.
pub(crate) fn stamp() -> String {
    let seconds = budget::now_ms().div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn civil(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}
