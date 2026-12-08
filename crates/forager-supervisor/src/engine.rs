use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use forager_core::fs_util::random_hex_32;
use forager_core::python::{apply_runtime_env, resolve_python};
use forager_core::sandbox::{Plan, Sandbox};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::channel::Channel;
use crate::wake::{python_paths, python_root};

const GATE_MODULE: &str = "forager_runtime.gate";
const ENGINE_MODULE: &str = "forager_runtime.engine";
const BRIDGES: [(u16, &str); 3] = [
    (18_901, "gate-api.sock"),
    (18_902, "gate-signals.sock"),
    (18_903, "gate-data.sock"),
];
const DATA_PORT: u16 = 18_903;
const MASKED: [&str; 2] = ["wallet.key", "session.token"];
const STOP_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(50);

pub(crate) struct Running {
    gate: Child,
    engine: Child,
    data_dir: PathBuf,
}

pub(crate) type Outcome = Result<Value, (&'static str, String)>;

/// Starts the gate outside the sandbox and the engine inside it, unless an engine already runs.
pub(crate) fn start(supervisor: &Supervisor, channel: &Channel, args: &Value) -> Outcome {
    let mut slot = supervisor
        .engine
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(running) = slot.as_mut()
        && running.engine.try_wait().ok().flatten().is_none()
    {
        return Ok(json!({"engine": "running", "data_dir": running.data_dir}));
    }
    finish(slot.take(), &supervisor.home);
    let data_dir = data_folder(supervisor, channel, args)?;
    let sandbox = Sandbox::find().map_err(|reason| ("sandbox_off", reason))?;
    let running =
        launch(&supervisor.home, &sandbox, data_dir).map_err(|error| ("failed", error))?;
    let marker = json!({"data_dir": running.data_dir, "engine_pid": running.engine.id()});
    let _ = std::fs::write(
        supervisor.home.join("run").join("engine.json"),
        marker.to_string(),
    );
    let reply = json!({"engine": "started", "sandbox": "on", "data_dir": running.data_dir});
    *slot = Some(running);
    Ok(reply)
}

/// Asks the engine to stop the library inside the sandbox, waits for it, then stops the gate.
pub(crate) fn stop(supervisor: &Supervisor) -> Value {
    let running = supervisor
        .engine
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(running) = running else {
        return json!({"engine": "not_running"});
    };
    json!({"engine": "stopped", "graceful": finish(Some(running), &supervisor.home)})
}

/// Whether an engine runs, and on which data folder.
pub(crate) fn state(supervisor: &Supervisor) -> Value {
    let mut slot = supervisor
        .engine
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let alive = slot
        .as_mut()
        .is_some_and(|running| running.engine.try_wait().ok().flatten().is_none());
    if !alive {
        finish(slot.take(), &supervisor.home);
        return json!({"running": false});
    }
    let data_dir = slot.as_ref().map(|running| running.data_dir.clone());
    json!({"running": true, "sandbox": "on", "data_dir": data_dir})
}

fn finish(running: Option<Running>, home: &Path) -> bool {
    let Some(mut running) = running else {
        return true;
    };
    let gate_run = home.join("gate").join("run");
    let _ = std::fs::write(gate_run.join("engine.stop"), "stop");
    let deadline = Instant::now() + STOP_WAIT;
    let mut graceful = false;
    while Instant::now() < deadline {
        if running.engine.try_wait().ok().flatten().is_some() {
            graceful = true;
            break;
        }
        std::thread::sleep(POLL);
    }
    if !graceful {
        let _ = running.engine.kill();
        let _ = running.engine.wait();
    }
    let _ = running.gate.kill();
    let _ = running.gate.wait();
    let _ = std::fs::remove_file(gate_run.join("engine.stop"));
    let _ = std::fs::remove_file(home.join("run").join("engine.json"));
    graceful
}

fn launch(home: &Path, sandbox: &Sandbox, data_dir: PathBuf) -> Result<Running, String> {
    let python = resolve_python();
    let token = random_hex_32().map_err(|error| format!("no random token: {error}"))?;
    let (mut gate, settings) = gate(home, &python, &data_dir, &token)?;
    let plan = match plan(home, &python, &data_dir, &token, &settings) {
        Ok(plan) => plan,
        Err(error) => {
            let _ = gate.kill();
            return Err(format!("the engine's folders cannot be prepared: {error}"));
        }
    };
    let program = [
        python,
        "-m".to_owned(),
        ENGINE_MODULE.to_owned(),
        "--data-dir".to_owned(),
        data_dir.display().to_string(),
    ];
    let mut command = sandbox.command(&plan, &program);
    let spawned = log(home, "engine.log").and_then(|log| {
        command
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()
    });
    match spawned {
        Ok(engine) => Ok(Running {
            gate,
            engine,
            data_dir,
        }),
        Err(error) => {
            let _ = gate.kill();
            Err(format!("the engine could not start: {error}"))
        }
    }
}

fn gate(
    home: &Path,
    python: &str,
    data_dir: &Path,
    token: &str,
) -> Result<(Child, PathBuf), String> {
    let log = log(home, "gate.log").map_err(|error| error.to_string())?;
    let mut gate_cmd = Command::new(python);
    apply_runtime_env(&mut gate_cmd);
    let mut gate = gate_cmd
        .args(["-m", GATE_MODULE, "--data-dir"])
        .arg(data_dir)
        .env("FORAGER_GATE_TOKEN", token)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log)
        .spawn()
        .map_err(|error| format!("the gate could not start: {error}"))?;
    let ready = gate
        .stdout
        .take()
        .map(BufReader::new)
        .and_then(|mut stdout| {
            let mut line = String::new();
            stdout.read_line(&mut line).ok().map(|_| line)
        });
    let settings = ready
        .and_then(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|answer| answer["ready"] == json!(true))
        .and_then(|answer| answer["settings"].as_str().map(PathBuf::from));
    if let Some(settings) = settings {
        return Ok((gate, settings));
    }
    let _ = gate.kill();
    let _ = gate.wait();
    Err("the gate did not sign in; see ~/.forager/logs/gate.log".to_owned())
}

fn plan(
    home: &Path,
    python: &str,
    data_dir: &Path,
    token: &str,
    settings: &Path,
) -> std::io::Result<Plan> {
    let own = home.join("agents").join("engine");
    std::fs::create_dir_all(&own)?;
    let run = home.join("gate").join("run");
    let mut read_only = vec![settings.to_path_buf()];
    read_only.extend(python_root(python));
    read_only.extend(python_paths());
    read_only.retain(|path| path.exists());
    let masked = MASKED
        .iter()
        .map(|name| data_dir.join(name))
        .filter(|path| path.exists())
        .collect();
    let bridges: Vec<String> = BRIDGES
        .iter()
        .map(|(port, name)| format!("{port}={}", run.join(name).display()))
        .collect();
    let env = vec![
        ("HOME".to_owned(), own.display().to_string()),
        ("FORAGER_HOME".to_owned(), home.display().to_string()),
        ("FORAGER_AGENT".to_owned(), "engine".to_owned()),
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("LANG".to_owned(), "C.UTF-8".to_owned()),
        (
            "PYTHONPATH".to_owned(),
            std::env::var("PYTHONPATH").unwrap_or_default(),
        ),
        ("OPENFORAGE_GATE_TOKEN".to_owned(), token.to_owned()),
        (
            "OPENFORAGE_SETTINGS_PATH".to_owned(),
            settings.display().to_string(),
        ),
        (
            "OPENFORAGE_DATA_PUBLIC_BASE_URL".to_owned(),
            format!("http://127.0.0.1:{DATA_PORT}"),
        ),
        ("FORAGER_GATE_BRIDGES".to_owned(), bridges.join(";")),
    ];
    Ok(Plan {
        read_only,
        writable: vec![own, data_dir.to_path_buf(), run],
        masked,
        env,
    })
}

fn log(home: &Path, name: &str) -> std::io::Result<File> {
    let folder = home.join("logs");
    std::fs::create_dir_all(&folder)?;
    File::create(folder.join(name))
}

/// The data folder a start may use. A local start names it and the supervisor keeps it; a wake's start may only reuse the one a local start named, because the folder is bound writable into the engine's sandbox and handed to the gate outside it.
fn data_folder(
    supervisor: &Supervisor,
    channel: &Channel,
    args: &Value,
) -> Result<PathBuf, (&'static str, String)> {
    let asked = args
        .get("data_dir")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let mut kept = supervisor
        .local_data_dir
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *channel == Channel::Local {
        let folder =
            asked.ok_or_else(|| ("bad_input", "engine.start needs data_dir".to_owned()))?;
        *kept = Some(folder.clone());
        return Ok(folder);
    }
    let folder = kept.clone().ok_or_else(|| {
        ("needs_action", "no local start has named the data folder yet, so a wake cannot start the engine; run forager start".to_owned())
    })?;
    match asked {
        Some(other) if other != folder => Err((
            "bad_input",
            format!(
                "a wake may start the engine only on the data folder a local start named ({})",
                folder.display()
            ),
        )),
        _ => Ok(folder),
    }
}
