use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::fs_util::{detach_command, pid_alive, sibling_exe, terminate_process_tree};
use crate::supervisor::home;

const START_WAIT: Duration = Duration::from_secs(10);
const STOP_WAIT: Duration = Duration::from_mins(20);
const POLL: Duration = Duration::from_millis(200);

#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("the daemon could not start ({0}); reinstall with `forager update`")]
    Start(std::io::Error),
    #[error("the daemon did not start within {0} seconds; see ~/.forager/logs/daemon.log")]
    Silent(u64),
    #[error("an agent's wake is running; wait for it to end, or pass --force to stop it now")]
    Waking,
    #[error("the daemon did not stop within {0} seconds")]
    Stuck(u64),
    #[error("the daemon could not be stopped: {0}")]
    Io(std::io::Error),
}

fn folder() -> PathBuf {
    home().join("run")
}

/// The daemon's process id while it runs.
#[must_use]
pub fn running() -> Option<u32> {
    let text = std::fs::read_to_string(folder().join("daemon.pid")).ok()?;
    let pid: u32 = text.trim().parse().ok()?;
    pid_alive(pid).then_some(pid)
}

/// Starts the daemon beside this binary, in its own process group, unless one already runs.
///
/// # Errors
///
/// [`DaemonError::Start`] when it cannot start, and [`DaemonError::Silent`] when it never writes its process id.
pub fn ensure() -> Result<(), DaemonError> {
    if running().is_some() {
        return Ok(());
    }
    let binary = sibling_exe("forager-daemon");
    let logs = home().join("logs");
    std::fs::create_dir_all(&logs).map_err(DaemonError::Start)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("daemon.log"))
        .map_err(DaemonError::Start)?;
    let errors = log.try_clone().map_err(DaemonError::Start)?;
    let mut cmd = Command::new(binary);
    cmd.stdin(Stdio::null()).stdout(log).stderr(errors);
    detach_command(&mut cmd);
    cmd.spawn().map_err(DaemonError::Start)?;
    let deadline = Instant::now() + START_WAIT;
    while Instant::now() < deadline {
        if running().is_some() {
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
    Err(DaemonError::Silent(START_WAIT.as_secs()))
}

/// Stops the daemon after its current wake, or at once with `force`; `false` when none was running.
///
/// # Errors
///
/// [`DaemonError::Waking`] when a wake runs and `force` is off, and [`DaemonError::Stuck`] when it does not stop.
pub fn stop(force: bool) -> Result<bool, DaemonError> {
    let Some(pid) = running() else {
        return Ok(false);
    };
    if force {
        terminate_process_tree(pid).map_err(DaemonError::Io)?;
    } else if waking() {
        return Err(DaemonError::Waking);
    } else {
        std::fs::write(folder().join("daemon.stop"), b"stop").map_err(DaemonError::Io)?;
    }
    let deadline = Instant::now() + STOP_WAIT;
    while Instant::now() < deadline {
        if running().is_none() {
            return Ok(true);
        }
        std::thread::sleep(POLL);
    }
    Err(DaemonError::Stuck(STOP_WAIT.as_secs()))
}

fn waking() -> bool {
    std::fs::read_to_string(folder().join("daemon.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|state| state["waking"].is_string())
}
