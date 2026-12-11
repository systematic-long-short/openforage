use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use forager_core::fs_util::{pid_alive, sibling_exe};
use forager_core::pypi_upgrade;
use forager_core::python::{apply_runtime_env, resolve_python};
use forager_app_core::ipc_server::AppIpcServer;
use forager_core::{registry, supervisor};
use serde::{Deserialize, Serialize};

const DEFAULT_HEARTBEAT_MIN: u64 = 30;
const DEFAULT_EFFECTS: &str = "read,local";
const DEFAULT_LIBRARY_POLL_SECS: u64 = 900;
const LIBRARY_POLL_VAR: &str = "FORAGER_LIBRARY_POLL_SECS";
const POLL: Duration = Duration::from_secs(1);
const MINUTE_MS: i64 = 60_000;
const LOCKS_MODULE: &str = "forager_runtime.lock_refresh";
const LOCKS_LIMIT: Duration = Duration::from_secs(30);
const LOCKS_POLL: Duration = Duration::from_millis(200);

#[derive(Default, Deserialize)]
struct TermsSettings {
    accepted_at: Option<String>,
}

#[derive(Default, Deserialize)]
struct Settings {
    #[serde(default)]
    agents: AgentSettings,
    #[serde(default)]
    miners: Vec<String>,
    #[serde(default)]
    terms: TermsSettings,
}

#[derive(Default, Deserialize)]
struct AgentSettings {
    heartbeat_min: Option<u64>,
    wake_effects: Option<Vec<String>>,
}

#[derive(Serialize)]
struct WakeRecord {
    at_ms: i64,
    exit: Option<i32>,
}

#[derive(Serialize)]
struct State {
    pid: u32,
    #[serde(rename = "state")]
    phase: &'static str,
    started_at_ms: i64,
    heartbeat_min: u64,
    waking: Option<String>,
    wakes: BTreeMap<String, WakeRecord>,
    next_wake_at_ms: Option<i64>,
}

enum Waited {
    Due,
    Stop,
}

fn main() -> ExitCode {
    let home = supervisor::home();
    match run(&home) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("forager-daemon: {error}");
            ExitCode::from(1)
        }
    }
}

fn run(home: &Path) -> Result<(), String> {
    let folder = home.join("run");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    claim(&folder)?;
    supervisor::ensure().map_err(|error| error.to_string())?;
    let app_ipc = AppIpcServer::start(home)
        .map_err(|error| format!("could not open app IPC socket: {error}"))?;
    let _ = std::fs::remove_file(folder.join("daemon.stop"));
    let mut state = State {
        pid: std::process::id(),
        phase: "running",
        started_at_ms: now_ms(),
        heartbeat_min: DEFAULT_HEARTBEAT_MIN,
        waking: None,
        wakes: BTreeMap::new(),
        next_wake_at_ms: None,
    };
    let mut next_lib_check = Instant::now();
    loop {
        check_library_upgrade(&mut next_lib_check);
        refresh_locks();
        match read_settings(home) {
            Ok(settings) => {
                state.heartbeat_min = settings
                    .agents
                    .heartbeat_min
                    .unwrap_or(DEFAULT_HEARTBEAT_MIN)
                    .max(1);
                if settings
                    .terms
                    .accepted_at
                    .as_deref()
                    .is_some_and(|ts| !ts.trim().is_empty())
                {
                    wake_signals(home, &mut state, &settings);
                    if unread(home, "lead") > 0 {
                        wake(home, &mut state, "lead", "read", "a miner's report arrived");
                    }
                }
            }
            Err(reason) => eprintln!(
                "forager-daemon: no wake this heartbeat, the settings cannot be read: {reason}"
            ),
        }
        let next = now_ms()
            + i64::try_from(state.heartbeat_min).unwrap_or(i64::MAX / MINUTE_MS) * MINUTE_MS;
        state.next_wake_at_ms = Some(next);
        save(&folder, &state);
        if let Waited::Stop = wait_until(&folder, next, &mut next_lib_check) {
            break;
        }
    }
    state.phase = "stopped";
    state.next_wake_at_ms = None;
    save(&folder, &state);
    app_ipc.shutdown();
    let _ = std::fs::remove_file(folder.join("daemon.pid"));
    Ok(())
}

fn claim(folder: &Path) -> Result<(), String> {
    let pid_file = folder.join("daemon.pid");
    if let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        && pid_alive(pid)
        && pid != std::process::id()
    {
        return Err(format!("a daemon is already running (process {pid})"));
    }
    std::fs::write(&pid_file, std::process::id().to_string()).map_err(|error| error.to_string())
}

fn check_library_upgrade(next_check: &mut Instant) {
    if std::env::var("FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE").as_deref() == Ok("1") {
        return;
    }
    let triggered = pypi_upgrade::has_upgrade_trigger();
    if !triggered && Instant::now() < *next_check {
        return;
    }
    match pypi_upgrade::ensure_current(None, false, true) {
        Ok(val) if val["status"] == "upgraded" => {
            eprintln!(
                "forager-daemon: auto-upgraded openforage {} -> {} (trigger={triggered})",
                val["from"].as_str().unwrap_or("none"),
                val["to"].as_str().unwrap_or("?"),
            );
        }
        Ok(val) if val["status"] == "rolled_back" => {
            eprintln!(
                "forager-daemon: openforage {} failed smoke probe; rolled back to {} ({})",
                val["attempted"].as_str().unwrap_or("?"),
                val["restored"].as_str().unwrap_or("?"),
                val["reason"].as_str().unwrap_or("unknown"),
            );
        }
        Ok(_) => {}
        Err(err) => {
            eprintln!("forager-daemon: library check error: {}", err.message);
        }
    }
    *next_check = Instant::now() + library_poll_interval();
}

fn library_poll_interval() -> Duration {
    let base = std::env::var(LIBRARY_POLL_VAR)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&s| s >= 1)
        .unwrap_or(DEFAULT_LIBRARY_POLL_SECS);
    // Deterministic small jitter (<= 10% of interval, max 120s) to avoid fleet thundering herd.
    let max_jitter = (base / 10).min(120);
    let jitter = if max_jitter > 0 {
        u64::from(std::process::id()) % (max_jitter + 1)
    } else {
        0
    };
    Duration::from_secs(base.saturating_add(jitter))
}

fn wake(home: &Path, state: &mut State, agent: &str, effects: &str, reason: &str) {
    state.waking = Some(agent.to_owned());
    save(&home.join("run"), state);
    let started = now_ms();
    let exit = Command::new(supervisor_binary())
        .args([
            "wake",
            "--agent",
            agent,
            "--effects",
            effects,
            "--wake",
            reason,
        ])
        .status()
        .ok()
        .and_then(|status| status.code());
    eprintln!("forager-daemon: {agent} woke ({reason}); exit {exit:?}");
    state.wakes.insert(
        agent.to_owned(),
        WakeRecord {
            at_ms: started,
            exit,
        },
    );
    state.waking = None;
}

fn refresh_locks() {
    let python = resolve_python();
    let mut cmd = Command::new(python);
    apply_runtime_env(&mut cmd);
    match cmd
        .args(["-m", LOCKS_MODULE])
        .stdout(Stdio::null())
        .spawn()
    {
        Ok(child) => watch_refresh(child),
        Err(error) => eprintln!(
            "forager-daemon: the lock record was not refreshed, its reader did not start: {error}"
        ),
    }
}

fn watch_refresh(mut child: Child) {
    let due = Instant::now() + LOCKS_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < due => std::thread::sleep(LOCKS_POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                eprintln!(
                    "forager-daemon: the lock record was not refreshed within {} s, so its reader was stopped",
                    LOCKS_LIMIT.as_secs()
                );
                return;
            }
            Err(error) => {
                eprintln!("forager-daemon: the lock record's reader cannot be watched: {error}");
                return;
            }
        }
    }
}

fn wake_signals(home: &Path, state: &mut State, settings: &Settings) {
    match signals_awake(home, settings) {
        Ok(true) => wake(home, state, "signals", &effects(settings), "heartbeat"),
        Ok(false) => {}
        Err(reason) => eprintln!(
            "forager-daemon: the Signals miner does not wake this heartbeat, the miners' registry cannot be read: {reason}"
        ),
    }
}

fn signals_awake(home: &Path, settings: &Settings) -> Result<bool, String> {
    let chosen = settings.miners.is_empty() || settings.miners.iter().any(|name| name == "signals");
    Ok(chosen && !registry::stopped(home)?.contains_key("signals"))
}

fn supervisor_binary() -> PathBuf {
    sibling_exe("forager-supervisor")
}

fn effects(settings: &Settings) -> String {
    settings
        .agents
        .wake_effects
        .as_ref()
        .filter(|list| !list.is_empty())
        .map_or_else(|| DEFAULT_EFFECTS.to_owned(), |list| list.join(","))
}

fn unread(home: &Path, reader: &str) -> usize {
    let folder = home.join("messages");
    let total = std::fs::read_to_string(folder.join(format!("{reader}.jsonl")))
        .map_or(0, |text| text.lines().count());
    let seen = std::fs::read_to_string(folder.join(format!("{reader}.cursor")))
        .ok()
        .and_then(|text| text.trim().parse::<usize>().ok())
        .unwrap_or(0);
    total.saturating_sub(seen)
}

fn wait_until(folder: &Path, due_ms: i64, next_lib_check: &mut Instant) -> Waited {
    let stop = folder.join("daemon.stop");
    loop {
        if stop.exists() {
            let _ = std::fs::remove_file(&stop);
            return Waited::Stop;
        }
        check_library_upgrade(next_lib_check);
        if now_ms() >= due_ms {
            return Waited::Due;
        }
        std::thread::sleep(POLL);
    }
}

fn read_settings(home: &Path) -> Result<Settings, String> {
    match std::fs::read_to_string(home.join("settings.toml")) {
        Ok(text) => toml::from_str(&text).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error.to_string()),
    }
}

fn save(folder: &Path, state: &State) {
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let _ = forager_core::fs_util::atomic_write(
            &folder.join("daemon.json"),
            text.as_bytes(),
            false,
        );
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
