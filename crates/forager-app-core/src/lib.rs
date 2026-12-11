//! Shared Rust application core for Forager CLI, TUI, MCP, and Electron Desktop.

pub mod cli_path;
pub mod ipc_client;
pub mod ipc_server;
pub mod kernel_pool;
pub mod release_verify;

use std::path::PathBuf;
use std::process::{Command, Stdio};

use forager_core::supervisor;
use serde::{Deserialize, Serialize};

/// Wire protocol version for the `app.sock` IPC bridge.
pub const PROTOCOL_VERSION: u32 = 2;

/// Workspace version embedded into CLI, daemon, supervisor, and Desktop handshakes.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Person-local channel marker required for person-only actions.
pub const PERSON_LOCAL_CHANNEL: &str = "person_local";

/// Canonical `app.sock` endpoint path under the active Forager home.
#[must_use]
pub fn app_socket_path() -> PathBuf {
    supervisor::home().join("sock").join("app.sock")
}

/// The three top-level agent workspaces in Forager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentSpace {
    Lead,
    Signals,
    Views,
}

impl AgentSpace {
    /// Stable lowercase identifier.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Signals => "signals",
            Self::Views => "views",
        }
    }

    /// Display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lead => "Lead",
            Self::Signals => "Signals",
            Self::Views => "Views",
        }
    }

    /// Stable numeric index for TUI focus/tab tracking.
    #[must_use]
    pub const fn index(self) -> u8 {
        match self {
            Self::Lead => 0,
            Self::Signals => 1,
            Self::Views => 2,
        }
    }

    /// Next agent workspace in cyclic order.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Lead => Self::Signals,
            Self::Signals => Self::Views,
            Self::Views => Self::Lead,
        }
    }

    /// Previous agent workspace in cyclic order.
    #[must_use]
    pub const fn previous(self) -> Self {
        match self {
            Self::Lead => Self::Views,
            Self::Signals => Self::Lead,
            Self::Views => Self::Signals,
        }
    }
}

/// All 20 structured panels shared by TUI and Desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelId {
    Help,
    Playbook,
    Threads,
    Budget,
    Settings,
    Models,
    Connect,
    Agents,
    Earnings,
    Why,
    Rules,
    Supervisor,
    Export,
    Experiments,
    Algorithms,
    Pipelines,
    Change,
    Campaign,
    Progress,
    ThreadInspect,
}

impl PanelId {
    /// Stable numeric panel index shared by TUI and Desktop.
    #[must_use]
    pub const fn index(self) -> u8 {
        match self {
            Self::Help => 10,
            Self::Playbook => 11,
            Self::Threads => 12,
            Self::Budget => 13,
            Self::Settings => 14,
            Self::Models => 15,
            Self::Connect => 16,
            Self::Agents => 17,
            Self::Earnings => 18,
            Self::Why => 19,
            Self::Rules => 20,
            Self::Supervisor => 21,
            Self::Export => 22,
            Self::Experiments => 23,
            Self::Algorithms => 24,
            Self::Pipelines => 25,
            Self::Change => 26,
            Self::Campaign => 27,
            Self::Progress => 28,
            Self::ThreadInspect => 29,
        }
    }

    /// Concise panel header title shared by TUI and Desktop.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Playbook => "/playbook",
            Self::Threads => "search threads",
            Self::Budget => "budget",
            Self::Settings => "settings",
            Self::Models => "models",
            Self::Connect => "connect",
            Self::Agents => "agents",
            Self::Earnings => "earnings",
            Self::Why => "why",
            Self::Rules => "your rules",
            Self::Supervisor => "supervisor",
            Self::Export => "export the wallet key",
            Self::Experiments => "experiments",
            Self::Algorithms => "search algorithms",
            Self::Pipelines => "views pipelines",
            Self::Change => "playbook change",
            Self::Campaign => "research campaign",
            Self::Progress => "progress",
            Self::ThreadInspect => "inspect thread",
        }
    }

    /// Context subtitle line shown in structured panels.
    #[must_use]
    pub const fn place(self) -> &'static str {
        match self {
            Self::Playbook => "~/.forager/playbook",
            Self::Budget => "spend resets when the budget day starts",
            Self::Settings => "a person only · not an MCP tool",
            Self::Earnings => "the central ledger, through the library",
            Self::Why => "every reason comes from the library's reason catalogue",
            Self::Rules => "your files: only you edit them",
            Self::Supervisor => "the agent cannot change this screen",
            Self::Export => "person-only action",
            Self::Experiments => "judged by the supervisor",
            Self::Algorithms => "templates can be forked, never edited or retired",
            Self::Progress => "a score, never money",
            Self::ThreadInspect => "one thread's settings, funnel and experiments",
            Self::Help
            | Self::Threads
            | Self::Models
            | Self::Connect
            | Self::Agents
            | Self::Pipelines
            | Self::Change
            | Self::Campaign => "",
        }
    }

    /// Resolves a direct panel slash command to its canonical [`PanelId`].
    #[must_use]
    pub fn from_slash(command: &str) -> Option<Self> {
        match command {
            "/help" => Some(Self::Help),
            "/playbook" => Some(Self::Playbook),
            "/threads" => Some(Self::Threads),
            "/budget" => Some(Self::Budget),
            "/settings" => Some(Self::Settings),
            "/models" => Some(Self::Models),
            "/connect" | "/login" => Some(Self::Connect),
            "/agents" | "/miners" => Some(Self::Agents),
            "/earnings" => Some(Self::Earnings),
            "/rules" => Some(Self::Rules),
            "/wallet export" => Some(Self::Export),
            "/experiments" => Some(Self::Experiments),
            "/algorithms" => Some(Self::Algorithms),
            "/pipelines" => Some(Self::Pipelines),
            "/campaign" => Some(Self::Campaign),
            "/progress" => Some(Self::Progress),
            _ => None,
        }
    }
}

/// Canonical parsed slash-command route shared across TUI and Desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlashRoute<'a> {
    Leave,
    Dashboard,
    PlaybookDiff { args: Vec<&'a str> },
    Campaign { rest: &'a str },
    Why { query: &'a str },
    ThreadInspect { id: &'a str },
    HelpTopic { topic: &'a str },
    OpenPanel(PanelId),
    Unhandled,
}

/// Parses one cockpit slash command into its canonical [`SlashRoute`].
#[must_use]
pub fn route_slash(text: &str) -> SlashRoute<'_> {
    if text == "/exit" || text == "/quit" {
        return SlashRoute::Leave;
    }
    if text == "/dashboard" {
        return SlashRoute::Dashboard;
    }
    if text == "/playbook diff" {
        return SlashRoute::PlaybookDiff { args: Vec::new() };
    }
    if let Some(rest) = text.strip_prefix("/playbook diff ") {
        return SlashRoute::PlaybookDiff {
            args: rest.split_whitespace().collect(),
        };
    }
    if let Some(rest) = text.strip_prefix("/campaign ") {
        return SlashRoute::Campaign { rest: rest.trim() };
    }
    if let Some(asked) = text.strip_prefix("/why") {
        return SlashRoute::Why { query: asked.trim() };
    }
    if let Some(tid) = text.strip_prefix("/threads inspect ") {
        return SlashRoute::ThreadInspect { id: tid.trim() };
    }
    if let Some(topic) = text.strip_prefix("/help ") {
        return SlashRoute::HelpTopic {
            topic: topic.trim(),
        };
    }
    if let Some(panel) = PanelId::from_slash(text) {
        return SlashRoute::OpenPanel(panel);
    }
    SlashRoute::Unhandled
}

/// Filters the canonical 26 Command Palette items by case-insensitive substring match.
#[must_use]
pub fn filter_palette(query: &str) -> Vec<&'static PaletteItem> {
    let wanted = query.to_lowercase();
    PALETTE_ITEMS
        .iter()
        .filter(|entry| {
            [entry.group, entry.label, entry.hint]
                .iter()
                .any(|said| said.to_lowercase().contains(&wanted))
        })
        .collect()
}

/// Metadata describing one structured cockpit panel.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct PanelSpec {
    pub id: PanelId,
    pub slug: &'static str,
    pub title: &'static str,
    pub slash: &'static str,
    pub person_only: bool,
}

/// All 20 structured panel specifications in canonical order.
pub const PANELS: [PanelSpec; 20] = [
    PanelSpec { id: PanelId::Help, slug: "help", title: "Help & keys", slash: "/help", person_only: false },
    PanelSpec { id: PanelId::Playbook, slug: "playbook", title: "Playbook", slash: "/playbook", person_only: false },
    PanelSpec { id: PanelId::Threads, slug: "threads", title: "Search threads", slash: "/threads", person_only: false },
    PanelSpec { id: PanelId::Budget, slug: "budget", title: "Budget", slash: "/budget", person_only: true },
    PanelSpec { id: PanelId::Settings, slug: "settings", title: "Settings", slash: "/settings", person_only: true },
    PanelSpec { id: PanelId::Models, slug: "models", title: "Models", slash: "/models", person_only: false },
    PanelSpec { id: PanelId::Connect, slug: "connect", title: "Connect provider", slash: "/connect", person_only: true },
    PanelSpec { id: PanelId::Agents, slug: "agents", title: "Agents tree", slash: "/agents", person_only: false },
    PanelSpec { id: PanelId::Earnings, slug: "earnings", title: "Earnings", slash: "/earnings", person_only: false },
    PanelSpec { id: PanelId::Why, slug: "why", title: "Why not accepted", slash: "/why", person_only: false },
    PanelSpec { id: PanelId::Rules, slug: "rules", title: "Rules & skills", slash: "/rules", person_only: true },
    PanelSpec { id: PanelId::Supervisor, slug: "supervisor", title: "Supervisor", slash: "/supervisor", person_only: true },
    PanelSpec { id: PanelId::Export, slug: "export", title: "Export wallet key", slash: "/wallet export", person_only: true },
    PanelSpec { id: PanelId::Experiments, slug: "experiments", title: "Experiments", slash: "/experiments", person_only: false },
    PanelSpec { id: PanelId::Algorithms, slug: "algorithms", title: "Search algorithms", slash: "/algorithms", person_only: false },
    PanelSpec { id: PanelId::Pipelines, slug: "pipelines", title: "Views pipelines", slash: "/pipelines", person_only: false },
    PanelSpec { id: PanelId::Change, slug: "change", title: "Playbook diff", slash: "/playbook diff", person_only: false },
    PanelSpec { id: PanelId::Campaign, slug: "campaign", title: "Research campaigns", slash: "/campaign", person_only: false },
    PanelSpec { id: PanelId::Progress, slug: "progress", title: "Signals progress", slash: "/progress", person_only: false },
    PanelSpec { id: PanelId::ThreadInspect, slug: "thread_inspect", title: "Thread inspect", slash: "/threads inspect", person_only: false },
];

/// Action executed by one Command Palette entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaletteAct {
    Go { agent: AgentSpace },
    Open { panel: PanelId },
    Type { prefix: &'static str },
    Slash { command: &'static str },
    Leave,
}

/// One Command Palette entry shared across TUI and Electron Desktop.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct PaletteItem {
    pub group: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub action: PaletteAct,
}

const fn item(
    group: &'static str,
    label: &'static str,
    hint: &'static str,
    action: PaletteAct,
) -> PaletteItem {
    PaletteItem {
        group,
        label,
        hint,
        action,
    }
}

/// All 26 canonical Command Palette entries.
pub const PALETTE_ITEMS: [PaletteItem; 26] = [
    item("Agents", "Go to Lead", "tab", PaletteAct::Go { agent: AgentSpace::Lead }),
    item("Agents", "Go to Signals", "", PaletteAct::Go { agent: AgentSpace::Signals }),
    item("Agents", "Go to Views", "", PaletteAct::Go { agent: AgentSpace::Views }),
    item("Agents", "Agents tree", "ctrl+x l", PaletteAct::Open { panel: PanelId::Agents }),
    item("Threads", "Show search threads", "/threads", PaletteAct::Open { panel: PanelId::Threads }),
    item("Threads", "Inspect one thread…", "/threads inspect <id>", PaletteAct::Type { prefix: "/threads inspect " }),
    item("Algorithms", "Show search algorithms", "/algorithms", PaletteAct::Open { panel: PanelId::Algorithms }),
    item("Pipelines", "Show the views pipelines", "/pipelines", PaletteAct::Open { panel: PanelId::Pipelines }),
    item("Experiments", "Show experiments", "/experiments", PaletteAct::Open { panel: PanelId::Experiments }),
    item("Experiments", "Research campaigns", "/campaign", PaletteAct::Open { panel: PanelId::Campaign }),
    item("Earnings", "Show earnings", "/earnings", PaletteAct::Open { panel: PanelId::Earnings }),
    item("Progress", "Signals progress", "/progress", PaletteAct::Open { panel: PanelId::Progress }),
    item("Progress", "Views progress", "", PaletteAct::Go { agent: AgentSpace::Views }),
    item("Playbook", "Show both playbooks", "/playbook", PaletteAct::Open { panel: PanelId::Playbook }),
    item("Playbook", "Latest Signals change, in full", "/playbook diff", PaletteAct::Slash { command: "/playbook diff" }),
    item("Models", "Models per agent", "/models", PaletteAct::Open { panel: PanelId::Models }),
    item("Models", "Connect a provider", "/connect", PaletteAct::Open { panel: PanelId::Connect }),
    item("Wallet", "Open your dashboard", "/dashboard", PaletteAct::Slash { command: "/dashboard" }),
    item("Wallet", "Export the wallet key", "/wallet export", PaletteAct::Open { panel: PanelId::Export }),
    item("Settings", "Settings", "/settings", PaletteAct::Open { panel: PanelId::Settings }),
    item("Settings", "Budget", "/budget", PaletteAct::Open { panel: PanelId::Budget }),
    item("Rules", "Your rules and skills", "/rules", PaletteAct::Open { panel: PanelId::Rules }),
    item("Help", "Help and keys", "/help", PaletteAct::Open { panel: PanelId::Help }),
    item("Help", "Why was a submission not accepted?", "/why <id>", PaletteAct::Type { prefix: "/why " }),
    item("Supervisor", "Open the supervisor", "ctrl+\\", PaletteAct::Open { panel: PanelId::Supervisor }),
    item("Exit", "Close the interface", "/exit", PaletteAct::Leave),
];

/// Returns `true` when `tool_name` requires a verified person-local channel.
#[must_use]
pub fn is_person_only_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "terms.accept"
            | "first_run.register"
            | "first_run.download"
            | "first_run.migrate_settings"
            | "wallet.export"
            | "settings.set"
            | "settings.defaults"
            | "budget.set"
            | "supervisor.decide"
            | "rules.write"
            | "rules.delete"
            | "python"
            | "miners.start"
            | "miners.stop"
            | "forager.start"
            | "forager.stop"
            | "playbook.rollback"
            | "playbook.import"
            | "playbook.export"
            | "doctor.run"
            | "heartbeat.update"
            | "effort.cycle"
            | "agents.export"
            | "autonomous.update"
            | "goal.update"
            | "schedule.add"
            | "schedule.remove"
            | "reflect.request"
            | "lead.ask"
            | "app.open_url"
            | "app.wake_lead"
            | "app.providers.connect_key"
            | "app.providers.connect_plan"
            | "app.cli_path.install"
    )
}

/// Validates whether `url` is safe to open externally (only `https://` or loopback `http://`).
#[must_use]
pub fn is_allowed_external_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || trimmed.len() > 2048
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        return rest.starts_with("127.0.0.1:")
            || rest.starts_with("127.0.0.1/")
            || rest == "127.0.0.1"
            || rest.starts_with("localhost:")
            || rest.starts_with("localhost/")
            || rest == "localhost";
    }
    false
}

/// Opens a validated external URL in the user's default OS browser across macOS, Linux, and Windows.
///
/// # Errors
///
/// Returns an error string when the URL fails scheme validation or the OS launcher cannot spawn.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_allowed_external_url(url) {
        return Err(format!("refused unsafe external URL: {url}"));
    }
    let trimmed = url.trim();
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(trimmed);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", trimmed]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(trimmed);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("could not open browser URL: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cockpit_counts_match_contract() {
        assert_eq!(PANELS.len(), 20);
        assert_eq!(PALETTE_ITEMS.len(), 26);
    }

    #[test]
    fn external_url_allowlist_blocks_dangerous_schemes() {
        assert!(is_allowed_external_url("https://openforage.ai/terms"));
        assert!(is_allowed_external_url("http://127.0.0.1:8765/"));
        assert!(is_allowed_external_url("http://localhost:8765/dashboard"));
        assert!(!is_allowed_external_url("http://example.com/phish"));
        assert!(!is_allowed_external_url("javascript:alert(1)"));
        assert!(!is_allowed_external_url("file:///etc/passwd"));
        assert!(!is_allowed_external_url("https://openforage.ai/terms && id"));
    }

    #[test]
    fn person_only_tools_are_classified() {
        assert!(is_person_only_tool("wallet.export"));
        assert!(is_person_only_tool("terms.accept"));
        assert!(is_person_only_tool("budget.set"));
        assert!(is_person_only_tool("settings.set"));
        assert!(is_person_only_tool("forager.start"));
        assert!(is_person_only_tool("playbook.rollback"));
        assert!(is_person_only_tool("doctor.run"));
        assert!(!is_person_only_tool("lead.view"));
        assert!(!is_person_only_tool("status"));
    }
}
