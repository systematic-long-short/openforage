use std::sync::PoisonError;

use forager_providers::{
    Catalog, Completion, Message, Price, ProviderError, Request, complete, key_for,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::budget::{self, Budget};
use crate::channel::Channel;
use crate::ledger::Entry;
use crate::settings::{self, Settings};
use crate::{Supervisor, models};

const AGENTS: [&str; 3] = ["lead", "signals", "views"];
const DEFAULT_MAX_TOKENS: u32 = 4096;
const TOKENS_PER_PRICE_UNIT: f64 = 1_000_000.0;

#[derive(Deserialize)]
struct Incoming {
    id: u64,
    call: String,
    #[serde(default)]
    args: Value,
}

#[derive(Deserialize)]
struct ModelCall {
    agent: String,
    model: Option<String>,
    system: Option<String>,
    messages: Vec<Message>,
    max_tokens: Option<u32>,
}

struct Refusal {
    kind: &'static str,
    message: String,
}

fn refusal(kind: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        kind,
        message: message.into(),
    }
}

impl From<ProviderError> for Refusal {
    fn from(error: ProviderError) -> Self {
        let kind = match error {
            ProviderError::Unreachable(_) => "server_unavailable",
            ProviderError::PlanQuotaLimited { .. } => "plan_quota_limited",
            _ => "needs_action",
        };
        refusal(kind, error.to_string())
    }
}

pub(crate) fn answer(supervisor: &Supervisor, channel: &Channel, line: &str) -> (String, bool) {
    let Ok(incoming) = serde_json::from_str::<Incoming>(line) else {
        let error = json!({"kind": "bad_input", "message": "the request is not a call"});
        return (
            json!({"id": 0, "ok": false, "error": error}).to_string(),
            false,
        );
    };
    if !channel.allows(&incoming.call) {
        let message = format!(
            "{} is not served on the {} channel",
            incoming.call,
            channel.stamp()
        );
        let error = json!({"kind": "bad_input", "message": message});
        return (
            json!({"id": incoming.id, "ok": false, "error": error}).to_string(),
            false,
        );
    }
    let outcome = match incoming.call.as_str() {
        "model.call" => model_call(supervisor, channel, incoming.args),
        "budget.read" => budget_read(supervisor),
        "providers.list" => providers_list(supervisor),
        "supervisor.stop" => Ok(json!({"status": "stopping"})),
        "engine.start" => engine_call(crate::engine::start(supervisor, channel, &incoming.args)),
        "engine.stop" => Ok(crate::engine::stop(supervisor)),
        "engine.state" => Ok(crate::engine::state(supervisor)),
        "budget.set" => engine_call(crate::caps::set(supervisor, &incoming.args)),
        "miners.read" => engine_call(crate::miners::read(supervisor)),
        "miners.mark" => engine_call(crate::miners::mark(supervisor, &incoming.args)),
        "supervisor.status" => engine_call(crate::report::status(supervisor)),
        "experiment.decide" => {
            engine_call(crate::judge::decide(supervisor, channel, &incoming.args))
        }
        "experiment.progress" => engine_call(crate::judge::progress(supervisor, &incoming.args)),
        "supervisor.suggest" => {
            engine_call(crate::suggest::record(supervisor, channel, &incoming.args))
        }
        other => Err(refusal("bad_input", format!("unknown call {other}"))),
    };
    let reply = match outcome {
        Ok(value) => json!({"id": incoming.id, "ok": true, "value": value}),
        Err(error) => {
            let detail = json!({"kind": error.kind, "message": error.message});
            json!({"id": incoming.id, "ok": false, "error": detail})
        }
    };
    (reply.to_string(), incoming.call == "supervisor.stop")
}

fn engine_call(outcome: crate::engine::Outcome) -> Result<Value, Refusal> {
    outcome.map_err(|(kind, message)| refusal(kind, message))
}

fn model_call(supervisor: &Supervisor, channel: &Channel, args: Value) -> Result<Value, Refusal> {
    let mut call: ModelCall =
        serde_json::from_value(args).map_err(|error| refusal("bad_input", error.to_string()))?;
    if let Channel::Wake(agent) = channel {
        call.agent.clone_from(agent);
    }
    if !AGENTS.contains(&call.agent.as_str()) {
        return Err(refusal("bad_input", "agent must be lead, signals or views"));
    }
    let settings =
        settings::read(&supervisor.home).map_err(|reason| refusal("needs_action", reason))?;
    if let Some(reason) = current_budget(supervisor, &settings).refusal(&call.agent) {
        return Err(refusal("budget_used_up", reason));
    }
    let extra = extra_provider_ids(&settings, call.model.as_deref());
    let catalog = Catalog::load_for_home(
        &Catalog::cache_path(&supervisor.home),
        &supervisor.home,
        &extra,
    )?;
    let name = models::chosen(
        &settings,
        &call.agent,
        call.model.as_deref(),
        &catalog,
        &supervisor.home,
    )
    .map_err(|reason| refusal("needs_action", reason))?;
    let (provider, model) = catalog.model(&name)?;
    let is_plan = provider.is_cli_plan();
    let price = if is_plan {
        Price { input: 0.0, output: 0.0 }
    } else {
        model.cost.clone().ok_or_else(|| {
            refusal(
                "needs_action",
                format!("{name} has no price in the catalogue, so its spend cannot be counted"),
            )
        })?
    };
    let key = if is_plan {
        String::new()
    } else {
        key_for(provider, &supervisor.home)?
    };
    let system = crate::rules::with_rules(call.system.as_deref());
    let request = Request {
        provider,
        model: &model.id,
        key: &key,
        system: Some(system.as_str()),
        messages: &call.messages,
        max_tokens: call.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
    };
    let completion = complete(&request)?;
    let cost_usd = if is_plan { 0.0 } else { cost(&completion, &price) };
    record(supervisor, &call.agent, &name, &completion, cost_usd)?;
    Ok(json!({
        "text": completion.text,
        "model": name,
        "usage": completion.usage,
        "cost_usd": cost_usd,
        "billing_mode": completion.billing_mode,
        "latency_ms": completion.latency_ms,
    }))
}

fn cost(completion: &Completion, price: &Price) -> f64 {
    let count = |tokens: u64| u32::try_from(tokens).map_or(f64::from(u32::MAX), f64::from);
    let usage = completion.usage;
    (count(usage.input_tokens) * price.input + count(usage.output_tokens) * price.output)
        / TOKENS_PER_PRICE_UNIT
}

fn record(
    supervisor: &Supervisor,
    agent: &str,
    model: &str,
    completion: &Completion,
    cost_usd: f64,
) -> Result<(), Refusal> {
    let entry = Entry {
        at_ms: budget::now_ms(),
        agent: agent.to_owned(),
        model: model.to_owned(),
        input_tokens: completion.usage.input_tokens,
        output_tokens: completion.usage.output_tokens,
        cost_usd,
        billing_mode: completion.billing_mode.clone(),
        latency_ms: completion.latency_ms,
    };
    let mut ledger = supervisor
        .ledger
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    ledger.record(entry).map_err(|error| {
        refusal(
            "failed",
            format!("the spend ledger could not be written: {error}"),
        )
    })
}

pub(crate) fn current_budget(supervisor: &Supervisor, settings: &Settings) -> Budget {
    let start = budget::day_start_ms(settings, budget::now_ms());
    let ledger = supervisor
        .ledger
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    Budget::of(settings, ledger.spent_since(start), start)
}

fn budget_read(supervisor: &Supervisor) -> Result<Value, Refusal> {
    let settings =
        settings::read(&supervisor.home).map_err(|reason| refusal("needs_action", reason))?;
    serde_json::to_value(current_budget(supervisor, &settings))
        .map_err(|error| refusal("failed", error.to_string()))
}

fn providers_list(supervisor: &Supervisor) -> Result<Value, Refusal> {
    let settings =
        settings::read(&supervisor.home).map_err(|reason| refusal("needs_action", reason))?;
    let extra = extra_provider_ids(&settings, None);
    let catalog = Catalog::load_for_home(
        &Catalog::cache_path(&supervisor.home),
        &supervisor.home,
        &extra,
    )?;
    let cli_plans = forager_providers::probe_all();
    let connected: Vec<Value> = models::connected(&catalog, &supervisor.home)
        .into_iter()
        .map(|provider| {
            let transport = if provider.is_cli_plan() { "cli_plan" } else { "api_key" };
            let how = if provider.is_cli_plan() { "Subscription CLI" } else { "API key" };
            json!({
                "id": provider.id,
                "name": provider.name,
                "transport": transport,
                "how": how,
                "models": provider.models.len(),
            })
        })
        .collect();
    let chosen: serde_json::Map<String, Value> = AGENTS
        .iter()
        .map(|agent| {
            let name = models::chosen(&settings, agent, None, &catalog, &supervisor.home).ok();
            ((*agent).to_owned(), json!(name))
        })
        .collect();
    Ok(json!({"connected": connected, "models": chosen, "cli_plans": cli_plans}))
}

fn extra_provider_ids<'a>(settings: &'a Settings, asked: Option<&'a str>) -> Vec<&'a str> {
    let mut ids: Vec<&'a str> = settings
        .models
        .values()
        .filter_map(|name| name.split_once('/').map(|(p, _)| p))
        .collect();
    if let Some(p) = asked.and_then(|name| name.split_once('/').map(|(p, _)| p)) {
        ids.push(p);
    }
    ids
}
