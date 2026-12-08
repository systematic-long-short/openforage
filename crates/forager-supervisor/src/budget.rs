use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::settings::Settings;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const LEAD_SHARE: f64 = 0.25;

#[derive(Debug, Serialize)]
pub(crate) struct Budget {
    pub(crate) owner_cap_usd: f64,
    pub(crate) caps_usd: BTreeMap<String, f64>,
    pub(crate) spent_usd: BTreeMap<String, f64>,
    pub(crate) spent_total_usd: f64,
    pub(crate) day_started_at_ms: i64,
}

impl Budget {
    pub(crate) fn of(
        settings: &Settings,
        spent: BTreeMap<String, f64>,
        day_started_at_ms: i64,
    ) -> Self {
        let owner_cap_usd = settings.owner_cap();
        let caps_usd = caps(settings, owner_cap_usd);
        let spent_total_usd = spent.values().fold(0.0, |total, value| total + value);
        Self {
            owner_cap_usd,
            caps_usd,
            spent_usd: spent,
            spent_total_usd,
            day_started_at_ms,
        }
    }

    pub(crate) fn refusal(&self, agent: &str) -> Option<String> {
        if self.spent_total_usd >= self.owner_cap_usd {
            return Some(format!(
                "the day's model budget of {} is used up; it renews when the budget day starts again",
                dollars(self.owner_cap_usd)
            ));
        }
        let cap = self.caps_usd.get(agent).copied().unwrap_or(0.0);
        let spent = self.spent_usd.get(agent).copied().unwrap_or(0.0);
        (spent >= cap).then(|| {
            format!(
                "the {agent} agent's model budget of {} for today is used up",
                dollars(cap)
            )
        })
    }
}

fn dollars(amount: f64) -> String {
    if amount >= 0.01 || amount == 0.0 {
        format!("${amount:.2}")
    } else {
        format!("${amount}")
    }
}

fn caps(settings: &Settings, owner_cap: f64) -> BTreeMap<String, f64> {
    asked(settings, owner_cap)
        .into_iter()
        .map(|(agent, cap)| (agent, cap.min(owner_cap)))
        .collect()
}

/// The cap the settings ask for each agent, the Lead and the chosen miners in that order, before the owner cap bounds it.
pub(crate) fn asked(settings: &Settings, owner_cap: f64) -> Vec<(String, f64)> {
    let miners = settings.chosen_miners();
    let both =
        miners.iter().any(|name| name == "signals") && miners.iter().any(|name| name == "views");
    let mut shares = vec![("lead", LEAD_SHARE)];
    if both {
        shares.extend([("signals", 0.25), ("views", 0.5)]);
    } else {
        shares.extend(miners.iter().filter_map(|name| miner_share(name)));
    }
    shares
        .into_iter()
        .map(|(agent, share)| {
            let chosen = settings.budget.caps.get(agent).copied();
            (agent.to_owned(), chosen.unwrap_or(owner_cap * share))
        })
        .collect()
}

fn miner_share(name: &str) -> Option<(&'static str, f64)> {
    match name {
        "signals" => Some(("signals", 0.75)),
        "views" => Some(("views", 0.75)),
        _ => None,
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

pub(crate) fn day_start_ms(settings: &Settings, now_ms: i64) -> i64 {
    let offset = settings
        .budget
        .day_starts_at
        .as_deref()
        .and_then(minutes_after_midnight)
        .unwrap_or(0)
        * 60_000;
    let start = now_ms - (now_ms - offset).rem_euclid(DAY_MS);
    if start > now_ms {
        start - DAY_MS
    } else {
        start
    }
}

fn minutes_after_midnight(text: &str) -> Option<i64> {
    let (hours, minutes) = text.split_once(':')?;
    let hours: i64 = hours.parse().ok().filter(|value| (0..24).contains(value))?;
    let minutes: i64 = minutes
        .parse()
        .ok()
        .filter(|value| (0..60).contains(value))?;
    Some(hours * 60 + minutes)
}
