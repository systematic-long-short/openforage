use std::path::{Path, PathBuf};

use serde::Deserialize;

const DEFAULT_OWNER_CAP_USD: f64 = 1000.0;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Settings {
    #[serde(default)]
    pub(crate) miners: Vec<String>,
    #[serde(default)]
    pub(crate) budget: BudgetSettings,
    #[serde(default)]
    pub(crate) models: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct BudgetSettings {
    pub(crate) owner_cap_usd: Option<f64>,
    pub(crate) day_starts_at: Option<String>,
    #[serde(default)]
    pub(crate) caps: std::collections::BTreeMap<String, f64>,
}

impl Settings {
    #[must_use]
    pub(crate) fn owner_cap(&self) -> f64 {
        self.budget.owner_cap_usd.unwrap_or(DEFAULT_OWNER_CAP_USD)
    }

    #[must_use]
    pub(crate) fn chosen_miners(&self) -> Vec<String> {
        if self.miners.is_empty() {
            return vec!["signals".to_owned()];
        }
        self.miners.clone()
    }
}

pub(crate) fn home() -> PathBuf {
    forager_core::supervisor::home()
}

/// Reads `settings.toml`; a missing file is the defaults.
///
/// # Errors
///
/// The reason the file exists but cannot be read or parsed.
pub(crate) fn read(home: &Path) -> Result<Settings, String> {
    let path = home.join("settings.toml");
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}
