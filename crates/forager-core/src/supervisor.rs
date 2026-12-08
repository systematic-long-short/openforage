use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::fs_util::{detach_command, sibling_exe};
use crate::ipc::IpcStream;

const START_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);
const STOP_CALL: &str = r#"{"id":1,"call":"supervisor.stop","args":{}}"#;

#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    #[error("the supervisor could not start ({0}); reinstall with `forager update`")]
    Start(std::io::Error),
    #[error(
        "the supervisor did not open its socket within {0} seconds; see ~/.forager/logs/supervisor.log"
    )]
    Silent(u64),
    #[error("the supervisor did not answer: {0}")]
    Io(std::io::Error),
}

#[must_use]
pub fn home() -> PathBuf {
    std::env::var_os("FORAGER_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".forager")))
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".forager"))
        })
        .unwrap_or_else(|| PathBuf::from(".forager"))
}

#[must_use]
pub fn socket() -> PathBuf {
    socket_in(&home())
}

/// The supervisor's main socket under one agent home: its own folder, which no sandbox binds.
#[must_use]
pub fn socket_in(home: &Path) -> PathBuf {
    home.join("sock").join("supervisor.sock")
}

/// Returns `true` when the supervisor is currently answering on its local IPC endpoint.
#[must_use]
pub fn running() -> bool {
    IpcStream::probe(&socket())
}

/// Starts the supervisor beside this binary unless one already answers on its socket.
///
/// # Errors
///
/// [`SupervisorError::Start`] when the binary cannot run, and [`SupervisorError::Silent`] when it never opens its socket.
pub fn ensure() -> Result<(), SupervisorError> {
    if IpcStream::probe(&socket()) {
        return Ok(());
    }
    let binary = sibling_exe("forager-supervisor");
    let logs = home().join("logs");
    std::fs::create_dir_all(&logs).map_err(SupervisorError::Start)?;
    let log = File::create(logs.join("supervisor.log")).map_err(SupervisorError::Start)?;
    let mut cmd = Command::new(binary);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    detach_command(&mut cmd);
    cmd.spawn().map_err(SupervisorError::Start)?;
    let deadline = Instant::now() + START_WAIT;
    while Instant::now() < deadline {
        if IpcStream::probe(&socket()) {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
    Err(SupervisorError::Silent(START_WAIT.as_secs()))
}

/// Sends one JSON-RPC call to the local supervisor if it is running.
///
/// # Errors
///
/// Returns [`SupervisorError::Io`] on transport or parse failure.
pub fn call(name: &str, args: &Value) -> Result<Value, SupervisorError> {
    let mut stream = IpcStream::connect(&socket()).map_err(SupervisorError::Io)?;
    let req = serde_json::json!({"id": 1, "call": name, "args": args}).to_string();
    writeln!(stream, "{req}").map_err(SupervisorError::Io)?;
    stream.flush().map_err(SupervisorError::Io)?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(SupervisorError::Io)?;
    serde_json::from_str(&line)
        .map_err(|err| SupervisorError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))
}

/// Asks a running supervisor to stop; `false` when none was running.
///
/// # Errors
///
/// [`SupervisorError::Io`] when the supervisor is running but does not answer.
pub fn stop() -> Result<bool, SupervisorError> {
    let Ok(mut stream) = IpcStream::connect(&socket()) else {
        return Ok(false);
    };
    writeln!(stream, "{STOP_CALL}").map_err(SupervisorError::Io)?;
    stream.flush().map_err(SupervisorError::Io)?;
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(SupervisorError::Io)?;
    Ok(true)
}
