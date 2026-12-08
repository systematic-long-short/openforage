use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::ProviderError;

pub const CATALOG_URL: &str = "https://openforage.ai/agent/models.json";
const CATALOG_VARIABLE: &str = "FORAGER_CATALOG_URL";
const REFRESH_AFTER: Duration = Duration::from_hours(24);
const KNOWN_BASES: [(&str, &str); 5] = [
    ("anthropic", "https://api.anthropic.com/v1"),
    ("google", "https://generativelanguage.googleapis.com/v1beta/openai"),
    ("moonshot", "https://api.moonshot.ai/v1"),
    ("openai", "https://api.openai.com/v1"),
    ("openrouter", "https://openrouter.ai/api/v1"),
];

const FALLBACK_CATALOG_JSON: &str = r#"{
  "openrouter": {
    "id": "openrouter",
    "name": "OpenRouter",
    "env": ["OPENROUTER_API_KEY"],
    "api": "https://openrouter.ai/api/v1",
    "models": {
      "openai/gpt-5": { "id": "openai/gpt-5", "name": "GPT-5", "release_date": "2025-08-07", "tool_call": true, "cost": { "input": 1.25, "output": 10.0 } },
      "google/gemini-2.5-pro": { "id": "google/gemini-2.5-pro", "name": "Gemini 2.5 Pro", "release_date": "2025-06-17", "tool_call": true, "cost": { "input": 1.25, "output": 10.0 } },
      "anthropic/claude-sonnet-4": { "id": "anthropic/claude-sonnet-4", "name": "Claude Sonnet 4", "release_date": "2025-05-22", "tool_call": true, "cost": { "input": 3.0, "output": 15.0 } }
    }
  },
  "openai": {
    "id": "openai",
    "name": "OpenAI",
    "env": ["OPENAI_API_KEY"],
    "api": "https://api.openai.com/v1",
    "models": {
      "gpt-5": { "id": "gpt-5", "name": "GPT-5", "release_date": "2025-08-07", "tool_call": true, "cost": { "input": 1.25, "output": 10.0 } },
      "gpt-4.1": { "id": "gpt-4.1", "name": "GPT-4.1", "release_date": "2025-04-14", "tool_call": true, "cost": { "input": 2.0, "output": 8.0 } }
    }
  },
  "anthropic": {
    "id": "anthropic",
    "name": "Anthropic",
    "env": ["ANTHROPIC_API_KEY"],
    "api": "https://api.anthropic.com/v1",
    "models": {
      "claude-sonnet-4-20250514": { "id": "claude-sonnet-4-20250514", "name": "Claude Sonnet 4", "release_date": "2025-05-22", "tool_call": true, "cost": { "input": 3.0, "output": 15.0 } }
    }
  },
  "moonshot": {
    "id": "moonshot",
    "name": "Moonshot AI",
    "env": ["MOONSHOT_API_KEY"],
    "api": "https://api.moonshot.ai/v1",
    "models": {
      "kimi-k2-0905-preview": { "id": "kimi-k2-0905-preview", "name": "Kimi K2", "release_date": "2025-09-05", "tool_call": true, "cost": { "input": 0.6, "output": 2.5 } }
    }
  },
  "google": {
    "id": "google",
    "name": "Google",
    "env": ["GEMINI_API_KEY", "GOOGLE_API_KEY"],
    "api": "https://generativelanguage.googleapis.com/v1beta/openai",
    "models": {
      "gemini-2.5-pro": { "id": "gemini-2.5-pro", "name": "Gemini 2.5 Pro", "release_date": "2025-06-17", "tool_call": true, "cost": { "input": 1.25, "output": 10.0 } }
    }
  }
}"#;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Price {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub release_date: String,
    #[serde(default)]
    pub tool_call: bool,
    pub cost: Option<Price>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProviderEntry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub env: Vec<String>,
    pub api: Option<String>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelEntry>,
}

impl ProviderEntry {
    #[must_use]
    pub fn base_url(&self) -> Option<String> {
        self.api.clone().or_else(|| {
            KNOWN_BASES
                .iter()
                .find(|(id, _)| *id == self.id)
                .map(|(_, base)| (*base).to_owned())
        })
    }
}

pub struct Catalog {
    pub providers: BTreeMap<String, ProviderEntry>,
    pub fetched: SystemTime,
}

impl Catalog {
    /// Reads the model catalogue from its cache, fetching a fresh copy when the cache is a day old or missing.
    /// Falls back to the built-in default catalogue when the remote endpoint is unreachable and no cache exists.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Catalog`] when neither a valid cache nor the built-in catalogue can be parsed.
    pub fn load(cache: &Path) -> Result<Self, ProviderError> {
        let stale = modified(cache).is_none_or(|at| age(at) > REFRESH_AFTER);
        if stale
            && refresh(cache).is_err()
            && modified(cache).is_none()
        {
            if std::env::var(CATALOG_VARIABLE).is_ok_and(|v| !v.trim().is_empty()) {
                return refresh(cache).and_then(|()| Self::read_file(cache));
            }
            let providers = serde_json::from_str(FALLBACK_CATALOG_JSON)
                .map_err(|error| ProviderError::Catalog(error.to_string()))?;
            return Ok(Self {
                providers,
                fetched: SystemTime::UNIX_EPOCH,
            });
        }
        Self::read_file(cache)
    }

    fn read_file(cache: &Path) -> Result<Self, ProviderError> {
        let fetched = modified(cache).unwrap_or(SystemTime::UNIX_EPOCH);
        let text = std::fs::read_to_string(cache)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        let providers = serde_json::from_str(&text)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        Ok(Self { providers, fetched })
    }

    /// Finds a model by its `provider/model` name.
    ///
    /// # Errors
    ///
    /// [`ProviderError::UnknownModel`] when the catalogue has no such provider or model.
    pub fn model(&self, name: &str) -> Result<(&ProviderEntry, &ModelEntry), ProviderError> {
        let (provider, model) = name
            .split_once('/')
            .ok_or_else(|| ProviderError::UnknownModel(name.to_owned()))?;
        let entry = self
            .providers
            .get(provider)
            .ok_or_else(|| ProviderError::UnknownModel(name.to_owned()))?;
        let model = entry
            .models
            .get(model)
            .ok_or_else(|| ProviderError::UnknownModel(name.to_owned()))?;
        Ok((entry, model))
    }

    #[must_use]
    pub fn cache_path(home: &Path) -> PathBuf {
        home.join("catalog").join("models.json")
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

fn age(at: SystemTime) -> Duration {
    SystemTime::now().duration_since(at).unwrap_or_default()
}

fn refresh(cache: &Path) -> Result<(), ProviderError> {
    let url = std::env::var(CATALOG_VARIABLE).unwrap_or_else(|_| CATALOG_URL.to_owned());
    let text = ureq::get(&url)
        .timeout(Duration::from_mins(1))
        .call()
        .map_err(|error| ProviderError::Catalog(error.to_string()))?
        .into_string()
        .map_err(|error| ProviderError::Catalog(error.to_string()))?;
    serde_json::from_str::<BTreeMap<String, ProviderEntry>>(&text)
        .map_err(|error| ProviderError::Catalog(error.to_string()))?;
    let parent = cache
        .parent()
        .ok_or_else(|| ProviderError::Catalog("no cache folder".to_owned()))?;
    std::fs::create_dir_all(parent).map_err(|error| ProviderError::Catalog(error.to_string()))?;
    let staged = cache.with_extension("json.tmp");
    std::fs::write(&staged, text).map_err(|error| ProviderError::Catalog(error.to_string()))?;
    #[cfg(windows)]
    if cache.exists() {
        let _ = std::fs::remove_file(cache);
    }
    std::fs::rename(&staged, cache).map_err(|error| ProviderError::Catalog(error.to_string()))
}
