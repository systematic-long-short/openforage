use std::collections::HashMap;
use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

#[derive(Clone)]
pub(crate) struct KeyMap {
    bindings: HashMap<String, String>,
}

impl KeyMap {
    pub(crate) fn load() -> Self {
        let mut bindings = HashMap::new();
        let path = keys_file();
        if let Ok(text) = std::fs::read_to_string(&path) {
            for raw in text.lines() {
                let line = raw.split('#').next().unwrap_or("").trim();
                let Some((left, right)) = line.split_once('=') else {
                    continue;
                };
                let key = left.trim().to_ascii_lowercase();
                let val = right
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .to_ascii_lowercase();
                if !key.is_empty() && !val.is_empty() {
                    bindings.insert(key, val);
                }
            }
        }
        Self { bindings }
    }

    pub(crate) fn matches(&self, action: &str, default: &str, code: KeyCode, mods: KeyModifiers) -> bool {
        let spec = self
            .bindings
            .get(action)
            .map_or(default, String::as_str);
        match_spec(spec, code, mods)
    }

    pub(crate) fn leader_char(&self, action: &str, default: char) -> char {
        self.bindings
            .get(action)
            .and_then(|val| val.chars().next())
            .unwrap_or(default)
    }
}

fn keys_file() -> PathBuf {
    forager_core::supervisor::home().join("keys.toml")
}

fn match_spec(spec: &str, code: KeyCode, mods: KeyModifiers) -> bool {
    let want_ctrl = spec.starts_with("ctrl+");
    let key_part = spec.strip_prefix("ctrl+").unwrap_or(spec);
    let has_ctrl = mods.contains(KeyModifiers::CONTROL);
    if want_ctrl != has_ctrl {
        return false;
    }
    match key_part {
        "tab" => matches!(code, KeyCode::Tab),
        "shift+tab" | "backtab" => matches!(code, KeyCode::BackTab),
        "esc" => matches!(code, KeyCode::Esc),
        "\\" => matches!(code, KeyCode::Char('\\' | '4')),
        other => other
            .chars()
            .next()
            .filter(|_| other.chars().count() == 1)
            .is_some_and(|ch| code == KeyCode::Char(ch)),
    }
}
