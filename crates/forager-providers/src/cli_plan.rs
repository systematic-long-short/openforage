use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::{Completion, Message, ModelEntry, Price, ProviderEntry, ProviderError, Usage};

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_mins(5);

const STRIPPED_ENV_KEYS: [&str; 14] = [
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OPENROUTER_API_KEY",
    "OPENFORAGE_HOME",
    "FORAGER_HOME",
    "MOONSHOT_API_KEY",
    "FORAGER_SUPERVISOR_SOCKET",
    "FORAGER_SUPERVISOR_CHANNEL",
    "FORAGER_APP_SOCKET",
    "OPENFORAGE_WALLET_KEY",
    "OPENFORAGE_API_KEY",
    "OPENFORAGE_AUTH_TOKEN",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliVendor {
    Codex,
    Claude,
    Gemini,
}

impl CliVendor {
    #[must_use]
    pub const fn provider_id(self) -> &'static str {
        match self {
            Self::Codex => "chatgpt-plan",
            Self::Claude => "claude-plan",
            Self::Gemini => "gemini-plan",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Codex => "ChatGPT Plus/Pro (Codex CLI)",
            Self::Claude => "Claude Pro/Max/Team (Claude Code CLI)",
            Self::Gemini => "Google Gemini Plan (Gemini CLI)",
        }
    }

    #[must_use]
    pub const fn binary_name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
        }
    }

    #[must_use]
    pub const fn override_env(self) -> &'static str {
        match self {
            Self::Codex => "FORAGER_CODEX_BIN",
            Self::Claude => "FORAGER_CLAUDE_BIN",
            Self::Gemini => "FORAGER_GEMINI_BIN",
        }
    }

    #[must_use]
    pub const fn login_args(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["login"],
            Self::Claude => &["auth", "login"],
            Self::Gemini => &[],
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::Codex, Self::Claude, Self::Gemini]
    }

    #[must_use]
    pub fn from_provider_id(id: &str) -> Option<Self> {
        match id {
            "chatgpt-plan" | "codex" | "chatgpt" => Some(Self::Codex),
            "claude-plan" | "claude-code" => Some(Self::Claude),
            "gemini-plan" | "gemini-cli" => Some(Self::Gemini),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CliPlanStatus {
    pub id: String,
    pub name: String,
    pub how: String,
    pub binary: String,
    pub binary_path: Option<String>,
    pub alt_binary: Option<String>,
    pub installed: bool,
    pub logged_in: bool,
    pub ready: bool,
    pub status: String,
    pub login_command: Vec<String>,
    pub models: usize,
}

struct IsolatedDir {
    path: PathBuf,
}

impl IsolatedDir {
    fn create(tag: &str) -> Result<Self, ProviderError> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "forager-cli-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path)
            .map_err(|err| ProviderError::Unreachable(format!("isolated temp dir: {err}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
                .map_err(|err| ProviderError::Unreachable(format!("isolated temp dir chmod 0700: {err}")))?;
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for IsolatedDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[must_use]
pub fn builtin_cli_providers() -> BTreeMap<String, ProviderEntry> {
    let mut map = BTreeMap::new();
    map.insert(
        "chatgpt-plan".to_owned(),
        cli_entry(
            "chatgpt-plan",
            "ChatGPT Plus/Pro (Codex CLI)",
            &[
                ("default", "ChatGPT Plan Default (Codex CLI)", "2026-03-01"),
                ("gpt-5.3-codex", "GPT-5.3 Codex (ChatGPT Plan)", "2026-02-01"),
                ("gpt-5.2-codex", "GPT-5.2 Codex (ChatGPT Plan)", "2026-01-15"),
                ("gpt-5", "GPT-5 (ChatGPT Plan)", "2025-08-07"),
                ("o4-mini", "o4-mini (ChatGPT Plan)", "2025-04-16"),
            ],
        ),
    );
    map.insert(
        "claude-plan".to_owned(),
        cli_entry(
            "claude-plan",
            "Claude Pro/Max/Team (Claude Code CLI)",
            &[
                ("default", "Claude Plan Default (Claude Code CLI)", "2026-03-01"),
                ("claude-sonnet-4-6", "Claude Sonnet 4.6 (Claude Plan)", "2026-02-17"),
                ("claude-opus-4-6", "Claude Opus 4.6 (Claude Plan)", "2026-02-05"),
                ("claude-haiku-4-5", "Claude Haiku 4.5 (Claude Plan)", "2025-10-15"),
            ],
        ),
    );
    map.insert(
        "gemini-plan".to_owned(),
        cli_entry(
            "gemini-plan",
            "Google Gemini Plan (Gemini CLI)",
            &[
                ("default", "Gemini Plan Default (Gemini CLI)", "2026-03-01"),
                ("gemini-2.5-pro", "Gemini 2.5 Pro (Gemini Plan)", "2025-06-17"),
                ("gemini-2.5-flash", "Gemini 2.5 Flash (Gemini Plan)", "2025-06-17"),
            ],
        ),
    );
    map
}

fn cli_entry(id: &str, name: &str, models: &[(&str, &str, &str)]) -> ProviderEntry {
    let mut model_map = BTreeMap::new();
    for (mid, label, date) in models {
        model_map.insert(
            (*mid).to_owned(),
            ModelEntry {
                id: (*mid).to_owned(),
                name: (*label).to_owned(),
                release_date: (*date).to_owned(),
                tool_call: true,
                cost: Some(Price {
                    input: 0.0,
                    output: 0.0,
                }),
            },
        );
    }
    ProviderEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        env: Vec::new(),
        api: None,
        transport: Some("cli_plan".to_owned()),
        models: model_map,
    }
}

#[must_use]
pub fn resolve_binary(vendor: CliVendor) -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var(vendor.override_env())
        && !explicit.trim().is_empty()
    {
        let path = PathBuf::from(explicit.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    find_in_path(vendor.binary_name())
}

#[must_use]
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            format!("{name}.cmd"),
            format!("{name}.exe"),
            name.to_owned(),
        ]
    } else {
        vec![name.to_owned()]
    };
    for dir in std::env::split_paths(&path_var) {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

#[must_use]
pub fn probe_vendor(vendor: CliVendor) -> CliPlanStatus {
    let bin_path = resolve_binary(vendor);
    let alt_binary = if vendor == CliVendor::Gemini {
        find_in_path("agy").map(|p| p.display().to_string())
    } else {
        None
    };
    let mut login_command = vec![vendor.binary_name().to_owned()];
    login_command.extend(vendor.login_args().iter().map(|s| (*s).to_owned()));
    let model_count = builtin_cli_providers()
        .get(vendor.provider_id())
        .map_or(0, |p| p.models.len());

    let Some(path) = bin_path else {
        let note = if let Some(ref agy) = alt_binary {
            format!("gemini CLI not installed (agy found at {agy}); install @google/gemini-cli")
        } else {
            format!("{} CLI not installed", vendor.binary_name())
        };
        return CliPlanStatus {
            id: vendor.provider_id().to_owned(),
            name: vendor.display_name().to_owned(),
            how: "Subscription CLI".to_owned(),
            binary: vendor.binary_name().to_owned(),
            binary_path: None,
            alt_binary,
            installed: false,
            logged_in: false,
            ready: false,
            status: note,
            login_command,
            models: model_count,
        };
    };

    let (logged_in, detail) = probe_auth_via_cli(vendor, &path);
    CliPlanStatus {
        id: vendor.provider_id().to_owned(),
        name: vendor.display_name().to_owned(),
        how: "Subscription CLI".to_owned(),
        binary: vendor.binary_name().to_owned(),
        binary_path: Some(path.display().to_string()),
        alt_binary,
        installed: true,
        logged_in,
        ready: logged_in,
        status: detail,
        login_command,
        models: model_count,
    }
}

const PROBE_CACHE_TTL: Duration = Duration::from_mins(1);

type ProbeCacheEntry = (Instant, Vec<CliPlanStatus>);
type ProbeCache = Mutex<Option<ProbeCacheEntry>>;

fn probe_cache() -> &'static ProbeCache {
    static CACHE: OnceLock<ProbeCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_probe_cache() {
    if let Ok(mut guard) = probe_cache().lock() {
        *guard = None;
    }
}

#[must_use]
pub fn probe_all() -> Vec<CliPlanStatus> {
    if std::env::var_os("FORAGER_NO_PROBE_CACHE").is_none()
        && let Ok(guard) = probe_cache().lock()
        && let Some((ts, cached)) = guard.as_ref()
        && ts.elapsed() < PROBE_CACHE_TTL
    {
        return cached.clone();
    }
    let fresh: Vec<CliPlanStatus> = CliVendor::all().into_iter().map(probe_vendor).collect();
    if let Ok(mut guard) = probe_cache().lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn probe_auth_via_cli(vendor: CliVendor, bin: &Path) -> (bool, String) {
    match vendor {
        CliVendor::Codex => {
            let out = run_sanitized_probe(bin, &["login", "status"]);
            match out {
                Ok((code, stdout, stderr)) => {
                    let combined = format!("{stdout}\n{stderr}");
                    let lower = combined.to_ascii_lowercase();
                    let signed_in = code == 0
                        && (lower.contains("logged in") || lower.contains("authenticated"))
                        && !lower.contains("not logged in");
                    if signed_in {
                        let first = stdout
                            .lines()
                            .find(|l| !l.trim().is_empty())
                            .map_or("signed in via codex CLI", str::trim);
                        (true, first.to_owned())
                    } else {
                        (false, "not signed in — run `codex login`".to_owned())
                    }
                }
                Err(reason) => (false, format!("status check failed: {reason}")),
            }
        }
        CliVendor::Claude => {
            let out = run_sanitized_probe(bin, &["auth", "status"]);
            match out {
                Ok((_, stdout, _)) => {
                    if let Ok(val) = serde_json::from_str::<Value>(stdout.trim())
                        && val["loggedIn"].as_bool() == Some(true)
                    {
                        let method = val["authMethod"].as_str().unwrap_or("subscription");
                        return (true, format!("signed in via claude CLI ({method})"));
                    }
                    (false, "not signed in — run `claude auth login`".to_owned())
                }
                Err(reason) => (false, format!("status check failed: {reason}")),
            }
        }
        CliVendor::Gemini => {
            let out = run_sanitized_probe(bin, &["--version"]);
            match out {
                Ok((0, stdout, _)) => {
                    let ver = stdout.trim();
                    let auth_probe = run_sanitized_probe(bin, &["--list-models"]);
                    match auth_probe {
                        Ok((0, models_out, _)) if !models_out.trim().is_empty() => (
                            true,
                            format!("signed in via gemini CLI ({ver})"),
                        ),
                        _ => (
                            false,
                            format!("gemini CLI {ver} installed — run `gemini` to sign in"),
                        ),
                    }
                }
                Ok((_, _, stderr)) => (
                    false,
                    format!("gemini CLI check failed: {}", stderr.trim()),
                ),
                Err(reason) => (false, format!("status check failed: {reason}")),
            }
        }
    }
}

fn should_strip_env_key(key: &str) -> bool {
    if STRIPPED_ENV_KEYS.iter().any(|k| k.eq_ignore_ascii_case(key)) {
        return true;
    }
    let upper = key.to_ascii_uppercase();
    upper.starts_with("OPENFORAGE_")
        || upper.starts_with("FORAGER_")
        || upper.ends_with("_API_KEY")
        || upper.contains("_SECRET")
        || upper.ends_with("_TOKEN")
}

fn sanitize_env_keys(cmd: &mut Command, extra_keys: &[&str]) {
    for key in STRIPPED_ENV_KEYS {
        cmd.env_remove(key);
    }
    for key in extra_keys {
        if should_strip_env_key(key) {
            cmd.env_remove(key);
        }
    }
    for (key, _) in std::env::vars() {
        if should_strip_env_key(&key) {
            cmd.env_remove(key);
        }
    }
}

fn sanitize_env(cmd: &mut Command) {
    sanitize_env_keys(cmd, &[]);
}

fn run_sanitized_probe(bin: &Path, args: &[&str]) -> Result<(i32, String, String), String> {
    let iso = IsolatedDir::create("probe").map_err(|e| e.to_string())?;
    let mut cmd = Command::new(bin);
    sanitize_env(&mut cmd);
    cmd.args(args)
        .current_dir(iso.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    wait_output_bounded(child, PROBE_TIMEOUT)
}

/// Launches the vendor's official interactive login CLI command.
///
/// # Errors
///
/// Returns [`ProviderError::CliNotReady`] when the CLI binary is missing or exits non-zero.
pub fn run_native_login(vendor: CliVendor) -> Result<CliPlanStatus, ProviderError> {
    let bin = resolve_binary(vendor).ok_or_else(|| {
        ProviderError::CliNotReady {
            provider: vendor.provider_id().to_owned(),
            message: format!(
                "{} CLI is not installed on PATH; install it from the vendor first",
                vendor.binary_name()
            ),
        }
    })?;
    let mut cmd = Command::new(&bin);
    sanitize_env(&mut cmd);
    cmd.args(vendor.login_args());
    let status = cmd.status().map_err(|err| ProviderError::CliNotReady {
        provider: vendor.provider_id().to_owned(),
        message: format!("failed to launch {}: {err}", bin.display()),
    })?;
    if !status.success() {
        return Err(ProviderError::CliNotReady {
            provider: vendor.provider_id().to_owned(),
            message: format!(
                "{} exited with status {:?}",
                vendor.binary_name(),
                status.code()
            ),
        });
    }
    let after = probe_vendor(vendor);
    if !after.ready {
        return Err(ProviderError::CliNotReady {
            provider: vendor.provider_id().to_owned(),
            message: after.status,
        });
    }
    Ok(after)
}

/// Executes a single completion strictly via the official vendor CLI in tool-disabled mode.
///
/// # Errors
///
/// Returns [`ProviderError`] when the CLI is missing, unsigned-in, rate-limited, timed out, or unparseable.
pub fn complete_cli_plan(
    vendor: CliVendor,
    model: &str,
    system: Option<&str>,
    messages: &[Message],
) -> Result<Completion, ProviderError> {
    let started = Instant::now();
    let bin = resolve_binary(vendor).ok_or_else(|| ProviderError::CliNotReady {
        provider: vendor.provider_id().to_owned(),
        message: format!(
            "{} CLI is not installed on PATH; install it or connect an API key instead",
            vendor.binary_name()
        ),
    })?;
    let iso = IsolatedDir::create(vendor.binary_name())?;
    let prompt = format_prompt(vendor, system, messages);
    let mut cmd = build_completion_command(vendor, &bin, iso.path(), model, system)?;
    sanitize_env(&mut cmd);
    cmd.current_dir(iso.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|err| {
        ProviderError::Unreachable(format!("could not start {}: {err}", vendor.binary_name()))
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let (code, stdout, stderr) = wait_output_bounded(child, CALL_TIMEOUT)
        .map_err(ProviderError::Unreachable)?;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    let parsed = match vendor {
        CliVendor::Codex => parse_codex_output(code, &stdout, &stderr),
        CliVendor::Claude => parse_claude_output(code, &stdout, &stderr),
        CliVendor::Gemini => parse_gemini_output(code, &stdout, &stderr),
    }?;
    Ok(Completion {
        text: parsed.text,
        usage: parsed.usage,
        billing_mode: "subscription_plan".to_owned(),
        latency_ms,
    })
}

fn build_completion_command(
    vendor: CliVendor,
    bin: &Path,
    isolated_dir: &Path,
    model: &str,
    system: Option<&str>,
) -> Result<Command, ProviderError> {
    let mut cmd = Command::new(bin);
    match vendor {
        CliVendor::Codex => {
            cmd.args([
                "exec",
                "--json",
                "--sandbox",
                "read-only",
                "--skip-git-repo-check",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "-c",
                "features.shell_tool=false",
                "-c",
                "features.unified_exec=false",
                "-c",
                "features.apply_patch_freeform=false",
                "-c",
                "mcp_servers={}",
                "-C",
            ])
            .arg(isolated_dir);
            if !model.is_empty() && model != "default" {
                cmd.args(["-m", model]);
            }
            cmd.arg("-");
        }
        CliVendor::Claude => {
            cmd.args([
                "-p",
                "--output-format",
                "json",
                "--tools",
                "",
                "--restricted",
                "--disable-slash-commands",
                "--no-session-persistence",
                "--strict-mcp-config",
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
            ]);
            if !model.is_empty() && model != "default" {
                cmd.args(["--model", model]);
            }
            if let Some(sys) = system.filter(|s| !s.trim().is_empty()) {
                cmd.args(["--system-prompt", sys]);
            }
        }
        CliVendor::Gemini => {
            let policy_path = isolated_dir.join("deny-all-tools.toml");
            std::fs::write(
                &policy_path,
                "[[rule]]\ntoolName = \"*\"\ndecision = \"deny\"\npriority = 1000\n",
            )
            .map_err(|err| ProviderError::Unreachable(format!("policy file: {err}")))?;
            cmd.args([
                "-p",
                "",
                "-o",
                "json",
                "--approval-mode",
                "plan",
                "--policy",
            ])
            .arg(&policy_path);
            if !model.is_empty() && model != "default" {
                cmd.args(["-m", model]);
            }
        }
    }
    Ok(cmd)
}

fn format_prompt(vendor: CliVendor, system: Option<&str>, messages: &[Message]) -> String {
    let mut out = String::new();
    if vendor != CliVendor::Claude
        && let Some(sys) = system.filter(|s| !s.trim().is_empty())
    {
        out.push_str("System instructions:\n");
        out.push_str(sys.trim());
        out.push_str("\n\n");
    }
    for msg in messages {
        out.push_str(&msg.role.to_ascii_uppercase());
        out.push_str(":\n");
        out.push_str(&msg.content);
        out.push_str("\n\n");
    }
    out
}

fn wait_output_bounded(mut child: Child, timeout: Duration) -> Result<(i32, String, String), String> {
    let deadline = Instant::now() + timeout;
    let stdout_handle = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let stderr_handle = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut pipe, &mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Err(err) => return Err(err.to_string()),
        }
    };
    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    Ok((status.code().unwrap_or(-1), stdout, stderr))
}

fn looks_like_plan_quota(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("rate limit")
        || lower.contains("usage limit")
        || lower.contains("quota")
        || lower.contains("5-hour")
        || lower.contains("too many requests")
        || lower.contains("429")
        || lower.contains("limit reached")
}

fn parse_codex_output(code: i32, stdout: &str, stderr: &str) -> Result<Completion, ProviderError> {
    let mut parts = Vec::new();
    let mut usage = Usage::default();
    let mut error_msg: Option<String> = None;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        match val["type"].as_str() {
            Some("item.completed") => {
                if val["item"]["type"].as_str() == Some("agent_message")
                    && let Some(text) = val["item"]["text"].as_str()
                {
                    parts.push(text.to_owned());
                }
            }
            Some("turn.completed") => {
                usage.input_tokens = val["usage"]["input_tokens"].as_u64().unwrap_or(0);
                usage.output_tokens = val["usage"]["output_tokens"].as_u64().unwrap_or(0);
            }
            Some("error" | "turn.failed") => {
                if let Some(msg) = val["message"]
                    .as_str()
                    .or_else(|| val["error"]["message"].as_str())
                {
                    error_msg = Some(msg.to_owned());
                }
            }
            _ => {}
        }
    }

    if code != 0 || error_msg.is_some() {
        let detail = error_msg.unwrap_or_else(|| {
            let s = stderr.trim();
            if s.is_empty() {
                format!("codex exec exited with status {code}")
            } else {
                s.chars().take(400).collect()
            }
        });
        if looks_like_plan_quota(&detail) {
            return Err(ProviderError::PlanQuotaLimited {
                provider: "chatgpt-plan".to_owned(),
                message: detail,
                retry_after_secs: Some(300),
            });
        }
        return Err(ProviderError::CliNotReady {
            provider: "chatgpt-plan".to_owned(),
            message: detail,
        });
    }

    let text = parts.join("\n").trim().to_owned();
    if text.is_empty() {
        return Err(ProviderError::Unreadable(
            "codex exec returned no agent_message content".to_owned(),
        ));
    }
    Ok(Completion {
        text,
        usage,
        billing_mode: "subscription_plan".to_owned(),
        latency_ms: 0,
    })
}

fn parse_claude_output(code: i32, stdout: &str, stderr: &str) -> Result<Completion, ProviderError> {
    let val: Value = serde_json::from_str(stdout.trim()).map_err(|err| {
        let detail = if stderr.trim().is_empty() {
            format!("claude JSON decode error: {err}")
        } else {
            stderr.trim().chars().take(400).collect()
        };
        if looks_like_plan_quota(&detail) {
            ProviderError::PlanQuotaLimited {
                provider: "claude-plan".to_owned(),
                message: detail,
                retry_after_secs: Some(300),
            }
        } else {
            ProviderError::CliNotReady {
                provider: "claude-plan".to_owned(),
                message: detail,
            }
        }
    })?;
    if code != 0 || val["is_error"].as_bool() == Some(true) {
        let detail = val["result"]
            .as_str()
            .or_else(|| val["error"].as_str())
            .unwrap_or_else(|| stderr.trim())
            .chars()
            .take(400)
            .collect::<String>();
        if looks_like_plan_quota(&detail) {
            return Err(ProviderError::PlanQuotaLimited {
                provider: "claude-plan".to_owned(),
                message: detail,
                retry_after_secs: Some(300),
            });
        }
        return Err(ProviderError::CliNotReady {
            provider: "claude-plan".to_owned(),
            message: if detail.is_empty() {
                format!("claude exited with status {code}")
            } else {
                detail
            },
        });
    }
    let text = val["result"]
        .as_str()
        .ok_or_else(|| ProviderError::Unreadable("claude JSON had no result field".to_owned()))?
        .to_owned();
    let usage = Usage {
        input_tokens: val["usage"]["input_tokens"].as_u64().unwrap_or(0),
        output_tokens: val["usage"]["output_tokens"].as_u64().unwrap_or(0),
    };
    Ok(Completion {
        text,
        usage,
        billing_mode: "subscription_plan".to_owned(),
        latency_ms: 0,
    })
}

fn parse_gemini_output(code: i32, stdout: &str, stderr: &str) -> Result<Completion, ProviderError> {
    if code == 42 {
        return Err(ProviderError::CliNotReady {
            provider: "gemini-plan".to_owned(),
            message: format!("gemini CLI input error (exit 42): {}", stderr.trim()),
        });
    }
    if code == 53 {
        return Err(ProviderError::PlanQuotaLimited {
            provider: "gemini-plan".to_owned(),
            message: format!(
                "gemini CLI turn or quota limit reached (exit 53): {}",
                stderr.trim()
            ),
            retry_after_secs: Some(300),
        });
    }
    let parsed = serde_json::from_str::<Value>(stdout.trim());
    if code != 0 {
        let detail = parsed
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| {
                let s = stderr.trim();
                if s.is_empty() {
                    format!("gemini CLI exited with status {code}")
                } else {
                    s.chars().take(400).collect()
                }
            });
        if looks_like_plan_quota(&detail) {
            return Err(ProviderError::PlanQuotaLimited {
                provider: "gemini-plan".to_owned(),
                message: detail,
                retry_after_secs: Some(300),
            });
        }
        return Err(ProviderError::CliNotReady {
            provider: "gemini-plan".to_owned(),
            message: detail,
        });
    }
    let val = parsed.map_err(|err| ProviderError::Unreadable(format!("gemini JSON: {err}")))?;
    if !val["error"].is_null() {
        let detail = val["error"]["message"]
            .as_str()
            .map_or_else(|| val["error"].to_string(), str::to_owned);
        if looks_like_plan_quota(&detail) {
            return Err(ProviderError::PlanQuotaLimited {
                provider: "gemini-plan".to_owned(),
                message: detail,
                retry_after_secs: Some(300),
            });
        }
        return Err(ProviderError::CliNotReady {
            provider: "gemini-plan".to_owned(),
            message: detail,
        });
    }
    let text = val["response"]
        .as_str()
        .ok_or_else(|| ProviderError::Unreadable("gemini JSON had no response field".to_owned()))?
        .to_owned();
    let mut input_tokens = 0_u64;
    let mut output_tokens = 0_u64;
    if let Some(models) = val["stats"]["models"].as_object() {
        for entry in models.values() {
            input_tokens = input_tokens
                .saturating_add(entry["tokens"]["prompt"].as_u64().unwrap_or(0));
            output_tokens = output_tokens
                .saturating_add(entry["tokens"]["candidates"].as_u64().unwrap_or(0));
        }
    }
    Ok(Completion {
        text,
        usage: Usage {
            input_tokens,
            output_tokens,
        },
        billing_mode: "subscription_plan".to_owned(),
        latency_ms: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_codex_jsonl_and_quota_errors() -> Result<(), Box<dyn std::error::Error>> {
        let sample = concat!(
            "{\"type\":\"thread.started\",\"thread_id\":\"t1\"}\n",
            "{\"type\":\"item.completed\",\"item\":{\"id\":\"i0\",\"type\":\"agent_message\",\"text\":\"PONG\"}}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":120,\"output_tokens\":4}}\n"
        );
        let done = parse_codex_output(0, sample, "")?;
        assert_eq!(done.text, "PONG");
        assert_eq!(done.usage.input_tokens, 120);
        assert_eq!(done.usage.output_tokens, 4);
        assert_eq!(done.billing_mode, "subscription_plan");

        let quota = parse_codex_output(1, "", "5-hour usage limit reached; try again later");
        assert!(matches!(quota, Err(ProviderError::PlanQuotaLimited { .. })));
        Ok(())
    }

    #[test]
    fn parses_claude_and_gemini_json_and_exit_codes() -> Result<(), Box<dyn std::error::Error>> {
        let claude = parse_claude_output(
            0,
            r#"{"result":"hello","is_error":false,"usage":{"input_tokens":50,"output_tokens":12}}"#,
            "",
        )?;
        assert_eq!(claude.text, "hello");
        assert_eq!(claude.usage.output_tokens, 12);

        let gemini = parse_gemini_output(
            0,
            r#"{"response":"ok","stats":{"models":{"gemini-2.5-pro":{"tokens":{"prompt":80,"candidates":15}}}}}"#,
            "",
        )?;
        assert_eq!(gemini.text, "ok");
        assert_eq!(gemini.usage.input_tokens, 80);
        assert_eq!(gemini.usage.output_tokens, 15);

        assert!(matches!(
            parse_gemini_output(42, "", "invalid input"),
            Err(ProviderError::CliNotReady { .. })
        ));
        assert!(matches!(
            parse_gemini_output(53, "", "turn limit"),
            Err(ProviderError::PlanQuotaLimited { .. })
        ));
        Ok(())
    }

    #[test]
    fn builds_tool_disabled_commands_without_shell_interpolation()
    -> Result<(), Box<dyn std::error::Error>> {
        let iso = IsolatedDir::create("cmd-check")?;
        let codex_cmd =
            build_completion_command(CliVendor::Codex, Path::new("/usr/bin/codex"), iso.path(), "gpt-5", None)?;
        let codex_args: Vec<String> = codex_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(codex_args.contains(&"features.shell_tool=false".to_owned()));
        assert!(codex_args.contains(&"--sandbox".to_owned()));
        assert!(codex_args.contains(&"read-only".to_owned()));
        assert!(codex_args.contains(&"--ephemeral".to_owned()));

        let claude_cmd = build_completion_command(
            CliVendor::Claude,
            Path::new("/usr/bin/claude"),
            iso.path(),
            "claude-sonnet-4-6",
            Some("sys"),
        )?;
        let claude_args: Vec<String> = claude_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(claude_args.contains(&"--tools".to_owned()));
        assert!(claude_args.contains(&String::new()));
        assert!(claude_args.contains(&"--restricted".to_owned()));
        assert!(claude_args.contains(&"--strict-mcp-config".to_owned()));

        let gemini_cmd = build_completion_command(
            CliVendor::Gemini,
            Path::new("/usr/bin/gemini"),
            iso.path(),
            "gemini-2.5-pro",
            None,
        )?;
        let gemini_args: Vec<String> = gemini_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(gemini_args.contains(&"--approval-mode".to_owned()));
        assert!(gemini_args.contains(&"plan".to_owned()));
        assert!(gemini_args.contains(&"--policy".to_owned()));
        assert!(iso.path().join("deny-all-tools.toml").is_file());
        Ok(())
    }

    #[test]
    fn isolated_dir_0700_and_dynamic_secret_env_stripping()
    -> Result<(), Box<dyn std::error::Error>> {
        let iso = IsolatedDir::create("env-perm-check")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(iso.path())?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        let synthetic_secrets = [
            "CUSTOM_VENDOR_API_KEY",
            "MY_INTERNAL_SECRET_VAL",
            "THIRD_PARTY_AUTH_TOKEN",
            "OPENFORAGE_HOME",
            "FORAGER_HOME",
            "OPENFORAGE_WALLET_SECRET",
            "FORAGER_INTERNAL_FLAG",
        ];
        let mut cmd = Command::new("/usr/bin/env");
        cmd.current_dir(iso.path());
        for k in synthetic_secrets {
            cmd.env(k, "DO_NOT_LEAK_CANARY");
        }
        cmd.env("FORAGER_SAFE_CHECK", "MUST_BE_STRIPPED");
        cmd.env("SAFE_PLAIN_KEEP", "KEEP_ME_OK");
        sanitize_env_keys(&mut cmd, &synthetic_secrets);
        sanitize_env_keys(&mut cmd, &["FORAGER_SAFE_CHECK", "SAFE_PLAIN_KEEP"]);

        let removed: Vec<String> = cmd
            .get_envs()
            .filter(|&(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for key in STRIPPED_ENV_KEYS {
            assert!(
                removed.iter().any(|k| k == key),
                "missing strip for {key}"
            );
        }
        for key in synthetic_secrets {
            assert!(
                removed.iter().any(|k| k == key),
                "missing dynamic strip for synthetic key {key}"
            );
        }
        #[cfg(unix)]
        {
            let out = cmd.output()?;
            assert!(out.status.success());
            let env_text = String::from_utf8_lossy(&out.stdout);
            assert!(env_text.contains("SAFE_PLAIN_KEEP=KEEP_ME_OK"));
            assert!(!env_text.contains("DO_NOT_LEAK_CANARY"));
            assert!(!env_text.contains("MUST_BE_STRIPPED"));
            for line in env_text.lines() {
                if let Some((k, _)) = line.split_once('=') {
                    assert!(
                        !should_strip_env_key(k),
                        "leaked sensitive env var {k} into child process"
                    );
                }
            }
        }
        Ok(())
    }
}
