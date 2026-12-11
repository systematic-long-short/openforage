//! Daemon-hosted multiplexed NDJSON IPC server (`~/.forager/sock/app.sock`).
//!
//! Shared by `forager` CLI, `forager-tui`, and the Electron Desktop app.
//! Enforces strict person-local channel separation and routes Python tool calls
//! through [`WarmKernelPool`] for sub-5ms warm interactive roundtrips.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use forager_core::fs_util::{detach_command, pid_alive, sibling_exe};
use forager_core::ipc::{IpcListener, IpcStream};
use forager_core::supervisor;
use forager_providers::cli_plan::{CliVendor, probe_all, probe_vendor};
use forager_providers::{Catalog, key_for, store_key, verify};
use forager_types::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::kernel_pool::WarmKernelPool;
use crate::{
    APP_VERSION, PALETTE_ITEMS, PANELS, PERSON_LOCAL_CHANNEL, PROTOCOL_VERSION, app_socket_path,
    cli_path, is_person_only_tool, open_url, release_verify,
};

const SUBSCRIBE_TICK: Duration = Duration::from_millis(200);
const SUBSCRIBE_HEARTBEAT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
struct RpcRequest {
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    channel: Option<String>,
}

#[derive(Serialize)]
struct RpcReply {
    id: u64,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Failure>,
}

/// Running handle to the daemon-hosted `app.sock` server.
pub struct AppIpcServer {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    pool: Arc<WarmKernelPool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl AppIpcServer {
    /// Starts the `app.sock` listener and pre-warms one Python kernel in the background.
    ///
    /// # Errors
    ///
    /// Returns an I/O error if binding the local IPC listener fails.
    pub fn start(home: &Path) -> std::io::Result<Self> {
        let socket = home.join("sock").join("app.sock");
        if socket.exists() {
            let _ = fs::remove_file(&socket);
        }
        let listener = IpcListener::bind(&socket)?;
        let stop = Arc::new(AtomicBool::new(false));
        let pool = Arc::new(WarmKernelPool::default_pool());
        let started_at = Instant::now();

        for idx in 0..pool.capacity() {
            let prewarm_pool = Arc::clone(&pool);
            let _ = thread::Builder::new()
                .name(format!("forager-kernel-prewarm-{idx}"))
                .spawn(move || prewarm_pool.prewarm_one());
        }

        let stop_flag = Arc::clone(&stop);
        let pool_ref = Arc::clone(&pool);
        let home_buf = home.to_path_buf();
        let accept_thread = thread::Builder::new()
            .name("forager-app-ipc".to_owned())
            .spawn(move || {
                accept_loop(&listener, &home_buf, &stop_flag, &pool_ref, started_at);
            })?;

        Ok(Self {
            socket,
            stop,
            pool,
            accept_thread: Some(accept_thread),
        })
    }

    /// Signals the accept loop to exit, wakes it cleanly, closes idle kernels, and removes `app.sock`.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = IpcStream::connect(&self.socket);
        self.pool.shutdown();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

impl Drop for AppIpcServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = IpcStream::connect(&self.socket);
        self.pool.shutdown();
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

fn accept_loop(
    listener: &IpcListener,
    home: &Path,
    stop: &Arc<AtomicBool>,
    pool: &Arc<WarmKernelPool>,
    started_at: Instant,
) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok(stream) => {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let stop_client = Arc::clone(stop);
                let pool_client = Arc::clone(pool);
                let home_client = home.to_path_buf();
                let _ = thread::Builder::new()
                    .name("forager-app-client".to_owned())
                    .spawn(move || {
                        serve_client(stream, &home_client, &stop_client, &pool_client, started_at);
                    });
            }
            Err(_) if stop.load(Ordering::SeqCst) => break,
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
}

fn serve_client(
    stream: IpcStream,
    home: &Path,
    stop: &Arc<AtomicBool>,
    pool: &Arc<WarmKernelPool>,
    started_at: Instant,
) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let Ok(bytes) = reader.read_line(&mut line) else {
            return;
        };
        if bytes == 0 || stop.load(Ordering::SeqCst) {
            return;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(parsed) => parsed,
            Err(err) => {
                let _ = write_reply(
                    &mut writer,
                    &RpcReply {
                        id: 0,
                        ok: false,
                        value: None,
                        error: Some(Failure::new(
                            "bad_input",
                            &format!("invalid IPC request JSON: {err}"),
                        )),
                    },
                );
                continue;
            }
        };
        if req.method == "app.subscribe" {
            stream_events(req.id, &mut writer, home, stop);
            return;
        }
        let reply = match dispatch(&req, home, pool, started_at) {
            Ok(value) => RpcReply {
                id: req.id,
                ok: true,
                value: Some(value),
                error: None,
            },
            Err(error) => RpcReply {
                id: req.id,
                ok: false,
                value: None,
                error: Some(error),
            },
        };
        if write_reply(&mut writer, &reply).is_err() {
            return;
        }
    }
}

fn write_reply(writer: &mut IpcStream, reply: &RpcReply) -> std::io::Result<()> {
    let encoded = serde_json::to_string(reply)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    writeln!(writer, "{encoded}")?;
    writer.flush()
}

fn state_revision(home: &Path) -> Vec<(u64, u128)> {
    const WATCHED: [&str; 5] = [
        "settings.toml",
        "playbook/proposals.jsonl",
        "playbook/experiments.jsonl",
        "playbook/signals/playbook_history.jsonl",
        "messages/lead.jsonl",
    ];
    WATCHED
        .iter()
        .map(|rel| match fs::metadata(home.join(rel)) {
            Ok(meta) => {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (meta.len(), modified)
            }
            Err(_) => (0, 0),
        })
        .collect()
}

fn stream_events(id: u64, writer: &mut IpcStream, home: &Path, stop: &Arc<AtomicBool>) {
    let mut last_wake_log: Vec<String> = Vec::new();
    let mut last_state_rev = state_revision(home);
    let mut last_daemon: Option<Value> = None;
    let mut last_sup_running: Option<bool> = None;
    let mut last_emit_at: Option<Instant> = None;
    while !stop.load(Ordering::SeqCst) {
        let daemon = read_daemon_snapshot(home);
        let wake_log = read_wake_log_tail(home, 80);
        let wake_log_changed = last_emit_at.is_some() && wake_log != last_wake_log;
        let cur_state_rev = state_revision(home);
        let state_changed = cur_state_rev != last_state_rev;
        let sup_running = supervisor::running();
        let daemon_changed = last_daemon.as_ref() != Some(&daemon);
        let sup_changed = last_sup_running != Some(sup_running);
        let heartbeat_due = last_emit_at.is_none_or(|at| at.elapsed() >= SUBSCRIBE_HEARTBEAT);
        if state_changed || wake_log_changed || daemon_changed || sup_changed || heartbeat_due {
            let event = json!({
                "id": id,
                "event": "state.tick",
                "at_ms": now_ms(),
                "daemon": &daemon,
                "supervisor_running": sup_running,
                "wake_log_changed": wake_log_changed,
                "state_changed": state_changed,
                "wake_log": &wake_log,
            });
            last_wake_log = wake_log;
            last_state_rev = cur_state_rev;
            last_daemon = Some(daemon);
            last_sup_running = Some(sup_running);
            last_emit_at = Some(Instant::now());
            let Ok(encoded) = serde_json::to_string(&event) else {
                return;
            };
            if writeln!(writer, "{encoded}").is_err() || writer.flush().is_err() {
                return;
            }
        }
        thread::sleep(SUBSCRIBE_TICK);
    }
}

fn enforce_channel_policy(method: &str, params: &Value, channel: &str) -> Result<(), Failure> {
    if channel == PERSON_LOCAL_CHANNEL {
        return Ok(());
    }
    if is_person_only_tool(method) {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "{method} is a person-only action and requires a verified local person channel"
            ),
        ));
    }
    if method == "campaign.transition"
        && params.get("to").and_then(Value::as_str) == Some("stopped")
    {
        return Err(Failure::new(
            "needs_action",
            "only a person at the terminal stops a research campaign: run `forager campaign stop`",
        ));
    }
    Ok(())
}

fn caller_for_channel(channel: &str) -> Option<&'static str> {
    match channel {
        PERSON_LOCAL_CHANNEL => None,
        "renderer_read" => Some("renderer_read"),
        "mcp" => Some("mcp"),
        _ => Some("lead"),
    }
}

fn dispatch(
    req: &RpcRequest,
    home: &Path,
    pool: &Arc<WarmKernelPool>,
    started_at: Instant,
) -> Result<Value, Failure> {
    let channel = req.channel.as_deref().unwrap_or("");
    enforce_channel_policy(&req.method, &req.params, channel)?;
    match req.method.as_str() {
        "app.ping" => Ok(json!({
            "ok": true,
            "pid": std::process::id(),
            "protocol_version": PROTOCOL_VERSION,
            "app_version": APP_VERSION,
            "uptime_ms": u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        })),
        "app.handshake" => Ok(json!({
            "protocol_version": PROTOCOL_VERSION,
            "app_version": APP_VERSION,
            "home": home.display().to_string(),
            "socket": app_socket_path().display().to_string(),
            "daemon_pid": std::process::id(),
            "supervisor_running": supervisor::running(),
            "agents": ["lead", "signals", "views"],
            "panels": PANELS,
            "palette": PALETTE_ITEMS,
            "cli_path": cli_path::status(),
        })),
        "app.panels" => serde_json::to_value(PANELS)
            .map_err(|err| Failure::new("failed", &err.to_string())),
        "app.palette" => serde_json::to_value(PALETTE_ITEMS)
            .map_err(|err| Failure::new("failed", &err.to_string())),
        "app.daemon_status" => Ok(read_daemon_snapshot(home)),
        "app.wake_log" => {
            let max_lines = req
                .params
                .get("lines")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(120)
                .min(20_000);
            Ok(json!({ "lines": read_wake_log_tail(home, max_lines) }))
        }
        "app.open_url" => {
            let url = req
                .params
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| Failure::new("bad_input", "app.open_url requires string param `url`"))?;
            open_url(url).map_err(|msg| Failure::new("bad_input", &msg))?;
            Ok(json!({ "opened": url }))
        }
        "app.wake_lead" => {
            let effects = req
                .params
                .get("effects")
                .and_then(Value::as_str)
                .unwrap_or("read");
            let reason = req
                .params
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("the person asked");
            let pid = spawn_lead_wake(home, effects, reason)?;
            Ok(json!({ "started": true, "pid": pid, "effects": effects }))
        }
        "app.providers.list" => list_providers(home),
        "app.providers.connect_key" => connect_api_key(home, &req.params),
        "app.providers.connect_plan" => connect_cli_plan(&req.params),
        "app.cli_path.status" => serde_json::to_value(cli_path::status())
            .map_err(|err| Failure::new("failed", &err.to_string())),
        "app.cli_path.install" => {
            let st = cli_path::install().map_err(|msg| Failure::new("needs_action", &msg))?;
            serde_json::to_value(st).map_err(|err| Failure::new("failed", &err.to_string()))
        }
        "app.update.verify_manifest" => verify_manifest_rpc(&req.params),
        "tool.call" | "tools.call" => dispatch_tool_call(pool, &req.params, channel),
        tool_name => call_pool(pool, tool_name, req.params.clone(), caller_for_channel(channel)),
    }
}

fn dispatch_tool_call(
    pool: &Arc<WarmKernelPool>,
    params: &Value,
    channel: &str,
) -> Result<Value, Failure> {
    let name = params
        .get("name")
        .or_else(|| params.get("tool"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Failure::new("bad_input", "tool.call requires non-empty string `name`"))?;
    if matches!(name, "tool.call" | "tools.call") {
        return Err(Failure::new(
            "needs_action",
            "nested tool.call/tools.call dispatch is refused",
        ));
    }
    let args = params
        .get("args")
        .or_else(|| params.get("arguments"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    enforce_channel_policy(name, &args, channel)?;
    call_pool(pool, name, args, caller_for_channel(channel))
}

fn call_pool(
    pool: &WarmKernelPool,
    name: &str,
    args: Value,
    caller: Option<&str>,
) -> Result<Value, Failure> {
    let forwarded = if let Some(c) = caller {
        let mut obj = match args {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        obj.insert("__forager_caller".to_owned(), Value::String(c.to_owned()));
        Value::Object(obj)
    } else {
        args
    };
    match pool.call(name, forwarded) {
        Ok(Ok(val)) => Ok(val),
        Ok(Err(failure)) => Err(failure),
        Err(err) => Err(Failure::new("needs_action", &err.to_string())),
    }
}

fn list_providers(home: &Path) -> Result<Value, Failure> {
    let plans = probe_all();
    let catalog = Catalog::load(&Catalog::cache_path(home))
        .map_err(|err| Failure::new("needs_action", &err.to_string()))?;
    let mut api_providers = Vec::new();
    for entry in catalog.providers.values() {
        if entry.base_url().is_none() {
            continue;
        }
        let connected = key_for(entry, home).is_ok();
        api_providers.push(json!({
            "id": entry.id,
            "name": entry.name,
            "transport": "http_api",
            "how": "API key",
            "connected": connected,
            "models_available": entry.models.len(),
        }));
    }
    Ok(json!({
        "cli_plans": plans,
        "api_providers": api_providers,
    }))
}

fn connect_api_key(home: &Path, params: &Value) -> Result<Value, Failure> {
    let id = params
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::new("bad_input", "provider is required"))?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Failure::new("bad_input", "API key cannot be empty"))?;
    let catalog = Catalog::load(&Catalog::cache_path(home))
        .map_err(|err| Failure::new("needs_action", &err.to_string()))?;
    let entry = catalog
        .providers
        .get(id)
        .ok_or_else(|| Failure::new("bad_input", &format!("{id} is not a known API provider")))?;
    verify(entry, key).map_err(|err| Failure::new("needs_action", &err.to_string()))?;
    store_key(home, id, key).map_err(|err| Failure::new("failed", &err.to_string()))?;
    Ok(json!({
        "status": "connected",
        "provider": id,
        "transport": "http_api",
        "models_available": entry.models.len(),
    }))
}

fn connect_cli_plan(params: &Value) -> Result<Value, Failure> {
    forager_providers::cli_plan::invalidate_probe_cache();
    let id = params
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::new("bad_input", "provider is required"))?;
    let vendor = CliVendor::from_provider_id(id)
        .ok_or_else(|| Failure::new("bad_input", &format!("{id} is not a supported native CLI plan")))?;
    let status = probe_vendor(vendor);
    Ok(json!({
        "provider": status.id,
        "name": status.name,
        "transport": "cli_plan",
        "installed": status.installed,
        "signed_in": status.logged_in,
        "detail": status.status,
        "binary": status.binary_path,
        "alt_binary": status.alt_binary,
        "login_command": status.login_command,
        "models_available": status.models,
        "ready": status.ready,
    }))
}

fn verify_manifest_rpc(params: &Value) -> Result<Value, Failure> {
    let manifest_text = params
        .get("manifest_json")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::new("bad_input", "manifest_json is required"))?;
    let sig_b64 = params
        .get("signature_b64")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::new("bad_input", "signature_b64 is required"))?;
    let key = match params.get("public_key_b64").and_then(Value::as_str) {
        Some(explicit) if !explicit.trim().is_empty() => release_verify::decode_verifying_key(explicit)?,
        _ => release_verify::resolve_verifying_key()?,
    };
    let manifest = release_verify::verify_signed_manifest(manifest_text.as_bytes(), sig_b64, &key)?;
    serde_json::to_value(manifest).map_err(|err| Failure::new("failed", &err.to_string()))
}

fn spawn_lead_wake(home: &Path, effects: &str, reason: &str) -> Result<u32, Failure> {
    supervisor::ensure().map_err(|err| Failure::new("needs_action", &err.to_string()))?;
    let logs = home.join("logs");
    fs::create_dir_all(&logs).map_err(|err| Failure::new("failed", &err.to_string()))?;
    let log_file = File::create(logs.join("lead-wake.log"))
        .map_err(|err| Failure::new("failed", &err.to_string()))?;
    let mut cmd = Command::new(sibling_exe("forager-supervisor"));
    cmd.args([
        "wake",
        "--agent",
        "lead",
        "--effects",
        effects,
        "--wake",
        reason,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(log_file);
    detach_command(&mut cmd);
    let child = cmd
        .spawn()
        .map_err(|err| Failure::new("failed", &format!("could not start lead wake: {err}")))?;
    Ok(child.id())
}

fn read_daemon_snapshot(home: &Path) -> Value {
    let run_dir = home.join("run");
    let pid = fs::read_to_string(run_dir.join("daemon.pid"))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok());
    let alive = pid.is_some_and(pid_alive);
    let raw = fs::read_to_string(run_dir.join("daemon.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));
    json!({
        "running": alive,
        "pid": pid.filter(|_| alive),
        "state": raw,
    })
}

fn read_wake_log_tail(home: &Path, max_lines: usize) -> Vec<String> {
    let path = home.join("logs").join("lead-wake.log");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].to_vec()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
