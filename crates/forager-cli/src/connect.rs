use std::io::{BufRead, IsTerminal};
use std::path::Path;

use forager_core::supervisor::home;
use forager_providers::{Catalog, ProviderEntry, ProviderError, key_for, store_key, verify};
use forager_types::Failure;
use serde_json::{Value, json};

/// Connects one provider with a pasted key, or lists the connected providers.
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
    let entry = catalog.providers.get(id).ok_or_else(|| {
        Failure::new(
            "bad_input",
            &format!("{id} is not a provider in the catalogue"),
        )
    })?;
    let key = read_key(entry)?;
    verify(entry, &key).map_err(|error| provider_failure(&error))?;
    store(&home, &entry.id, &key)?;
    Ok(json!({"status": "connected", "provider": entry.id, "models_available": entry.models.len()}))
}

fn connected(catalog: &Catalog, home: &Path) -> Value {
    let reachable: Vec<&ProviderEntry> = catalog
        .providers
        .values()
        .filter(|provider| provider.base_url().is_some())
        .collect();
    let providers: Vec<Value> = reachable
        .iter()
        .filter(|provider| key_for(provider, home).is_ok())
        .map(|provider| json!({"id": provider.id, "name": provider.name, "models_available": provider.models.len()}))
        .collect();
    json!({"connected": providers, "providers_available": reachable.len()})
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
