use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use forager_core::ipc::{IpcListener, IpcStream};
use serde_json::{Value, json};

use crate::{Supervisor, budget};

const AGENTS: [&str; 3] = ["lead", "signals", "views"];
#[cfg(unix)]
const SOCKET_LIMIT: usize = 107;

/// Who a call comes from, known by the socket it arrived on and never by a field it sends.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Channel {
    Local,
    Wake(String),
}

impl Channel {
    pub(crate) fn stamp(&self) -> &str {
        match self {
            Self::Local => "local",
            Self::Wake(agent) => agent,
        }
    }

    /// Which calls this channel may send; every call it does not name is refused.
    pub(crate) fn allows(&self, call: &str) -> bool {
        match self {
            Self::Local => call != "model.call",
            Self::Wake(agent) => match call {
                "model.call"
                | "budget.read"
                | "engine.state"
                | "miners.read"
                | "supervisor.status"
                | "experiment.progress"
                | "supervisor.suggest" => true,
                "engine.start" | "engine.stop" | "budget.set" | "miners.mark" => agent == "lead",
                "experiment.decide" => agent == "signals" || agent == "views",
                _ => false,
            },
        }
    }
}

/// A wake's own socket, open while the connection that asked for it stays open.
pub(crate) struct Opened {
    folder: PathBuf,
    socket: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = IpcStream::connect(&self.socket);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Opens a socket of its own for one wake of `agent`, served as that agent, and records the time the agent's rules were read.
pub(crate) fn open(
    supervisor: &Arc<Supervisor>,
    args: &Value,
) -> Result<(Opened, Value), (&'static str, String)> {
    let agent = args
        .get("agent")
        .and_then(Value::as_str)
        .filter(|agent| AGENTS.contains(agent))
        .ok_or_else(|| {
            (
                "bad_input",
                "wake.open needs agent: lead, signals or views".to_owned(),
            )
        })?
        .to_owned();
    let number = supervisor.wakes.fetch_add(1, Ordering::SeqCst);
    let folder = wakes(&supervisor.home).join(format!("{agent}-{number}"));
    let socket = folder.join("supervisor.sock");
    #[cfg(unix)]
    if socket.as_os_str().len() > SOCKET_LIMIT {
        return Err((
            "needs_action",
            format!(
                "the wake's socket path {} is longer than a socket path may be",
                socket.display()
            ),
        ));
    }
    let listener = IpcListener::bind(&socket)
        .map_err(|error| ("failed", format!("{}: {error}", socket.display())))?;
    let read = json!({"at_ms": budget::now_ms()}).to_string();
    let _ = std::fs::write(supervisor.home.join("run").join("rules-read.json"), read);
    let stop = Arc::new(AtomicBool::new(false));
    let serving = Arc::clone(supervisor);
    let stopped = Arc::clone(&stop);
    let channel = Channel::Wake(agent.clone());
    std::thread::spawn(move || {
        while let Ok(stream) = listener.accept() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            let serving = Arc::clone(&serving);
            let channel = channel.clone();
            std::thread::spawn(move || crate::serve_stream(&serving, stream, &channel));
        }
    });
    let reply = json!({"agent": agent, "socket": socket.display().to_string()});
    Ok((
        Opened {
            folder,
            socket,
            stop,
        },
        reply,
    ))
}

/// The folder that holds every open wake's socket folder; cleared when the supervisor starts.
pub(crate) fn wakes(home: &Path) -> PathBuf {
    home.join("wakes")
}
