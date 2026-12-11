use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::Args;
use forager_app_core::cli_path;
use forager_core::{supervisor::home, fs_util};
use forager_types::{Exit, Failure};
use serde_json::{Value, json};

#[derive(Args)]
pub struct TrayKeeperArgs {
    /// Path to the packaged Forager Desktop executable to relaunch when opened from tray.
    #[arg(long)]
    pub desktop_bin: Option<PathBuf>,
    /// Override ~/.forager home directory.
    #[arg(long)]
    pub home: Option<PathBuf>,
    /// Optional path to write atomic JSON readiness payload once tray & control socket are live.
    #[arg(long)]
    pub ready_file: Option<PathBuf>,
    /// Stop/reclaim any running tray-keeper for this home and exit immediately.
    #[arg(long)]
    pub stop: bool,
    /// Query status of any running tray-keeper for this home and exit immediately.
    #[arg(long)]
    pub status: bool,
}

fn resolved_home(override_home: Option<&Path>) -> PathBuf {
    override_home.map_or_else(home, Path::to_path_buf)
}

fn pid_file_path(root: &Path) -> PathBuf {
    root.join("run").join("tray-keeper.pid")
}

fn sock_file_path(root: &Path) -> PathBuf {
    root.join("sock").join("tray.sock")
}

fn build_icon_rgba_16x16() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            let border = (x == 3 || x == 12) && (3..=12).contains(&y)
                || (y == 3 || y == 12) && (3..=12).contains(&x);
            let center = (6..=9).contains(&x) && (6..=9).contains(&y);
            if border || center {
                rgba.extend_from_slice(&[0x7f, 0xb3, 0x9a, 0xff]);
            } else {
                rgba.extend_from_slice(&[0x07, 0x08, 0x0a, 0xff]);
            }
        }
    }
    rgba
}

#[cfg(target_os = "linux")]
fn build_icon_argb32_16x16() -> Vec<u8> {
    let rgba = build_icon_rgba_16x16();
    let mut argb = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        argb.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    argb
}

fn spawn_desktop(desktop_bin: &Path, root: &Path) -> Result<u32, String> {
    let mut cmd = Command::new(desktop_bin);
    cmd.env("FORAGER_HOME", root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd
        .spawn()
        .map_err(|err| format!("failed to launch {}: {err}", desktop_bin.display()))?;
    Ok(child.id())
}

fn spawn_self_shutdown(root: &Path) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = Command::new(exe)
        .args(["shutdown", "--force"])
        .env("FORAGER_HOME", root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(unix)]
fn send_control_cmd(root: &Path, payload: &Value) -> Option<Value> {
    use std::os::unix::net::UnixStream;
    let sock = sock_file_path(root);
    let mut stream = UnixStream::connect(&sock).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let line = format!("{payload}\n");
    stream.write_all(line.as_bytes()).ok()?;
    stream.flush().ok()?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply).ok()?;
    serde_json::from_str(reply.trim()).ok()
}

#[cfg(windows)]
fn send_control_cmd(root: &Path, payload: &Value) -> Option<Value> {
    use std::net::TcpStream;
    let sock = sock_file_path(root);
    let desc: Value = serde_json::from_str(&fs::read_to_string(&sock).ok()?).ok()?;
    let addr = desc.get("addr").and_then(Value::as_str)?;
    let token = desc.get("token").and_then(Value::as_str)?;
    let mut stream = TcpStream::connect(addr).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let auth = format!("{}\n", json!({ "auth": token }));
    stream.write_all(auth.as_bytes()).ok()?;
    let line = format!("{payload}\n");
    stream.write_all(line.as_bytes()).ok()?;
    stream.flush().ok()?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply).ok()?;
    serde_json::from_str(reply.trim()).ok()
}

fn read_pid(root: &Path) -> Option<u32> {
    let raw = fs::read_to_string(pid_file_path(root)).ok()?;
    raw.trim().parse::<u32>().ok().filter(|&pid| pid > 1)
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        || Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains(&pid.to_string()))
}

#[cfg(unix)]
fn force_kill_pid(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline && pid_alive(pid) {
        std::thread::sleep(Duration::from_millis(40));
    }
    if pid_alive(pid) {
        let _ = Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(windows)]
fn force_kill_pid(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Stops any active `forager tray-keeper` process for the given `~/.forager` home.
pub fn stop_for_home(root: &Path, force: bool) -> bool {
    let existing_pid = read_pid(root);
    let stopped_via_ipc = send_control_cmd(root, &json!({ "cmd": "reclaim" }))
        .and_then(|v| v.get("ok").and_then(Value::as_bool))
        .unwrap_or(false);
    if let Some(pid) = existing_pid {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && pid_alive(pid) {
            std::thread::sleep(Duration::from_millis(30));
        }
        if pid_alive(pid) && (force || !stopped_via_ipc) {
            force_kill_pid(pid);
        }
        let _ = fs::remove_file(pid_file_path(root));
        let _ = fs::remove_file(sock_file_path(root));
        return true;
    }
    let _ = fs::remove_file(sock_file_path(root));
    stopped_via_ipc
}

/// Stops any active `forager tray-keeper` for the current `~/.forager` home.
pub fn stop_if_running(force: bool) -> bool {
    stop_for_home(&home(), force)
}

#[derive(Clone)]
struct KeeperContext {
    root: PathBuf,
    desktop_bin: PathBuf,
    stop_flag: Arc<AtomicBool>,
    native_tray: Arc<AtomicBool>,
    backend: &'static str,
}

impl KeeperContext {
    fn open_desktop(&self) -> Result<u32, String> {
        spawn_desktop(&self.desktop_bin, &self.root)
    }

    fn install_cli_on_path() {
        let _ = cli_path::install();
    }

    fn quit_tray_only(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }

    fn shutdown_everything(&self) {
        spawn_self_shutdown(&self.root);
        self.stop_flag.store(true, Ordering::SeqCst);
    }

    fn handle_cmd(&self, req: &Value) -> Value {
        match req.get("cmd").and_then(Value::as_str).unwrap_or("") {
            "status" => json!({
                "ok": true,
                "pid": std::process::id(),
                "native_tray": self.native_tray.load(Ordering::SeqCst),
                "backend": self.backend,
                "desktop_bin": self.desktop_bin.display().to_string(),
            }),
            "open" => match self.open_desktop() {
                Ok(pid) => json!({ "ok": true, "launched": true, "desktop_pid": pid }),
                Err(msg) => json!({ "ok": false, "error": msg }),
            },
            "reclaim" | "stop" => {
                self.stop_flag.store(true, Ordering::SeqCst);
                json!({ "ok": true, "stopped": true })
            }
            other => json!({ "ok": false, "error": format!("unknown tray-keeper cmd: {other}") }),
        }
    }
}

#[cfg(unix)]
fn start_control_server(ctx: KeeperContext) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    let sock = sock_file_path(&ctx.root);
    if let Some(parent) = sock.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if sock.exists() {
        let _ = fs::remove_file(&sock);
    }
    let listener = UnixListener::bind(&sock).map_err(|e| format!("bind {}: {e}", sock.display()))?;
    let _ = fs::set_permissions(&sock, fs::Permissions::from_mode(0o600));
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("nonblocking socket: {e}"))?;

    std::thread::spawn(move || {
        while !ctx.stop_flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut line = String::new();
                    let read_ok = {
                        let mut reader = BufReader::new(&stream);
                        reader.read_line(&mut line).is_ok()
                    };
                    if read_ok && !line.trim().is_empty() {
                        let req: Value =
                            serde_json::from_str(line.trim()).unwrap_or_else(|_| json!({}));
                        let reply = ctx.handle_cmd(&req);
                        let _ = stream.write_all(format!("{reply}\n").as_bytes());
                        let _ = stream.flush();
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        let _ = fs::remove_file(&sock);
    });
    Ok(())
}

#[cfg(windows)]
fn start_control_server(ctx: KeeperContext) -> Result<(), String> {
    use std::net::TcpListener;

    let sock = sock_file_path(&ctx.root);
    if let Some(parent) = sock.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?.to_string();
    let token = format!(
        "{:016x}{:016x}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
    );
    let desc = json!({ "transport": "tcp_loopback", "addr": addr, "token": token });
    fs_util::atomic_write(&sock, format!("{desc}\n").as_bytes(), true)
        .map_err(|e| format!("write tray.sock: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("nonblocking tcp: {e}"))?;

    std::thread::spawn(move || {
        while !ctx.stop_flag.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut auth_line = String::new();
                    let mut cmd_line = String::new();
                    let ok = {
                        let mut reader = BufReader::new(&stream);
                        reader.read_line(&mut auth_line).is_ok()
                            && reader.read_line(&mut cmd_line).is_ok()
                    };
                    if ok {
                        let auth_ok = serde_json::from_str::<Value>(auth_line.trim())
                            .ok()
                            .and_then(|v| v.get("auth").and_then(Value::as_str).map(str::to_owned))
                            .is_some_and(|t| t == token);
                        if auth_ok {
                            let req: Value =
                                serde_json::from_str(cmd_line.trim()).unwrap_or_else(|_| json!({}));
                            let reply = ctx.handle_cmd(&req);
                            let _ = stream.write_all(format!("{reply}\n").as_bytes());
                            let _ = stream.flush();
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        let _ = fs::remove_file(&sock);
    });
    Ok(())
}

fn write_ready_file(path: Option<&Path>, payload: &Value) {
    if let Some(target) = path {
        let _ = fs_util::atomic_write(target, format!("{payload}\n").as_bytes(), true);
    }
}

#[cfg(target_os = "linux")]
struct LinuxForagerTray {
    ctx: KeeperContext,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxForagerTray {
    fn id(&self) -> String {
        "ai.openforage.forager".to_owned()
    }

    fn title(&self) -> String {
        "Forager — OpenForage Agent".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![ksni::Icon {
            width: 16,
            height: 16,
            data: build_icon_argb32_16x16(),
        }]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Forager — OpenForage Agent".to_owned(),
            description: "Mining in background (hibernated)".to_owned(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.ctx.open_desktop();
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "Open Forager".to_owned(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.ctx.open_desktop();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Install `forager` CLI on PATH".to_owned(),
                activate: Box::new(|_: &mut Self| {
                    KeeperContext::install_cli_on_path();
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit Desktop (keep mining)".to_owned(),
                activate: Box::new(|this: &mut Self| {
                    this.ctx.quit_tray_only();
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Shut Down Everything".to_owned(),
                activate: Box::new(|this: &mut Self| {
                    this.ctx.shutdown_everything();
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_wraps)]
fn run_platform_loop(ctx: &KeeperContext, ready_file: Option<&Path>) -> Result<(), String> {
    use ksni::blocking::TrayMethods;

    let tray_handle = if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        let tray = LinuxForagerTray { ctx: ctx.clone() };
        match tray.assume_sni_available(true).spawn() {
            Ok(handle) => {
                ctx.native_tray.store(true, Ordering::SeqCst);
                Some(handle)
            }
            Err(_) => None,
        }
    } else {
        None
    };

    let ready = json!({
        "ready": true,
        "pid": std::process::id(),
        "native_tray": ctx.native_tray.load(Ordering::SeqCst),
        "backend": "ksni",
        "dbus_session": std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some(),
    });
    write_ready_file(ready_file, &ready);

    while !ctx.stop_flag.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Some(handle) = tray_handle {
        handle.shutdown().wait();
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn run_platform_loop(ctx: &KeeperContext, ready_file: Option<&Path>) -> Result<(), String> {
    use tao::event::Event;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};

    #[cfg(target_os = "macos")]
    use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};

    let ctx = ctx.clone();

    let mut builder = EventLoopBuilder::new();
    #[cfg(target_os = "macos")]
    let mut event_loop = builder.build();
    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    #[cfg(target_os = "windows")]
    let event_loop = builder.build();

    let open_item = MenuItem::new("Open Forager", true, None);
    let install_item = MenuItem::new("Install `forager` CLI on PATH", true, None);
    let quit_item = MenuItem::new("Quit Desktop (keep mining)", true, None);
    let shutdown_item = MenuItem::new("Shut Down Everything", true, None);
    let open_id = open_item.id().clone();
    let install_id = install_item.id().clone();
    let quit_id = quit_item.id().clone();
    let shutdown_id = shutdown_item.id().clone();

    let menu = Menu::new();
    let _ = menu.append(&open_item);
    let _ = menu.append(&install_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit_item);
    let _ = menu.append(&shutdown_item);

    let icon = Icon::from_rgba(build_icon_rgba_16x16(), 16, 16)
        .map_err(|err| format!("tray icon rgba failed: {err}"))?;
    let mut tray_icon = TrayIconBuilder::new()
        .with_tooltip("Forager — OpenForage Agent")
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .build()
        .ok();
    ctx.native_tray
        .store(tray_icon.is_some(), Ordering::SeqCst);

    let ready = json!({
        "ready": true,
        "pid": std::process::id(),
        "native_tray": ctx.native_tray.load(Ordering::SeqCst),
        "backend": ctx.backend,
    });
    write_ready_file(ready_file, &ready);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(80));
        if let Ok(menu_ev) = MenuEvent::receiver().try_recv() {
            if menu_ev.id == open_id {
                let _ = ctx.open_desktop();
            } else if menu_ev.id == install_id {
                KeeperContext::install_cli_on_path();
            } else if menu_ev.id == quit_id {
                ctx.quit_tray_only();
            } else if menu_ev.id == shutdown_id {
                ctx.shutdown_everything();
            }
        }
        if let Ok(TrayIconEvent::Click { .. }) = TrayIconEvent::receiver().try_recv() {
            let _ = ctx.open_desktop();
        }
        if matches!(event, Event::MainEventsCleared) && ctx.stop_flag.load(Ordering::SeqCst) {
            tray_icon.take();
            let _ = fs::remove_file(pid_file_path(&ctx.root));
            let _ = fs::remove_file(sock_file_path(&ctx.root));
            *control_flow = ControlFlow::Exit;
        }
    });
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
#[allow(clippy::unnecessary_wraps)]
fn run_platform_loop(ctx: &KeeperContext, ready_file: Option<&Path>) -> Result<(), String> {
    let ready = json!({
        "ready": true,
        "pid": std::process::id(),
        "native_tray": false,
        "backend": "headless",
    });
    write_ready_file(ready_file, &ready);
    while !ctx.stop_flag.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

pub fn run(args: &TrayKeeperArgs) -> Exit {
    let root = resolved_home(args.home.as_deref());
    if args.stop {
        let stopped = stop_for_home(&root, true);
        println!("{}", json!({ "stopped": stopped }));
        return Exit::Done;
    }
    if args.status {
        let reply = send_control_cmd(&root, &json!({ "cmd": "status" }))
            .unwrap_or_else(|| json!({ "ok": false, "running": false }));
        println!("{reply}");
        return Exit::Done;
    }

    let desktop_bin = args
        .desktop_bin
        .clone()
        .unwrap_or_else(|| PathBuf::from("forager-desktop"));
    let _ = stop_for_home(&root, true);

    let pid_path = pid_file_path(&root);
    if let Some(parent) = pid_path.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        return crate::fail(&Failure::new("failed", &err.to_string()), false);
    }
    if let Err(err) = fs_util::atomic_write(&pid_path, format!("{}\n", std::process::id()).as_bytes(), true) {
        return crate::fail(&Failure::new("failed", &err.to_string()), false);
    }

    let backend = if cfg!(target_os = "linux") {
        "ksni"
    } else if cfg!(target_os = "macos") {
        "nsstatusitem"
    } else if cfg!(target_os = "windows") {
        "shell_notify_icon"
    } else {
        "headless"
    };

    let ctx = KeeperContext {
        root: root.clone(),
        desktop_bin,
        stop_flag: Arc::new(AtomicBool::new(false)),
        native_tray: Arc::new(AtomicBool::new(false)),
        backend,
    };

    if let Err(err) = start_control_server(ctx.clone()) {
        let _ = fs::remove_file(&pid_path);
        return crate::fail(&Failure::new("failed", &err), false);
    }

    let result = run_platform_loop(&ctx, args.ready_file.as_deref());
    let _ = fs::remove_file(&pid_path);
    let _ = fs::remove_file(sock_file_path(&root));
    match result {
        Ok(()) => Exit::Done,
        Err(msg) => crate::fail(&Failure::new("failed", &msg), false),
    }
}
