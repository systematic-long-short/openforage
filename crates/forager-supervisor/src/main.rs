mod budget;
mod caps;
mod channel;
mod engine;
mod judge;
mod ledger;
mod miners;
mod models;
mod report;
mod rules;
mod serve;
mod settings;
mod suggest;
mod wake;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use channel::Channel;
use forager_core::fs_util::create_dir_owner_only;
use forager_core::ipc::{IpcListener, IpcStream};
use serde_json::{Value, json};

use ledger::Ledger;

pub(crate) struct Supervisor {
    pub(crate) home: PathBuf,
    pub(crate) ledger: Mutex<Ledger>,
    pub(crate) engine: Mutex<Option<engine::Running>>,
    pub(crate) writing: Mutex<()>,
    pub(crate) wakes: AtomicU64,
    pub(crate) local_data_dir: Mutex<Option<PathBuf>>,
}

fn main() -> ExitCode {
    let home = settings::home();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("wake") => return wake::run(&home, &args[1..]),
        Some("sandbox-check") => return wake::check(&home),
        _ => {}
    }
    match run(&home) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("forager-supervisor: {error}");
            ExitCode::from(1)
        }
    }
}

fn run(home: &Path) -> std::io::Result<()> {
    let folder = home.join("run");
    let socket = forager_core::supervisor::socket_in(home);
    for place in [&folder, &channel::wakes(home), &home.join("sock")] {
        create_dir_owner_only(place)?;
    }
    if IpcStream::probe(&socket) {
        return Err(std::io::Error::other("a supervisor is already running"));
    }
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_dir_all(channel::wakes(home));
    create_dir_owner_only(&channel::wakes(home))?;
    let listener = IpcListener::bind(&socket)?;
    std::fs::write(
        folder.join("supervisor.pid"),
        std::process::id().to_string(),
    )?;
    let ledger = Ledger::open(&home.join("spend_ledger.jsonl"))?;
    let supervisor = Arc::new(Supervisor {
        home: home.to_path_buf(),
        ledger: Mutex::new(ledger),
        engine: Mutex::new(None),
        writing: Mutex::new(()),
        wakes: AtomicU64::new(1),
        local_data_dir: Mutex::new(None),
    });
    loop {
        let stream = listener.accept()?;
        let supervisor = Arc::clone(&supervisor);
        std::thread::spawn(move || serve_stream(&supervisor, stream, &Channel::Local));
    }
}

pub(crate) fn serve_stream(supervisor: &Arc<Supervisor>, stream: IpcStream, channel: &Channel) {
    let Ok(mut output) = stream.try_clone() else {
        return;
    };
    let mut opened = Vec::new();
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else {
            return;
        };
        let (reply, stop) = match wake_open(supervisor, channel, &line) {
            Some((reply, guard)) => {
                opened.extend(guard);
                (reply, false)
            }
            None => serve::answer(supervisor, channel, &line),
        };
        if writeln!(output, "{reply}")
            .and_then(|()| output.flush())
            .is_err()
        {
            return;
        }
        if stop {
            let _ = engine::stop(supervisor);
            let _ = std::fs::remove_file(forager_core::supervisor::socket_in(&supervisor.home));
            let _ = std::fs::remove_file(supervisor.home.join("run").join("supervisor.pid"));
            std::process::exit(0);
        }
    }
}

/// Answers `wake.open` on the local channel: the wake's socket stays open while this connection does.
fn wake_open(
    supervisor: &Arc<Supervisor>,
    channel: &Channel,
    line: &str,
) -> Option<(String, Option<channel::Opened>)> {
    let incoming: Value = serde_json::from_str(line).ok()?;
    if incoming.get("call").and_then(Value::as_str) != Some("wake.open")
        || *channel != Channel::Local
    {
        return None;
    }
    let id = incoming.get("id").cloned().unwrap_or(Value::Null);
    let args = incoming.get("args").cloned().unwrap_or(Value::Null);
    Some(match channel::open(supervisor, &args) {
        Ok((guard, value)) => (
            json!({"id": id, "ok": true, "value": value}).to_string(),
            Some(guard),
        ),
        Err((kind, message)) => (
            json!({"id": id, "ok": false, "error": {"kind": kind, "message": message}}).to_string(),
            None,
        ),
    })
}
