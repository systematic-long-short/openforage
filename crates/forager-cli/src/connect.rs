use std::io::{BufRead, IsTerminal};
use std::path::Path;

use forager_core::supervisor::home;
use forager_providers::cli_plan::{CliVendor, probe_all, probe_vendor, run_native_login};
use forager_providers::{Catalog, ProviderEntry, ProviderError, key_for, store_key, verify};
use forager_types::Failure;
use serde_json::{Value, json};

/// Connects one provider (native subscription CLI plan or API key), or lists connected providers.
///
/// # Errors
///
/// A [`Failure`] whose kind is the command's exit: an unknown provider is `bad_input`, a refused key `needs_action`,
/// and a provider that does not answer `server_unavailable`.
pub fn connect(provider: Option<&str>) -> Result<Value, Failure> {
    let home = home();
    let catalog =
        Catalog::load(&Catalog::cache_path(&home)).map_err(|error| provider_failure(&error))?;
    let Some(id) = provider else {
        return Ok(connected(&catalog, &home));
    };
    if let Some(vendor) = CliVendor::from_provider_id(id) {
        return connect_cli_plan(vendor);
    }
    let entry = catalog.providers.get(id).ok_or_else(|| {
        Failure::new(
            "bad_input",
            &format!(
                "{id} is not a provider in the catalogue (try chatgpt-plan, claude-plan, gemini-plan, openrouter, anthropic, openai, google, or moonshot)"
            ),
        )
    })?;
    let key = read_key(entry)?;
    verify(entry, &key).map_err(|error| provider_failure(&error))?;
    store(&home, &entry.id, &key)?;
    Ok(json!({
        "status": "connected",
        "provider": entry.id,
        "transport": "http_api",
        "models_available": entry.models.len(),
    }))
}

fn connect_cli_plan(vendor: CliVendor) -> Result<Value, Failure> {
    let mut status = probe_vendor(vendor);
    if !status.installed {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "{} CLI ({}) is not installed on PATH ({}).",
                vendor.display_name(),
                vendor.binary_name(),
                status.status,
            ),
        ));
    }
    if !status.ready && std::io::stdin().is_terminal() {
        status = run_native_login(vendor).map_err(|error| provider_failure(&error))?;
    }
    if !status.ready {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "{} is installed ({}) but not signed in ({}). Run `{}` in your terminal to sign in via the official vendor CLI.",
                status.name,
                status.binary_path.as_deref().unwrap_or(vendor.binary_name()),
                status.status,
                status.login_command.join(" "),
            ),
        ));
    }
    Ok(json!({
        "status": "connected",
        "provider": status.id,
        "name": status.name,
        "transport": "cli_plan",
        "billing_mode": "subscription_plan",
        "binary": status.binary_path,
        "detail": status.status,
        "models_available": status.models,
    }))
}

fn connected(catalog: &Catalog, home: &Path) -> Value {
    let reachable: Vec<&ProviderEntry> = catalog
        .providers
        .values()
        .filter(|provider| provider.base_url().is_some())
        .collect();
    let mut providers: Vec<Value> = reachable
        .iter()
        .filter(|provider| key_for(provider, home).is_ok())
        .map(|provider| {
            json!({
                "id": provider.id,
                "name": provider.name,
                "transport": "http_api",
                "models_available": provider.models.len(),
            })
        })
        .collect();
    let cli_plans = probe_all();
    for plan in &cli_plans {
        if plan.ready {
            providers.push(json!({
                "id": plan.id,
                "name": plan.name,
                "transport": "cli_plan",
                "billing_mode": "subscription_plan",
                "detail": plan.status,
            }));
        }
    }
    json!({
        "connected": providers,
        "cli_plans": cli_plans,
        "providers_available": reachable.len() + cli_plans.len(),
    })
}

fn read_key(entry: &ProviderEntry) -> Result<String, Failure> {
    let prompt = format!("Paste your {} API key: ", entry.name);
    let read = if std::io::stdin().is_terminal() {
        rpassword::prompt_password(prompt)
    } else {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).map(|_| line)
    };
    let key = read.map_err(|error| Failure::new("failed", &error.to_string()))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(Failure::new("bad_input", "no key was given"));
    }
    Ok(key.to_owned())
}

fn store(home: &Path, id: &str, key: &str) -> Result<(), Failure> {
    store_key(home, id, key)
        .map_err(|error| Failure::new("failed", &format!("the key could not be stored: {error}")))
}

fn provider_failure(error: &ProviderError) -> Failure {
    let kind = match error {
        ProviderError::Unreachable(_) => "server_unavailable",
        ProviderError::NoAdapter(_) | ProviderError::UnknownModel(_) => "bad_input",
        _ => "needs_action",
    };
    Failure::new(kind, &error.to_string())
}
