use std::path::Path;

use forager_providers::{Catalog, ProviderEntry, key_for, probe_vendor};

use crate::settings::Settings;

const PREFERRED: [&str; 7] = [
    "chatgpt-plan",
    "claude-plan",
    "gemini-plan",
    "anthropic",
    "openai",
    "openrouter",
    "google",
];
const NO_PROVIDER: &str = "no model provider is connected: sign into a native CLI plan (`codex`, `claude`, `gemini`) or set an API key (for example ANTHROPIC_API_KEY, OPENAI_API_KEY, or OPENROUTER_API_KEY)";

pub(crate) fn chosen(
    settings: &Settings,
    agent: &str,
    asked: Option<&str>,
    catalog: &Catalog,
    home: &Path,
) -> Result<String, String> {
    let set = asked
        .map(str::to_owned)
        .or_else(|| settings.models.get(agent).cloned())
        .or_else(|| settings.models.get("default").cloned());
    if let Some(name) = set {
        return Ok(name);
    }
    connected(catalog, home)
        .into_iter()
        .find_map(newest)
        .ok_or_else(|| NO_PROVIDER.to_owned())
}

pub(crate) fn is_provider_ready(provider: &ProviderEntry, home: &Path) -> bool {
    if let Some(vendor) = provider.cli_vendor() {
        return probe_vendor(vendor).ready;
    }
    provider.base_url().is_some() && key_for(provider, home).is_ok()
}

pub(crate) fn connected<'a>(catalog: &'a Catalog, home: &Path) -> Vec<&'a ProviderEntry> {
    let mut providers: Vec<&ProviderEntry> = catalog
        .providers
        .values()
        .filter(|provider| is_provider_ready(provider, home))
        .collect();
    providers.sort_by_key(|provider| {
        let rank = PREFERRED.iter().position(|id| *id == provider.id);
        (rank.unwrap_or(PREFERRED.len()), provider.id.clone())
    });
    providers
}

fn newest(provider: &ProviderEntry) -> Option<String> {
    provider
        .models
        .values()
        .filter(|model| model.tool_call && (provider.is_cli_plan() || model.cost.is_some()))
        .max_by(|left, right| left.release_date.cmp(&right.release_date))
        .map(|model| format!("{}/{}", provider.id, model.id))
}
