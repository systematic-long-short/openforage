use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Returns `stem` with the platform's executable suffix (`.exe` on Windows).
#[must_use]
pub fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Resolves a sibling executable beside the current binary, with `.exe` on Windows.
#[must_use]
pub fn sibling_exe(stem: &str) -> PathBuf {
    let name = exe_name(stem);
    std::env::current_exe().map_or_else(|_| PathBuf::from(&name), |path| path.with_file_name(&name))
}

/// Creates `path` and any missing parents with owner-only permissions (`0700` on Unix).
///
/// # Errors
///
/// Returns any filesystem error from directory creation or permission updates.
pub fn create_dir_owner_only(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

/// Sets owner-only file permissions (`0600` on Unix; no-op on non-Unix).
///
/// # Errors
///
/// Returns any filesystem error from `set_permissions`.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
pub fn set_file_owner_only(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Marks a file executable (`0755` on Unix; no-op on non-Unix).
///
/// # Errors
///
/// Returns any filesystem error from `set_permissions`.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
pub fn set_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Opens `path` for writing with owner-only creation mode (`0600` on Unix).
///
/// # Errors
///
/// Returns any I/O error from opening the file.
pub fn open_owner_only_write(path: &Path, truncate: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(truncate);
    #[cfg(unix)]
    opts.mode(0o600);
    opts.open(path)
}

/// Opens `path` for appending (and reading if `read` is true) with owner-only mode (`0600` on Unix).
///
/// # Errors
///
/// Returns any I/O error from opening the file.
pub fn open_owner_only_append(path: &Path, read: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true).read(read);
    #[cfg(unix)]
    opts.mode(0o600);
    opts.open(path)
}

/// Generates 32 cryptographically random bytes encoded as 64 lowercase hex characters.
///
/// # Errors
///
/// Returns an I/O error if the OS CSPRNG fails.
pub fn random_hex_32() -> io::Result<String> {
    let mut bytes = [0_u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        }))
}

/// Configures `cmd` to run detached in its own process group across Unix and Windows.
pub fn detach_command(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        cmd.process_group(0)
    }
    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW)
    }
}

/// Returns `true` if process `pid` is currently alive on this host.
#[must_use]
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        let status_path = Path::new("/proc").join(pid.to_string()).join("status");
        let Ok(text) = std::fs::read_to_string(status_path) else {
            return false;
        };
        !text
            .lines()
            .any(|line| line.starts_with("State:") && line.contains('Z'))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
    #[cfg(windows)]
    {
        let needle = format!("\"{pid}\"");
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|out| {
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains(&needle)
            })
    }
}

/// Sends a termination signal to process `pid` (and its process group/tree).
///
/// # Errors
///
/// Returns any error spawning the OS termination command.
pub fn terminate_process_tree(pid: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = Command::new("kill")
            .args(["-TERM", "--", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        Ok(())
    }
}

/// Cross-platform exclusive lockfile guard with stale-PID recovery.
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    /// Acquires an exclusive lock at `path`, waiting up to `timeout` before failing.
    ///
    /// # Errors
    ///
    /// Returns an error if the parent directory cannot be created or the lock cannot be acquired in time.
    pub fn acquire(path: &Path, timeout: Duration) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let deadline = Instant::now() + timeout;
        loop {
            match OpenOptions::new().create_new(true).write(true).open(path) {
                Ok(mut file) => {
                    use std::io::Write as _;
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self {
                        path: path.to_path_buf(),
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                    if lock_is_stale(path) {
                        let _ = std::fs::remove_file(path);
                        continue;
                    }
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!(
                                "timed out waiting for exclusive lock at {}",
                                path.display()
                            ),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(err) => return Err(err),
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Atomically writes `data` to `path` via a sibling temporary file, optionally enforcing owner-only mode (`0600` on Unix).
///
/// # Errors
///
/// Returns any filesystem error creating parents, writing the staged file, or renaming into place.
pub fn atomic_write(path: &Path, data: &[u8], owner_only: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if owner_only {
            create_dir_owner_only(parent)?;
        } else {
            std::fs::create_dir_all(parent)?;
        }
    }
    let staged = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("forager"),
        std::process::id()
    ));
    {
        use std::io::Write as _;
        let mut file = if owner_only {
            open_owner_only_write(&staged, true)?
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&staged)?
        };
        file.write_all(data)?;
        file.sync_all()?;
    }
    #[cfg(windows)]
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&staged, path)
}

fn lock_is_stale(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return false;
    };
    !pid_alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_lock_recovers_stale_pid_and_blocks_live_holder() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "forager-lock-test-{}-{}",
            std::process::id(),
            random_hex_32().unwrap_or_else(|_| "0000".to_owned())
        ));
        let lock_path = dir.join("test.lock");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&lock_path, "99999999\n")?;

        let guard = FileLock::acquire(&lock_path, Duration::from_secs(2))?;
        let second = FileLock::acquire(&lock_path, Duration::from_millis(150));
        assert!(matches!(second, Err(ref err) if err.kind() == io::ErrorKind::TimedOut));
        drop(guard);
        assert!(!lock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn atomic_write_overwrites_existing_file() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "forager-atomic-test-{}-{}",
            std::process::id(),
            random_hex_32().unwrap_or_else(|_| "0001".to_owned())
        ));
        let path = dir.join("state.json");
        atomic_write(&path, b"first", true)?;
        atomic_write(&path, b"second", true)?;
        assert_eq!(std::fs::read_to_string(&path)?, "second");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
