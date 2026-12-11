//! Bundled version-locked `forager` CLI installation onto user `PATH`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use forager_core::fs_util::sibling_exe;
use forager_core::supervisor;
use serde::Serialize;

/// Status of the version-locked `forager` CLI on the user's `PATH`.
#[derive(Clone, Debug, Serialize)]
pub struct CliPathStatus {
    pub state: String,
    pub app_version: String,
    pub bundled_binary: String,
    pub link_path: String,
    pub dir_on_path: bool,
    pub installed_version: Option<String>,
    pub ready: bool,
    pub shell_hint: String,
}

/// Resolves the bundled `forager` executable path.
#[must_use]
pub fn bundled_cli_path() -> PathBuf {
    let sibling = sibling_exe("forager");
    if sibling.is_file() {
        return sibling;
    }
    let name = if cfg!(windows) {
        "forager.exe"
    } else {
        "forager"
    };
    let current = supervisor::home().join("current").join("bin").join(name);
    if current.is_file() {
        return current;
    }
    sibling
}

/// Default user-writable bin directory for installing the `forager` CLI shim/symlink.
#[must_use]
pub fn default_install_dir() -> PathBuf {
    if let Ok(explicit) = env::var("FORAGER_CLI_BIN_DIR")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit);
    }
    #[cfg(windows)]
    {
        if let Ok(local) = env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("Forager").join("bin");
        }
        supervisor::home().join("bin")
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(".local").join("bin");
        }
        supervisor::home().join("bin")
    }
}

/// Canonical link/shim path inside [`default_install_dir`].
#[must_use]
pub fn default_link_path() -> PathBuf {
    let name = if cfg!(windows) {
        "forager.cmd"
    } else {
        "forager"
    };
    default_install_dir().join(name)
}

/// Inspects whether the version-locked `forager` CLI is installed and on `PATH`.
#[must_use]
pub fn status() -> CliPathStatus {
    let bundled = bundled_cli_path();
    let link = default_link_path();
    let install_dir = default_install_dir();
    let dir_on_path = is_dir_on_path(&install_dir);
    let link_exists = link.exists() || link.symlink_metadata().is_ok();
    let target_matches = check_target_matches(&link, &bundled);
    let installed_version = if link.is_file() {
        read_cli_version(&link)
    } else {
        None
    };
    let app_version = crate::APP_VERSION.to_owned();
    let version_matches = installed_version
        .as_deref()
        .is_some_and(|ver| ver.contains(&app_version));
    let shell_hint = if cfg!(windows) {
        format!("Add {} to your User PATH environment variable", install_dir.display())
    } else {
        format!("export PATH=\"{}:$PATH\"", install_dir.display())
    };
    let bundled_exists = bundled.is_file();
    let ready = bundled_exists && link_exists && target_matches && version_matches;
    let state = if !bundled_exists {
        "missing_bundled"
    } else if !link_exists {
        "not_installed"
    } else if ready {
        "installed"
    } else {
        "outdated"
    }
    .to_owned();
    CliPathStatus {
        state,
        app_version,
        bundled_binary: bundled.display().to_string(),
        link_path: link.display().to_string(),
        dir_on_path,
        installed_version,
        ready,
        shell_hint,
    }
}

/// Installs or updates the version-locked `forager` CLI symlink/shim onto the user bin directory.
///
/// # Errors
///
/// Returns an error string when the bundled `forager` binary is missing or the symlink/shim cannot be written.
pub fn install() -> Result<CliPathStatus, String> {
    let bundled = bundled_cli_path();
    if !bundled.is_file() {
        return Err(format!(
            "bundled forager binary not found at {}",
            bundled.display()
        ));
    }
    let canonical_bundled = fs::canonicalize(&bundled).unwrap_or(bundled);
    let install_dir = default_install_dir();
    fs::create_dir_all(&install_dir)
        .map_err(|err| format!("could not create {}: {err}", install_dir.display()))?;
    let link = default_link_path();
    if link.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&link);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&canonical_bundled, &link).map_err(|err| {
            format!(
                "could not symlink {} -> {}: {err}",
                link.display(),
                canonical_bundled.display()
            )
        })?;
    }
    #[cfg(windows)]
    {
        let shim = format!(
            "@echo off\r\n\"{}\" %*\r\n",
            canonical_bundled.display()
        );
        fs::write(&link, shim)
            .map_err(|err| format!("could not write {}: {err}", link.display()))?;
    }
    Ok(status())
}

fn is_dir_on_path(dir: &Path) -> bool {
    let Some(path_var) = env::var_os("PATH") else {
        return false;
    };
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    env::split_paths(&path_var).any(|entry| {
        let resolved = fs::canonicalize(&entry).unwrap_or(entry);
        resolved == canonical
    })
}

fn check_target_matches(link: &Path, bundled: &Path) -> bool {
    #[cfg(unix)]
    {
        let Ok(target) = fs::read_link(link) else {
            return false;
        };
        let resolved_target = fs::canonicalize(&target).unwrap_or(target);
        let resolved_bundled = fs::canonicalize(bundled).unwrap_or_else(|_| bundled.to_path_buf());
        resolved_target == resolved_bundled
    }
    #[cfg(windows)]
    {
        let Ok(text) = fs::read_to_string(link) else {
            return false;
        };
        let resolved_bundled = fs::canonicalize(bundled).unwrap_or_else(|_| bundled.to_path_buf());
        text.contains(&resolved_bundled.display().to_string())
    }
}

fn read_cli_version(binary: &Path) -> Option<String> {
    let output = Command::new(binary).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}
