use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::ProviderError;

pub const CATALOG_URL: &str = "https://openforage.ai/agent/models.json";
const CATALOG_VARIABLE: &str = "FORAGER_CATALOG_URL";
const REFRESH_AFTER: Duration = Duration::from_hours(24);
static REFRESH_LOCK: Mutex<()> = Mutex::new(());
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
    pub transport: Option<String>,
    #[serde(default)]
    pub models: BTreeMap<String, ModelEntry>,
}

impl ProviderEntry {
    #[must_use]
    pub fn is_cli_plan(&self) -> bool {
        self.transport.as_deref() == Some("cli_plan")
            || crate::cli_plan::CliVendor::from_provider_id(&self.id).is_some()
    }

    #[must_use]
    pub fn cli_vendor(&self) -> Option<crate::cli_plan::CliVendor> {
        crate::cli_plan::CliVendor::from_provider_id(&self.id)
    }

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
        if ensure_cache_or_fallback(cache)? {
            return Self::fallback();
        }
        Self::read_file(cache)
    }

    /// Reads only providers that have a configured key/env or are explicitly requested,
    /// streaming past unconnected providers' model maps without allocating them in memory.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Catalog`] when neither a valid cache nor the built-in catalogue can be parsed.
    pub fn load_for_home(
        cache: &Path,
        home: &Path,
        extra_providers: &[&str],
    ) -> Result<Self, ProviderError> {
        if ensure_cache_or_fallback(cache)? {
            return Self::fallback();
        }
        Self::read_file_filtered(cache, home, extra_providers)
    }

    fn fallback() -> Result<Self, ProviderError> {
        let mut providers: BTreeMap<String, ProviderEntry> =
            serde_json::from_str(FALLBACK_CATALOG_JSON)
                .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        for (id, entry) in crate::cli_plan::builtin_cli_providers() {
            providers.entry(id).or_insert(entry);
        }
        Ok(Self {
            providers,
            fetched: SystemTime::UNIX_EPOCH,
        })
    }

    fn open_regular_file(cache: &Path) -> Result<File, ProviderError> {
        let link_meta = std::fs::symlink_metadata(cache)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        if !link_meta.file_type().is_file() {
            return Err(ProviderError::Catalog(format!(
                "catalog path {} is not a regular file",
                cache.display()
            )));
        }
        let file = File::open(cache).map_err(|error| ProviderError::Catalog(error.to_string()))?;
        let open_meta = file
            .metadata()
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        if !open_meta.is_file() {
            return Err(ProviderError::Catalog(format!(
                "catalog path {} is not a regular file",
                cache.display()
            )));
        }
        Ok(file)
    }

    fn read_file(cache: &Path) -> Result<Self, ProviderError> {
        let fetched = modified(cache).unwrap_or(SystemTime::UNIX_EPOCH);
        let file = Self::open_regular_file(cache)?;
        let mut providers: BTreeMap<String, ProviderEntry> =
            serde_json::from_reader(BufReader::new(file))
                .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        for (id, entry) in crate::cli_plan::builtin_cli_providers() {
            providers.entry(id).or_insert(entry);
        }
        Ok(Self { providers, fetched })
    }

    fn read_file_filtered(
        cache: &Path,
        home: &Path,
        extra_providers: &[&str],
    ) -> Result<Self, ProviderError> {
        let fetched = modified(cache).unwrap_or(SystemTime::UNIX_EPOCH);
        let file = Self::open_regular_file(cache)?;
        let mut de = serde_json::Deserializer::from_reader(BufReader::new(file));
        let mut providers = FilteredCatalogSeed {
            home,
            extra_providers,
        }
        .deserialize(&mut de)
        .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        for (id, entry) in crate::cli_plan::builtin_cli_providers() {
            providers.entry(id).or_insert(entry);
        }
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

fn ensure_cache_or_fallback(cache: &Path) -> Result<bool, ProviderError> {
    let stale = modified(cache).is_none_or(|at| age(at) > REFRESH_AFTER);
    if !stale {
        return Ok(false);
    }
    let _guard = REFRESH_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let still_stale = modified(cache).is_none_or(|at| age(at) > REFRESH_AFTER);
    if still_stale && refresh(cache).is_err() && modified(cache).is_none() {
        if std::env::var(CATALOG_VARIABLE).is_ok_and(|v| !v.trim().is_empty()) {
            refresh(cache)?;
            return Ok(false);
        }
        return Ok(true);
    }
    Ok(false)
}

fn provider_should_keep(id: &str, env: &[String], home: &Path, extra_providers: &[&str]) -> bool {
    if extra_providers.contains(&id) {
        return true;
    }
    if !id.is_empty() && home.join("auth").join(format!("{id}.key")).is_file() {
        return true;
    }
    env.iter()
        .filter(|name| name.ends_with("_KEY") || name.ends_with("_TOKEN"))
        .any(|name| {
            std::env::var(name.as_str())
                .ok()
                .is_some_and(|value| !value.trim().is_empty())
        })
}

struct FilteredCatalogSeed<'a> {
    home: &'a Path,
    extra_providers: &'a [&'a str],
}

impl<'de> DeserializeSeed<'de> for FilteredCatalogSeed<'_> {
    type Value = BTreeMap<String, ProviderEntry>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct CatalogVisitor<'a> {
            home: &'a Path,
            extra_providers: &'a [&'a str],
        }
        impl<'de> Visitor<'de> for CatalogVisitor<'_> {
            type Value = BTreeMap<String, ProviderEntry>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a provider catalogue object")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut access: M) -> Result<Self::Value, M::Error> {
                let mut out = BTreeMap::new();
                while let Some(key) = access.next_key::<String>()? {
                    let seed = FilteredProviderSeed {
                        fallback_id: &key,
                        home: self.home,
                        extra_providers: self.extra_providers,
                    };
                    if let Some(entry) = access.next_value_seed(seed)? {
                        out.insert(key, entry);
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(CatalogVisitor {
            home: self.home,
            extra_providers: self.extra_providers,
        })
    }
}

struct FilteredProviderSeed<'a> {
    fallback_id: &'a str,
    home: &'a Path,
    extra_providers: &'a [&'a str],
}

impl<'de> DeserializeSeed<'de> for FilteredProviderSeed<'_> {
    type Value = Option<ProviderEntry>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        struct ProviderVisitor<'a> {
            fallback_id: &'a str,
            home: &'a Path,
            extra_providers: &'a [&'a str],
        }
        impl<'de> Visitor<'de> for ProviderVisitor<'_> {
            type Value = Option<ProviderEntry>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a provider entry object")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut access: M) -> Result<Self::Value, M::Error> {
                let mut id: Option<String> = None;
                let mut name = String::new();
                let mut env: Vec<String> = Vec::new();
                let mut saw_env = false;
                let mut api: Option<String> = None;
                let mut transport: Option<String> = None;
                let mut models: BTreeMap<String, ModelEntry> = BTreeMap::new();

                while let Some(field) = access.next_key::<String>()? {
                    match field.as_str() {
                        "id" => id = Some(access.next_value()?),
                        "name" => name = access.next_value()?,
                        "env" => {
                            env = access.next_value()?;
                            saw_env = true;
                        }
                        "api" => api = access.next_value()?,
                        "transport" => transport = access.next_value()?,
                        "models" => {
                            let effective_id = id.as_deref().unwrap_or(self.fallback_id);
                            if !saw_env
                                || provider_should_keep(
                                    effective_id,
                                    &env,
                                    self.home,
                                    self.extra_providers,
                                )
                            {
                                models = access.next_value()?;
                            } else {
                                let _ = access.next_value::<IgnoredAny>()?;
                            }
                        }
                        _ => {
                            let _ = access.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                let final_id = id.unwrap_or_else(|| self.fallback_id.to_owned());
                if !provider_should_keep(&final_id, &env, self.home, self.extra_providers) {
                    return Ok(None);
                }
                Ok(Some(ProviderEntry {
                    id: final_id,
                    name,
                    env,
                    api,
                    transport,
                    models,
                }))
            }
        }
        deserializer.deserialize_map(ProviderVisitor {
            fallback_id: self.fallback_id,
            home: self.home,
            extra_providers: self.extra_providers,
        })
    }
}

struct ValidateCatalogMap;

impl<'de> Deserialize<'de> for ValidateCatalogMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MapCheck;
        impl<'de> Visitor<'de> for MapCheck {
            type Value = ValidateCatalogMap;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object mapping provider ids to entries")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut access: M) -> Result<Self::Value, M::Error> {
                while let Some((_k, _v)) = access.next_entry::<String, IgnoredAny>()? {}
                Ok(ValidateCatalogMap)
            }
        }
        deserializer.deserialize_map(MapCheck)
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
    let mut reader = ureq::get(&url)
        .timeout(Duration::from_mins(1))
        .call()
        .map_err(|error| ProviderError::Catalog(error.to_string()))?
        .into_reader();
    let parent = cache
        .parent()
        .ok_or_else(|| ProviderError::Catalog("no cache folder".to_owned()))?;
    std::fs::create_dir_all(parent).map_err(|error| ProviderError::Catalog(error.to_string()))?;
    let staged = cache.with_extension("json.tmp");
    {
        let file = File::create(&staged)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        let mut writer = BufWriter::new(file);
        std::io::copy(&mut reader, &mut writer)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
        std::io::Write::flush(&mut writer)
            .map_err(|error| ProviderError::Catalog(error.to_string()))?;
    }
    let check_file = File::open(&staged)
        .map_err(|error| ProviderError::Catalog(error.to_string()))?;
    if let Err(error) = serde_json::from_reader::<_, ValidateCatalogMap>(BufReader::new(check_file)) {
        let _ = std::fs::remove_file(&staged);
        return Err(ProviderError::Catalog(error.to_string()));
    }
    #[cfg(windows)]
    if cache.exists() {
        let _ = std::fs::remove_file(cache);
    }
    std::fs::rename(&staged, cache).map_err(|error| ProviderError::Catalog(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_for_home_skips_unconnected_providers_and_keeps_connected() {
        let root = std::env::temp_dir().join(format!("forager-cat-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = Catalog::cache_path(&root);
        let parent = cache.parent().unwrap_or(&root);
        let _ = std::fs::create_dir_all(parent);
        let sample = r#"{
            "unused_one": {
                "id": "unused_one",
                "name": "Unused",
                "env": ["FORAGER_TEST_UNSET_NEVER_KEY"],
                "models": {
                    "m1": { "id": "m1", "name": "M1", "release_date": "2026-01-01", "tool_call": true, "cost": { "input": 1.0, "output": 2.0 } }
                }
            },
            "connected_one": {
                "id": "connected_one",
                "name": "Connected",
                "env": ["FORAGER_TEST_UNSET_CONN_KEY"],
                "api": "https://example.invalid/v1",
                "models": {
                    "m2": { "id": "m2", "name": "M2", "release_date": "2026-01-02", "tool_call": true, "cost": { "input": 1.0, "output": 2.0 } }
                }
            }
        }"#;
        let _ = std::fs::write(&cache, sample);
        let _ = crate::store_key(&root, "connected_one", "sk-test-123");

        let cat = Catalog::load_for_home(&cache, &root, &[]);
        assert!(cat.is_ok());
        if let Ok(cat) = cat {
            assert!(!cat.providers.contains_key("unused_one"));
            assert!(cat.providers.contains_key("connected_one"));
            assert!(cat.model("connected_one/m2").is_ok());
            assert!(cat.providers.contains_key("gemini-plan"));
        }

        let cat_extra = Catalog::load_for_home(&cache, &root, &["unused_one"]);
        assert!(cat_extra.is_ok());
        if let Ok(cat_extra) = cat_extra {
            assert!(cat_extra.model("unused_one/m1").is_ok());
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn streaming_parser_refuses_adversarial_inputs() {
        let base = std::env::temp_dir().join(format!("forager-cat-adv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);

        let cases: &[(&str, &[u8])] = &[
            ("empty.json", b""),
            ("null.json", b"null"),
            ("array.json", b"[]"),
            ("truncated.json", br#"{"google": {"id": "google""#),
            ("wrong_type_root.json", b"12345"),
            ("wrong_type_models.json", br#"{"connected_one":{"id":"connected_one","name":"C","env":[],"models":"not-a-map"}}"#),
            ("non_utf8.json", &[0xff, 0xfe, 0xfd, 0x80]),
        ];

        let home = base.join("home");
        let _ = std::fs::create_dir_all(&home);
        let _ = crate::store_key(&home, "connected_one", "sk-test-adv");

        for (name, bytes) in cases {
            let path = base.join(name);
            let _ = std::fs::write(&path, bytes);
            let loaded = Catalog::read_file_filtered(&path, &home, &["connected_one"]);
            assert!(
                loaded.is_err(),
                "expected Catalog::load_for_home to refuse adversarial case {name}"
            );
            let validated: Result<ValidateCatalogMap, _> = serde_json::from_slice(bytes);
            if *name != "wrong_type_models.json" {
                assert!(
                    validated.is_err(),
                    "expected ValidateCatalogMap to refuse {name}"
                );
            }
        }

        let absent = base.join("does-not-exist.json");
        assert!(Catalog::read_file(&absent).is_err());
        assert!(Catalog::read_file_filtered(&absent, &home, &[]).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let unreadable = base.join("unreadable.json");
            let _ = std::fs::write(&unreadable, b"{}");
            let _ = std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000));
            let res = Catalog::read_file(&unreadable);
            let res_f = Catalog::read_file_filtered(&unreadable, &home, &[]);
            if unsafe_euid_is_not_root() {
                assert!(res_f.is_err(), "expected unreadable 000 filtered catalog to be refused");
            }
            let _ = std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o600));
            if unsafe_euid_is_not_root() {
                assert!(res.is_err(), "expected unreadable 000 catalog file to be refused");
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    fn unsafe_euid_is_not_root() -> bool {
        std::env::var("USER").map_or(true, |u| u != "root")
    }
}
