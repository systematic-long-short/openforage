use std::path::PathBuf;
use std::process::Command;

use crate::supervisor::home;

const PYTHON_VARIABLE: &str = "FORAGER_PYTHON";
const RUNTIME_DIR_VARIABLE: &str = "FORAGER_RUNTIME_DIR";

/// Resolves the Python interpreter for the Forager runtime.
///
/// Order:
/// 1. `FORAGER_PYTHON` environment variable if set and non-empty.
/// 2. Managed isolated virtualenv under `~/.forager/venv`.
/// 3. Sibling virtualenv beside the running binary (`<exe_dir>/../venv`).
/// 4. Platform default (`python3` on Unix, `python` on Windows).
#[must_use]
pub fn resolve_python() -> String {
    if let Ok(explicit) = std::env::var(PYTHON_VARIABLE)
        && !explicit.trim().is_empty()
    {
        return explicit;
    }
    let rel_venv = if cfg!(windows) {
        ["venv", "Scripts", "python.exe"]
    } else {
        ["venv", "bin", "python"]
    };
    let home_venv = home().join(rel_venv[0]).join(rel_venv[1]).join(rel_venv[2]);
    if home_venv.is_file() {
        return home_venv.display().to_string();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent().and_then(|dir| dir.parent())
    {
        let sibling_venv = parent.join(rel_venv[0]).join(rel_venv[1]).join(rel_venv[2]);
        if sibling_venv.is_file() {
            return sibling_venv.display().to_string();
        }
    }
    if cfg!(windows) {
        "python".to_owned()
    } else {
        "python3".to_owned()
    }
}

/// Resolves the bundled Forager Python `runtime/` directory if present on disk.
#[must_use]
pub fn resolve_runtime_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var(RUNTIME_DIR_VARIABLE)
        && !explicit.trim().is_empty()
    {
        let path = PathBuf::from(explicit);
        if path.is_dir() {
            return Some(path);
        }
    }
    let home_dir = home();
    for candidate in [
        home_dir.join("current").join("runtime"),
        home_dir.join("runtime"),
    ] {
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [
            dir.join("runtime"),
            dir.parent().map_or_else(PathBuf::new, |p| p.join("runtime")),
        ] {
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Applies managed `PYTHONPATH` enrichment to `cmd` when a bundled `runtime/` exists.
pub fn apply_runtime_env(cmd: &mut Command) -> &mut Command {
    if let Some(runtime_dir) = resolve_runtime_dir() {
        let mut paths = vec![runtime_dir];
        if let Some(existing) = std::env::var_os("PYTHONPATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PYTHONPATH", joined);
        }
    }
    cmd
}
