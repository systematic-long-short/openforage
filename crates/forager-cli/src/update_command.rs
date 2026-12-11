use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use forager_core::fs_util::{exe_name, set_executable};
use forager_app_core::release_verify;
use forager_core::pypi_upgrade;
use forager_core::python::resolve_python;
use forager_core::{daemon, supervisor};
use forager_types::{Exit, Failure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const RELEASE_URL_DEFAULT: &str =
    "https://api.github.com/repos/systematic-long-short/openforage/releases/latest";
const RELEASE_URL_VAR: &str = "FORAGER_RELEASE_URL";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const BIN_STEMS: [&str; 3] = ["forager", "forager-daemon", "forager-supervisor"];

struct StageDirGuard {
    path: PathBuf,
}

impl StageDirGuard {
    const fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl Drop for StageDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const SAFE_EXTRACT_SCRIPT: &str = r#"
import os, pathlib, sys, tarfile, zipfile
archive, dest = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
dest.mkdir(parents=True, exist_ok=True)
dest_resolved = dest.resolve()

def check_member(name):
    p = pathlib.PurePosixPath(name.replace("\\", "/"))
    if p.is_absolute() or ".." in p.parts:
        raise SystemExit(f"refusing unsafe archive path: {name}")
    target = (dest_resolved / pathlib.Path(*p.parts)).resolve()
    if target != dest_resolved and dest_resolved not in target.parents:
        raise SystemExit(f"refusing path escape: {name}")

if archive.name.endswith(".zip"):
    with zipfile.ZipFile(archive, "r") as zf:
        for info in zf.infolist():
            check_member(info.filename)
            if ((info.external_attr >> 16) & 0o170000) == 0o120000:
                raise SystemExit(f"refusing symlink in zip archive: {info.filename}")
        zf.extractall(dest_resolved)
else:
    with tarfile.open(archive, "r:gz") as tf:
        for member in tf.getmembers():
            if member.issym() or member.islnk():
                raise SystemExit(f"refusing symlink in archive: {member.name}")
            check_member(member.name)
        tf.extractall(dest_resolved)
"#;

#[derive(Args)]
pub struct UpdateArgs {
    /// Update even when no newer version is detected.
    #[arg(long)]
    force: bool,
    /// Put back the version the last update replaced.
    #[arg(long)]
    rollback: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Deserialize)]
struct ReleasePayload {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Serialize, Deserialize)]
struct PreviousRecord {
    version: String,
    binary_sha256: String,
    #[serde(default)]
    binaries: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    current_target: Option<String>,
    saved_at: String,
}

pub fn run(args: &UpdateArgs) -> Exit {
    let outcome = if args.rollback {
        rollback()
    } else {
        update(args.force)
    };
    match outcome {
        Ok(value) => {
            if args.json {
                println!("{value}");
            } else {
                println!("{}", format_text(&value));
            }
            Exit::Done
        }
        Err(failure) => crate::fail(&failure, args.json),
    }
}

fn format_text(value: &Value) -> String {
    let status = value["status"].as_str().unwrap_or("done");
    let from = value["forager"]["from"].as_str().unwrap_or(CURRENT_VERSION);
    let to = value["forager"]["to"].as_str().unwrap_or(CURRENT_VERSION);
    let lib = value["library"]["installed"]
        .as_str()
        .or_else(|| value["library"]["to"].as_str())
        .unwrap_or("not installed");
    format!("forager {status}: {from} -> {to} (library {lib})")
}

fn previous_dir() -> PathBuf {
    supervisor::home().join("previous")
}

fn rollback() -> Result<Value, Failure> {
    let prev = previous_dir();
    let meta_path = prev.join("release.json");
    if !meta_path.is_file() {
        return Err(Failure::new(
            "needs_action",
            "no previous Forager version is saved in ~/.forager/previous/",
        ));
    }
    let meta: PreviousRecord = serde_json::from_slice(
        &fs::read(&meta_path).map_err(|e| Failure::new("needs_action", &e.to_string()))?,
    )
    .map_err(|e| Failure::new("needs_action", &format!("cannot read previous release record: {e}")))?;

    let bin_dir = target_bin_dir()?;
    let mut restored_files = Vec::new();
    if meta.binaries.is_empty() {
        let primary = exe_name("forager");
        let backup = prev.join(&primary);
        let bytes = fs::read(&backup).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
        if hex_sha256(&bytes) != meta.binary_sha256 {
            return Err(Failure::new(
                "needs_action",
                "saved previous binary digest does not match release.json; rollback aborted",
            ));
        }
        restored_files.push((bin_dir.join(&primary), bytes));
    } else {
        for (name, expected) in &meta.binaries {
            let backup = prev.join("bin").join(name);
            let bytes =
                fs::read(&backup).map_err(|e| Failure::new("needs_action", &format!("{name}: {e}")))?;
            if hex_sha256(&bytes) != *expected {
                return Err(Failure::new(
                    "needs_action",
                    &format!("saved previous {name} digest mismatch; rollback aborted"),
                ));
            }
            restored_files.push((bin_dir.join(name), bytes));
        }
    }

    let (daemon_was_running, sup_was_running) = stop_running_services();
    for (dest, bytes) in &restored_files {
        replace_binary(dest, bytes)?;
    }
    let prev_runtime = prev.join("runtime");
    if let Some(target_str) = meta.current_target.as_deref() {
        let target_path = PathBuf::from(target_str);
        if target_path.is_dir() {
            let _ = swap_current_release(&target_path);
            let rt = target_path.join("runtime");
            if rt.is_dir() {
                let _ = refresh_venv_runtime(&rt);
            }
        } else if prev_runtime.is_dir() {
            let _ = refresh_venv_runtime(&prev_runtime);
        }
    } else if prev_runtime.is_dir() {
        let _ = refresh_venv_runtime(&prev_runtime);
    }
    let prev_cmd = prev.join("commands.json");
    if prev_cmd.is_file() {
        let _ = fs::copy(&prev_cmd, bin_dir.join("commands.json"));
    }
    if prev.join("tools.json").is_file() {
        let _ = fs::copy(prev.join("tools.json"), bin_dir.join("tools.json"));
    }
    restart_services(daemon_was_running, sup_was_running);

    Ok(json!({
        "status": "rolled_back",
        "forager": {"from": CURRENT_VERSION, "to": meta.version},
        "library": library_snapshot(),
    }))
}

fn update(force: bool) -> Result<Value, Failure> {
    let url = std::env::var(RELEASE_URL_VAR).unwrap_or_else(|_| RELEASE_URL_DEFAULT.to_owned());
    let release: ReleasePayload = ureq::get(&url)
        .set("User-Agent", "forager-updater")
        .call()
        .map_err(|e| Failure::new("server_unavailable", &format!("could not read release at {url}: {e}")))?
        .into_json()
        .map_err(|e| Failure::new("server_unavailable", &format!("release response is not JSON: {e}")))?;
    let target_ver = release.tag_name.trim_start_matches('v').to_owned();
    if !force && target_ver == CURRENT_VERSION {
        let lib = pypi_upgrade::ensure_current(None, false, true).unwrap_or_else(|_| library_snapshot());
        return Ok(json!({
            "status": "up_to_date",
            "forager": {"from": CURRENT_VERSION, "to": target_ver},
            "library": lib,
        }));
    }

    let (asset, observed, archive_bytes) = fetch_verified_archive(&release, &target_ver)?;

    let stage_root = supervisor::home()
        .join("releases")
        .join(format!("update-stage-{}", unix_now()));
    fs::create_dir_all(&stage_root).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    let _stage_guard = StageDirGuard::new(stage_root.clone());
    let archive_path = stage_root.join(&asset.name);
    fs::write(&archive_path, &archive_bytes)
        .map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    let extracted = stage_root.join("pkg");
    extract_archive(&archive_path, &extracted)?;

    for stem in BIN_STEMS {
        let bin_path = extracted.join("bin").join(exe_name(stem));
        if !bin_path.is_file() {
            let _ = fs::remove_dir_all(&stage_root);
            return Err(Failure::new(
                "needs_action",
                &format!("archive {} is missing bin/{}; update aborted", asset.name, exe_name(stem)),
            ));
        }
    }

    let bin_dir = target_bin_dir()?;
    backup_current_bundle(&bin_dir)?;

    let short_sha = &observed[..observed.len().min(12)];
    let release_dir = supervisor::home()
        .join("releases")
        .join(format!("{target_ver}-{short_sha}"));
    let _ = fs::remove_dir_all(&release_dir);
    copy_dir_all(&extracted, &release_dir)
        .map_err(|e| Failure::new("needs_action", &format!("failed to stage release dir: {e}")))?;
    swap_current_release(&release_dir)?;
    let _ = fs::remove_dir_all(supervisor::home().join("runtime"));

    let (daemon_was_running, sup_was_running) = stop_running_services();
    for stem in BIN_STEMS {
        let name = exe_name(stem);
        let bytes = fs::read(release_dir.join("bin").join(&name))
            .map_err(|e| Failure::new("needs_action", &e.to_string()))?;
        replace_binary(&bin_dir.join(&name), &bytes)?;
    }
    if release_dir.join("commands.json").is_file() {
        let _ = fs::copy(release_dir.join("commands.json"), bin_dir.join("commands.json"));
    }
    if release_dir.join("tools.json").is_file() {
        let _ = fs::copy(release_dir.join("tools.json"), bin_dir.join("tools.json"));
    }
    let release_runtime = release_dir.join("runtime");
    if release_runtime.is_dir() {
        let _ = refresh_venv_runtime(&release_runtime);
    }
    let _ = fs::remove_dir_all(&stage_root);

    let edits_replayed = replay_self_edits(&release_runtime);
    let lib = pypi_upgrade::ensure_current(None, false, true).unwrap_or_else(|_| library_snapshot());
    restart_services(daemon_was_running, sup_was_running);

    Ok(json!({
        "status": "updated",
        "signature_verified": true,
        "forager": {
            "from": CURRENT_VERSION,
            "to": target_ver,
            "archive_sha256": observed,
            "current": release_dir.display().to_string(),
        },
        "edits_replayed": edits_replayed,
        "library": lib,
    }))
}

fn fetch_verified_archive<'a>(
    release: &'a ReleasePayload,
    target_ver: &str,
) -> Result<(&'a ReleaseAsset, String, Vec<u8>), Failure> {
    let manifest_asset = release
        .assets
        .iter()
        .find(|item| item.name == "RELEASE-MANIFEST.json")
        .ok_or_else(|| {
            Failure::new(
                "needs_action",
                &format!(
                    "release {target_ver} is missing RELEASE-MANIFEST.json; refusing unsigned update"
                ),
            )
        })?;
    let sig_asset = release
        .assets
        .iter()
        .find(|item| item.name == "RELEASE-MANIFEST.json.sig")
        .ok_or_else(|| {
            Failure::new(
                "needs_action",
                &format!(
                    "release {target_ver} is missing RELEASE-MANIFEST.json.sig; refusing unsigned update"
                ),
            )
        })?;
    let verifying_key = release_verify::resolve_verifying_key()?;
    let manifest_bytes = download_bytes(&manifest_asset.browser_download_url)?;
    let sig_text = download_text(&sig_asset.browser_download_url)?;
    let manifest =
        release_verify::verify_signed_manifest(&manifest_bytes, &sig_text, &verifying_key)?;
    let target_key = release_verify::current_target_key();
    let signed_entry = manifest.artifacts.get(&target_key).ok_or_else(|| {
        Failure::new(
            "needs_action",
            &format!("signed manifest for {target_ver} has no artifact for {target_key}"),
        )
    })?;

    let asset_name = platform_archive_name();
    let asset = release
        .assets
        .iter()
        .find(|item| item.name == asset_name)
        .ok_or_else(|| {
            Failure::new(
                "needs_action",
                &format!("release {target_ver} has no archive named {asset_name}"),
            )
        })?;
    let sums_asset = release
        .assets
        .iter()
        .find(|item| item.name == "SHA256SUMS")
        .ok_or_else(|| {
            Failure::new(
                "needs_action",
                &format!("release {target_ver} is missing SHA256SUMS; refusing unverified update"),
            )
        })?;

    let sums_text = download_text(&sums_asset.browser_download_url)?;
    let expected = find_sha256(&sums_text, &asset.name).ok_or_else(|| {
        Failure::new(
            "needs_action",
            &format!("SHA256SUMS has no entry for {}", asset.name),
        )
    })?;
    let archive_bytes = download_bytes(&asset.browser_download_url)?;
    release_verify::verify_artifact_bytes(&archive_bytes, signed_entry)?;
    let observed = hex_sha256(&archive_bytes);
    if observed != expected {
        return Err(Failure::new(
            "needs_action",
            &format!(
                "SHA-256 mismatch for {}: expected {}, observed {}; nothing was replaced",
                asset.name, expected, observed
            ),
        ));
    }
    Ok((asset, observed, archive_bytes))
}

fn replay_self_edits(target_root: &Path) -> Value {
    let py = resolve_python();
    let mut cmd = Command::new(py);
    forager_core::python::apply_runtime_env(&mut cmd);
    let out = cmd
        .args([
            "-c",
            "import json, sys; from forager_skills.self_edit import replay_edits; print(json.dumps(replay_edits(sys.argv[1])))",
            &target_root.display().to_string(),
        ])
        .output();
    match out {
        Ok(res) if res.status.success() => serde_json::from_slice(&res.stdout)
            .unwrap_or_else(|_| json!({"replayed": [], "failed": []})),
        _ => json!({"replayed": [], "failed": []}),
    }
}

fn target_bin_dir() -> Result<PathBuf, Failure> {
    if let Ok(over) = std::env::var("FORAGER_UPDATE_TARGET")
        && !over.trim().is_empty()
    {
        let p = PathBuf::from(over);
        if p.is_dir() {
            return Ok(p);
        }
        return p
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| Failure::new("needs_action", "invalid FORAGER_UPDATE_TARGET"));
    }
    std::env::current_exe()
        .map_err(|e| Failure::new("needs_action", &e.to_string()))?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| Failure::new("needs_action", "cannot resolve executable directory"))
}

fn backup_current_bundle(bin_dir: &Path) -> Result<(), Failure> {
    let prev = previous_dir();
    let prev_bin = prev.join("bin");
    fs::create_dir_all(&prev_bin).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    let mut binaries = std::collections::BTreeMap::new();
    let mut primary_sha = String::new();
    for stem in BIN_STEMS {
        let name = exe_name(stem);
        let src = bin_dir.join(&name);
        if src.is_file() {
            let bytes = fs::read(&src).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
            let sha = hex_sha256(&bytes);
            if stem == "forager" {
                primary_sha.clone_from(&sha);
                let _ = fs::write(prev.join(&name), &bytes);
            }
            fs::write(prev_bin.join(&name), &bytes)
                .map_err(|e| Failure::new("needs_action", &e.to_string()))?;
            binaries.insert(name, sha);
        }
    }
    if bin_dir.join("commands.json").is_file() {
        let _ = fs::copy(bin_dir.join("commands.json"), prev.join("commands.json"));
    }
    if bin_dir.join("tools.json").is_file() {
        let _ = fs::copy(bin_dir.join("tools.json"), prev.join("tools.json"));
    }
    let current_link = supervisor::home().join("current");
    let current_target = fs::canonicalize(&current_link)
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.display().to_string());
    let cur_runtime = current_link.join("runtime");
    let fallback_runtime = supervisor::home().join("runtime");
    let src_runtime = if cur_runtime.is_dir() {
        Some(cur_runtime)
    } else if fallback_runtime.is_dir() {
        Some(fallback_runtime)
    } else {
        None
    };
    if let Some(rt) = src_runtime {
        let _ = fs::remove_dir_all(prev.join("runtime"));
        let _ = copy_dir_all(&rt, &prev.join("runtime"));
    }
    let rec = PreviousRecord {
        version: CURRENT_VERSION.to_owned(),
        binary_sha256: primary_sha,
        binaries,
        current_target,
        saved_at: unix_now(),
    };
    let encoded = serde_json::to_vec_pretty(&rec)
        .map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    fs::write(prev.join("release.json"), encoded)
        .map_err(|e| Failure::new("needs_action", &e.to_string()))
}

fn stop_running_services() -> (bool, bool) {
    let daemon_running = daemon::running().is_some();
    let sup_running = supervisor::running();
    if daemon_running {
        let _ = daemon::stop(true);
    }
    if sup_running {
        let _ = supervisor::stop();
    }
    (daemon_running, sup_running)
}

fn restart_services(restart_daemon: bool, restart_supervisor: bool) {
    if restart_supervisor {
        let _ = supervisor::ensure();
    }
    if restart_daemon {
        let _ = daemon::ensure();
    }
}

fn extract_archive(archive: &Path, dest: &Path) -> Result<(), Failure> {
    let python = resolve_python();
    let out = Command::new(&python)
        .args(["-c", SAFE_EXTRACT_SCRIPT])
        .arg(archive)
        .arg(dest)
        .output()
        .map_err(|e| Failure::new("needs_action", &format!("archive extraction failed: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(Failure::new(
        "needs_action",
        &format!("archive extraction refused: {}", stderr.trim()),
    ))
}

fn refresh_venv_runtime(runtime_dir: &Path) -> Result<(), Failure> {
    let python = resolve_python();
    let out = Command::new(&python)
        .args([
            "-m",
            "pip",
            "install",
            "--quiet",
            "--disable-pip-version-check",
            "--no-input",
            "--no-deps",
        ])
        .arg(runtime_dir)
        .output()
        .map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Failure::new(
            "needs_action",
            String::from_utf8_lossy(&out.stderr).trim(),
        ))
    }
}

fn replace_binary(target: &Path, bytes: &[u8]) -> Result<(), Failure> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    }
    let staged = target.with_extension("update.tmp");
    fs::write(&staged, bytes).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    set_executable(&staged).map_err(|e| Failure::new("needs_action", &e.to_string()))?;
    #[cfg(windows)]
    if target.exists() {
        let old = target.with_extension("update.old");
        let _ = fs::remove_file(&old);
        let _ = fs::rename(target, &old);
    }
    fs::rename(&staged, target).map_err(|e| Failure::new("needs_action", &e.to_string()))
}

fn swap_current_release(release_dir: &Path) -> Result<(), Failure> {
    let current = supervisor::home().join("current");
    #[cfg(unix)]
    {
        let tmp_link = supervisor::home().join(format!(".current.tmp.{}", std::process::id()));
        let _ = fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(release_dir, &tmp_link)
            .map_err(|e| Failure::new("needs_action", &format!("failed to symlink current: {e}")))?;
        if fs::rename(&tmp_link, &current).is_err() {
            let _ = fs::remove_dir_all(&current);
            let _ = fs::remove_file(&current);
            fs::rename(&tmp_link, &current).map_err(|e| {
                let _ = fs::remove_file(&tmp_link);
                Failure::new("needs_action", &format!("failed to swap current symlink: {e}"))
            })?;
        }
    }
    #[cfg(windows)]
    {
        let tmp_dir = supervisor::home().join(format!(".current.tmp.{}", std::process::id()));
        let old_dir = supervisor::home().join(format!(".current.old.{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        let _ = fs::remove_dir_all(&old_dir);
        copy_dir_all(release_dir, &tmp_dir)
            .map_err(|e| Failure::new("needs_action", &format!("failed to stage current dir: {e}")))?;
        if current.exists() {
            let _ = fs::rename(&current, &old_dir);
        }
        fs::rename(&tmp_dir, &current).map_err(|e| {
            let _ = fs::rename(&old_dir, &current);
            Failure::new("needs_action", &format!("failed to swap current dir: {e}"))
        })?;
        let _ = fs::remove_dir_all(&old_dir);
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn download_text(url: &str) -> Result<String, Failure> {
    ureq::get(url)
        .set("User-Agent", "forager-updater")
        .call()
        .map_err(|e| Failure::new("server_unavailable", &format!("download failed for {url}: {e}")))?
        .into_string()
        .map_err(|e| Failure::new("server_unavailable", &format!("unreadable text at {url}: {e}")))
}

fn download_bytes(url: &str) -> Result<Vec<u8>, Failure> {
    let reader = ureq::get(url)
        .set("User-Agent", "forager-updater")
        .call()
        .map_err(|e| Failure::new("server_unavailable", &format!("download failed for {url}: {e}")))?
        .into_reader();
    let mut out = Vec::new();
    reader
        .take(256 * 1024 * 1024)
        .read_to_end(&mut out)
        .map_err(|e| Failure::new("server_unavailable", &format!("download interrupted: {e}")))?;
    Ok(out)
}

fn find_sha256(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let digest = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if file == name && digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(digest.to_ascii_lowercase());
        }
    }
    None
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Canonical 5-OS release archive name matching `forager-release.yml`, `install.sh`, and `install.ps1`.
#[must_use]
pub fn platform_archive_name() -> String {
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    let ext = if os == "windows" { "zip" } else { "tar.gz" };
    format!("forager-{os}-{arch}.{ext}")
}

fn library_snapshot() -> Value {
    let py = resolve_python();
    let out = Command::new(py)
        .args(["-c", "import openforage; print(openforage.__version__)"])
        .output();
    match out {
        Ok(res) if res.status.success() => {
            let ver = String::from_utf8_lossy(&res.stdout).trim().to_owned();
            json!({"installed": ver, "compatible": true})
        }
        _ => json!({"installed": null, "compatible": false}),
    }
}

fn unix_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("{secs}")
}
