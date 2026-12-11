use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use forager_core::fs_util::open_owner_only_append;
use serde::{Deserialize, Serialize};

fn default_billing_mode() -> String {
    "api_key".to_owned()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Entry {
    pub(crate) at_ms: i64,
    pub(crate) agent: String,
    pub(crate) model: String,
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) cost_usd: f64,
    #[serde(default = "default_billing_mode")]
    pub(crate) billing_mode: String,
    #[serde(default)]
    pub(crate) latency_ms: u64,
}

pub(crate) struct Ledger {
    file: File,
    entries: Vec<Entry>,
}

impl Ledger {
    pub(crate) fn open(path: &Path) -> std::io::Result<Self> {
        let file = open_owner_only_append(path, true)?;
        let mut entries = Vec::new();
        for line in BufReader::new(File::open(path)?).lines() {
            let line = line?;
            let entry = serde_json::from_str(&line).map_err(|error| {
                std::io::Error::other(format!(
                    "{}: a line cannot be read ({error})",
                    path.display()
                ))
            })?;
            entries.push(entry);
        }
        Ok(Self { file, entries })
    }

    pub(crate) fn record(&mut self, entry: Entry) -> std::io::Result<()> {
        let line = serde_json::to_string(&entry).map_err(std::io::Error::other)?;
        writeln!(self.file, "{line}")?;
        self.file.sync_data()?;
        self.entries.push(entry);
        Ok(())
    }

    pub(crate) fn spent_since(&self, since_ms: i64) -> BTreeMap<String, f64> {
        let mut spent = BTreeMap::new();
        for entry in self.entries.iter().filter(|entry| entry.at_ms >= since_ms) {
            *spent.entry(entry.agent.clone()).or_insert(0.0) += entry.cost_usd;
        }
        spent
    }
}
