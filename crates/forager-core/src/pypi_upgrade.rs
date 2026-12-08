use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use forager_types::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::fs_util::FileLock;
use crate::python::{apply_runtime_env, resolve_python};
use crate::supervisor;

const PYPI_JSON_DEFAULT: &str = "https://pypi.org/pypi/openforage/json";
const PYPI_JSON_VAR: &str = "FORAGER_PYPI_JSON_URL";
const PYPI_INDEX_VAR: &str = "FORAGER_PYPI_INDEX_URL";
const MANIFEST_URL_DEFAULT: &str =
    "https://openforage.ai/.well-known/openforage-library-releases.json";
const MANIFEST_URL_VAR: &str = "FORAGER_LIBRARY_RELEASES_URL";
const MANIFEST_KEY_VAR: &str = "FORAGER_LIBRARY_RELEASE_KEY";
const COOLDOWN_SECS_VAR: &str = "FORAGER_LIBRARY_COOLDOWN_SECS";
const DEFAULT_COOLDOWN_SECS: u64 = 1800;
const LOCK_TIMEOUT: Duration = Duration::from_mins(1);
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const FORMAT: &str = "openforage-library-releases/1";
const DOMAIN: &[u8] = b"openforage:library-releases:v1\0";
const USED_CAPABILITIES: [&str; 10] = [
    "describe_reason",
    "earnings_ledger",
    "era_rules",
    "gate_mode",
    "poll_status",
    "register_without_invite",
    "registered_algorithms",
    "runtime_info",
    "thread_control",
    "thread_counts",
];

const RUNTIME_PROBE_SCRIPT: &str = r#"
import importlib, json, os, platform, sys
info = {
    "py_tag": f"cp{sys.version_info.major}{sys.version_info.minor}",
    "os_tag": "macos" if sys.platform == "darwin" else ("windows" if os.name == "nt" else "linux"),
    "arch_tag": "arm64" if platform.machine().lower() in ("arm64", "aarch64") else "x86_64",
    "version": None,
    "site_packages": None,
    "agent_api": None,
}
try:
    import openforage
    info["version"] = getattr(openforage, "__version__", None)
    pkg_file = getattr(openforage, "__file__", None)
    if pkg_file:
        info["site_packages"] = os.path.dirname(os.path.dirname(os.path.abspath(pkg_file)))
    try:
        from openforage.runtime import agent_api
        info["agent_api"] = agent_api()
    except ImportError:
        pass
except Exception as exc:
    info["import_error"] = f"{type(exc).__name__}: {exc}"
print(json.dumps(info))
"#;

const SMOKE_PROBE_SCRIPT: &str = r#"
import importlib, json, sys
expected = sys.argv[1]
import openforage
ver = getattr(openforage, "__version__", None)
if ver != expected:
    raise SystemExit(f"version mismatch: expected {expected}, got {ver}")
try:
    from openforage.runtime import agent_api
    api = agent_api()
except ImportError:
    api = None
import forager_runtime.kernel
from forager_skills import doctor
rt = doctor._runtime()
if rt.get("status") != "ok":
    raise SystemExit(f"doctor runtime check failed: {rt}")
bg = importlib.import_module("openforage.background")
if not callable(getattr(bg, "status", None)):
    raise SystemExit("openforage.background.status is missing or not callable")
status_phase = "unconfigured"
try:
    st = bg.status()
    if not isinstance(st, dict):
        raise SystemExit(f"openforage.background.status returned non-dict: {type(st)}")
    status_phase = str(st.get("phase", "ok"))
except Exception as exc:
    if type(exc).__name__ != "SettingsError":
        raise
print(json.dumps({"ok": True, "version": ver, "agent_api": api, "status_checked": True, "status_phase": status_phase}))
"#;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pep440Version {
    epoch: u64,
    release: Vec<u64>,
    pre: Option<(u8, u64)>,
    post: Option<u64>,
    dev: Option<u64>,
}

impl Pep440Version {
    /// Parses a PEP 440 version string (`[epoch!]N(.N)*[{a|b|rc}N][.postN][.devN][+local]`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches('v').trim_start_matches('V');
        if trimmed.is_empty() {
            return None;
        }
        let main = trimmed.split('+').next()?.to_ascii_lowercase();
        let (epoch, rest) = match main.split_once('!') {
            Some((ep, after)) => (ep.parse::<u64>().ok()?, after),
            None => (0, main.as_str()),
        };
        let (rel_part, suffix) = split_release_and_suffix(rest);
        let mut release = Vec::new();
        for seg in rel_part.split('.') {
            if seg.is_empty() {
                return None;
            }
            release.push(seg.parse::<u64>().ok()?);
        }
        if release.is_empty() {
            return None;
        }
        let (pre, post, dev) = parse_suffix(suffix)?;
        Some(Self {
            epoch,
            release,
            pre,
            post,
            dev,
        })
    }

    /// Returns `true` when this version is a prerelease or dev build (`a`, `b`, `rc`, `.dev`).
    #[must_use]
    pub const fn is_prerelease(&self) -> bool {
        self.pre.is_some() || self.dev.is_some()
    }

    fn normalized_release(&self) -> &[u64] {
        let mut end = self.release.len();
        while end > 1 && self.release[end - 1] == 0 {
            end -= 1;
        }
        &self.release[..end]
    }
}

impl Ord for Pep440Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.epoch
            .cmp(&other.epoch)
            .then_with(|| self.normalized_release().cmp(other.normalized_release()))
            .then_with(|| phase_key(self).cmp(&phase_key(other)))
    }
}

impl PartialOrd for Pep440Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn phase_key(v: &Pep440Version) -> (u8, u8, u64, u8, u64, u8, u64) {
    // PEP 440 ordering: final.dev < a < b < rc < final < post
    match (v.pre, v.post, v.dev) {
        (None, None, Some(d)) => (0, 0, 0, 0, 0, 0, d),
        (Some((kind, num)), post, dev) => (
            1,
            kind,
            num,
            u8::from(post.is_some()),
            post.unwrap_or(0),
            u8::from(dev.is_none()),
            dev.unwrap_or(0),
        ),
        (None, None, None) => (2, 0, 0, 0, 0, 1, 0),
        (None, Some(p), dev) => (3, 0, 0, 1, p, u8::from(dev.is_none()), dev.unwrap_or(0)),
    }
}

fn split_release_and_suffix(rest: &str) -> (&str, &str) {
    let bytes = rest.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        let b = bytes[idx];
        let is_dot_digit = b == b'.' && idx + 1 < bytes.len() && bytes[idx + 1].is_ascii_digit();
        if b.is_ascii_digit() || is_dot_digit {
            idx += 1;
        } else {
            break;
        }
    }
    (&rest[..idx], &rest[idx..])
}

#[allow(clippy::type_complexity)]
fn parse_suffix(mut suffix: &str) -> Option<(Option<(u8, u64)>, Option<u64>, Option<u64>)> {
    let mut pre = None;
    let mut post = None;
    let mut dev = None;
    while !suffix.is_empty() {
        suffix = suffix.trim_start_matches(['.', '-', '_']);
        if let Some((kind, num, tail)) = take_pre(suffix) {
            if pre.is_some() {
                return None;
            }
            pre = Some((kind, num));
            suffix = tail;
        } else if let Some((num, tail)) = take_tag(suffix, &["post", "rev", "r"]) {
            if post.is_some() {
                return None;
            }
            post = Some(num);
            suffix = tail;
        } else if let Some((num, tail)) = take_tag(suffix, &["dev"]) {
            if dev.is_some() {
                return None;
            }
            dev = Some(num);
            suffix = tail;
        } else {
            return None;
        }
    }
    Some((pre, post, dev))
}

fn take_pre(input: &str) -> Option<(u8, u64, &str)> {
    for (prefix, kind) in [
        ("alpha", 0_u8),
        ("beta", 1_u8),
        ("preview", 2_u8),
        ("pre", 2_u8),
        ("rc", 2_u8),
        ("a", 0_u8),
        ("b", 1_u8),
        ("c", 2_u8),
    ] {
        if let Some(after) = input.strip_prefix(prefix) {
            let trimmed = after.trim_start_matches(['.', '-', '_']);
            let (num, tail) = take_digits(trimmed);
            return Some((kind, num.unwrap_or(0), tail));
        }
    }
    None
}

fn take_tag<'a>(input: &'a str, prefixes: &[&str]) -> Option<(u64, &'a str)> {
    for prefix in prefixes {
        if let Some(after) = input.strip_prefix(prefix) {
            let trimmed = after.trim_start_matches(['.', '-', '_']);
            let (num, tail) = take_digits(trimmed);
            return Some((num.unwrap_or(0), tail));
        }
    }
    None
}

fn take_digits(input: &str) -> (Option<u64>, &str) {
    let end = input
        .bytes()
        .take_while(u8::is_ascii_digit)
        .count();
    if end == 0 {
        return (None, input);
    }
    let num = input[..end].parse::<u64>().ok();
    (num, &input[end..])
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LibraryState {
    #[serde(default)]
    pub pinned: Option<String>,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub failed_versions: BTreeMap<String, FailedVersion>,
    #[serde(default)]
    pub last_check_unix: Option<u64>,
    #[serde(default)]
    pub last_upgrade_unix: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FailedVersion {
    pub failed_at_unix: u64,
    pub until_unix: u64,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize)]
struct UpgradeTrigger {
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Clone, Debug)]
struct CandidateRelease {
    version: String,
    parsed: Pep440Version,
    hashes: Vec<String>,
    source: &'static str,
}

#[derive(Clone, Debug)]
struct RuntimeInfo {
    version: Option<String>,
    site_packages: Option<PathBuf>,
    agent_api: Value,
    py_tag: String,
    os_tag: String,
    arch_tag: String,
    import_error: Option<String>,
}

#[derive(Deserialize)]
struct SignedManifest {
    format: String,
    key_id: String,
    manifest_b64url: String,
    signature_b64url: String,
}

#[derive(Deserialize)]
struct VerifiedManifest {
    min_accepted: String,
    releases: Vec<ManifestRelease>,
}

#[derive(Deserialize)]
struct ManifestRelease {
    version: String,
    accepted: bool,
    wheels: Vec<ManifestWheel>,
}

#[derive(Deserialize)]
struct ManifestWheel {
    sha256: String,
}

fn failure(kind: &'static str, message: impl Into<String>) -> Failure {
    Failure::new(kind, &message.into())
}

/// Returns current library status combining runtime probe, `PyPI` discovery, optional signed manifest, and deprecation triggers.
///
/// # Errors
///
/// Returns a [`Failure`] if the Python runtime cannot be probed.
pub fn status() -> Result<Value, Failure> {
    let runtime = probe_runtime()?;
    let mut state = read_state();
    let trigger = read_trigger();
    let manifest = read_signed_manifest_optional();
    let pypi = discover_pypi_releases(&runtime);
    state.last_check_unix = Some(unix_now());
    let _ = write_state(&state);
    Ok(build_status_report(
        &runtime,
        &state,
        trigger.as_ref(),
        manifest.as_ref(),
        pypi.as_ref(),
    ))
}

/// Ensures the installed `openforage` library is up-to-date and non-deprecated.
///
/// When `auto` is `true`, network/`PyPI` unavailability returns a non-fatal JSON status instead of blocking startup.
///
/// # Errors
///
/// Returns a [`Failure`] on hard runtime/rollback failures or explicit user-requested updates that fail to reach `PyPI`.
pub fn ensure_current(pin: Option<&str>, force: bool, auto: bool) -> Result<Value, Failure> {
    let started = Instant::now();
    let lock_path = supervisor::home().join("run").join("library-upgrade.lock");
    let _lock = FileLock::acquire(&lock_path, LOCK_TIMEOUT)
        .map_err(|err| failure("needs_action", format!("library upgrade lock busy: {err}")))?;

    let runtime = probe_runtime()?;
    let mut state = read_state();
    let trigger = read_trigger();
    let manifest = read_signed_manifest_optional();
    let pypi_res = discover_pypi_releases(&runtime);
    state.last_check_unix = Some(unix_now());

    let releases = match pypi_res {
        Ok(list) => list,
        Err(err) => {
            let _ = write_state(&state);
            if auto {
                return Ok(json!({
                    "status": "check_unavailable",
                    "installed": runtime.version,
                    "reason": err.message,
                }));
            }
            return Err(err);
        }
    };

    let min_required = effective_min_version(trigger.as_ref(), manifest.as_ref());
    let latest = releases.last().cloned();
    let installed_ver = runtime.version.as_deref().and_then(Pep440Version::parse);
    let deprecated = is_deprecated(
        installed_ver.as_ref(),
        min_required.as_ref(),
        trigger.as_ref(),
        latest.as_ref(),
    );

    let candidate = select_target_candidate(
        pin,
        deprecated,
        &state,
        &releases,
        manifest.as_ref(),
        latest.as_ref(),
    )?;

    if !force
        && runtime.version.as_deref() == Some(candidate.version.as_str())
        && runtime.import_error.is_none()
    {
        if let Some(p) = pin {
            state.pinned = Some(p.to_owned());
        }
        let _ = write_state(&state);
        clear_trigger_file();
        return Ok(json!({
            "status": "up_to_date",
            "installed": runtime.version,
            "latest_pypi": latest.as_ref().map(|c| c.version.as_str()),
            "min_required": min_required.as_ref().map(|(s, _)| s.as_str()),
            "deprecated": false,
            "mode": state.pinned.as_ref().map_or("auto", |_| "pinned"),
            "duration_ms": elapsed_ms(started),
        }));
    }

    if !force
        && let Some(failed) = state.failed_versions.get(&candidate.version)
        && unix_now() < failed.until_unix
    {
        let _ = write_state(&state);
        return Ok(json!({
            "status": "cooldown_skipped",
            "installed": runtime.version,
            "skipped_version": candidate.version,
            "cooldown_until_unix": failed.until_unix,
            "reason": failed.reason,
        }));
    }

    apply_upgrade_with_rollback(&runtime, &mut state, &candidate, pin, deprecated, started)
}

fn select_target_candidate(
    pin: Option<&str>,
    deprecated: bool,
    state: &LibraryState,
    releases: &[CandidateRelease],
    manifest: Option<&VerifiedManifest>,
    latest: Option<&CandidateRelease>,
) -> Result<CandidateRelease, Failure> {
    let desired = if let Some(explicit) = pin {
        Some(explicit.to_owned())
    } else if !deprecated && state.pinned.is_some() {
        state.pinned.clone()
    } else {
        latest.map(|c| c.version.clone())
    };
    let Some(target_ver) = desired else {
        let _ = write_state(state);
        return Err(failure(
            "needs_action",
            "no compatible openforage wheel found for this platform and Python version",
        ));
    };
    releases
        .iter()
        .find(|item| item.version == target_ver)
        .cloned()
        .or_else(|| {
            manifest.and_then(|m| {
                m.releases
                    .iter()
                    .find(|r| r.version == target_ver && r.accepted)
                    .and_then(|r| {
                        Some(CandidateRelease {
                            version: r.version.clone(),
                            parsed: Pep440Version::parse(&r.version)?,
                            hashes: r.wheels.iter().map(|w| w.sha256.clone()).collect(),
                            source: "signed_manifest",
                        })
                    })
            })
        })
        .ok_or_else(|| {
            failure(
                "bad_input",
                format!("openforage {target_ver} is not available as a compatible non-yanked wheel"),
            )
        })
}

fn apply_upgrade_with_rollback(
    runtime: &RuntimeInfo,
    state: &mut LibraryState,
    candidate: &CandidateRelease,
    pin: Option<&str>,
    deprecated: bool,
    started: Instant,
) -> Result<Value, Failure> {
    let prev_version = runtime.version.clone();
    let backup_dir = match (&prev_version, &runtime.site_packages) {
        (Some(prev), Some(site)) => Some(backup_installed_package(site, prev)?),
        _ => None,
    };

    let quiesced_engine = quiesce_running_engine();
    let install_result = match install_wheel(candidate, prev_version.is_some(), true)
        .and_then(|()| run_smoke_probe(&candidate.version))
    {
        Ok(val) => Ok(val),
        Err(first_err)
            if prev_version.is_some()
                && std::env::var(PYPI_INDEX_VAR)
                    .ok()
                    .is_none_or(|v| v.trim().is_empty())
                && first_err.message.contains("ModuleNotFoundError") =>
        {
            install_wheel(candidate, false, false)
                .and_then(|()| run_smoke_probe(&candidate.version))
        }
        Err(err) => Err(err),
    };

    match install_result {
        Ok(probe_json) => {
            if let Some(p) = pin {
                state.pinned = Some(p.to_owned());
            } else if deprecated {
                state.pinned = None;
            }
            if let Some(prev) = prev_version.as_ref().filter(|v| v.as_str() != candidate.version) {
                state.previous = Some(prev.clone());
            }
            state.failed_versions.remove(&candidate.version);
            state.last_upgrade_unix = Some(unix_now());
            write_state(state)?;
            clear_trigger_file();
            if let Some(quiesced) = quiesced_engine.as_ref() {
                resume_engine(quiesced);
            }
            Ok(json!({
                "status": "upgraded",
                "from": prev_version,
                "to": candidate.version,
                "source": candidate.source,
                "deprecated_trigger": deprecated,
                "quiesced": quiesced_engine.is_some(),
                "status_checked": probe_json["status_checked"],
                "agent_api": probe_json["agent_api"],
                "duration_ms": elapsed_ms(started),
            }))
        }
        Err(upgrade_err) => {
            let cooldown_until = unix_now().saturating_add(cooldown_secs());
            state.failed_versions.insert(
                candidate.version.clone(),
                FailedVersion {
                    failed_at_unix: unix_now(),
                    until_unix: cooldown_until,
                    reason: upgrade_err.message.clone(),
                },
            );
            let mut restored = None;
            if let (Some(prev), Some(site), Some(backup)) =
                (&prev_version, &runtime.site_packages, &backup_dir)
                && restore_installed_package(site, backup).is_ok()
                && run_smoke_probe(prev).is_ok()
            {
                restored = Some(prev.clone());
            }
            let _ = write_state(state);
            if let Some(quiesced) = quiesced_engine.as_ref() {
                resume_engine(quiesced);
            }
            if let Some(restored_ver) = restored {
                return Ok(json!({
                    "status": "rolled_back",
                    "attempted": candidate.version,
                    "restored": restored_ver,
                    "quiesced": quiesced_engine.is_some(),
                    "cooldown_until_unix": cooldown_until,
                    "reason": upgrade_err.message,
                    "duration_ms": elapsed_ms(started),
                }));
            }
            Err(upgrade_err)
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Removes any library pin and immediately upgrades to the newest compatible `PyPI` release.
///
/// # Errors
///
/// Returns any [`Failure`] from writing state or running the upgrade.
pub fn unpin() -> Result<Value, Failure> {
    let mut state = read_state();
    state.pinned = None;
    write_state(&state)?;
    ensure_current(None, false, false)
}

/// Restores the previously recorded library version (using local backup first, else `PyPI`) and pins it.
///
/// # Errors
///
/// Returns a [`Failure`] if no earlier version is recorded or restoration fails.
pub fn rollback() -> Result<Value, Failure> {
    let state = read_state();
    let Some(previous) = state.previous.clone() else {
        return Err(failure("bad_input", "no earlier library version is recorded"));
    };
    let runtime = probe_runtime()?;
    let backup = backup_root().join(&previous);
    if backup.is_dir()
        && let Some(site) = runtime.site_packages.as_ref()
    {
        let lock_path = supervisor::home().join("run").join("library-upgrade.lock");
        let _lock = FileLock::acquire(&lock_path, LOCK_TIMEOUT)
            .map_err(|err| failure("needs_action", format!("library upgrade lock busy: {err}")))?;
        let quiesced = quiesce_running_engine();
        restore_installed_package(site, &backup)?;
        run_smoke_probe(&previous)?;
        let mut next = state;
        next.pinned = Some(previous.clone());
        write_state(&next)?;
        if let Some(ref engine) = quiesced {
            resume_engine(engine);
        }
        return Ok(json!({
            "status": "rolled_back",
            "from": runtime.version,
            "to": previous,
            "mode": "pinned",
            "source": "local_backup",
        }));
    }
    ensure_current(Some(&previous), true, false)
}

/// Returns `true` when the server deprecation trigger file exists.
#[must_use]
pub fn has_upgrade_trigger() -> bool {
    trigger_path().is_file()
}

fn build_status_report(
    runtime: &RuntimeInfo,
    state: &LibraryState,
    trigger: Option<&UpgradeTrigger>,
    manifest: Option<&VerifiedManifest>,
    pypi: Result<&Vec<CandidateRelease>, &Failure>,
) -> Value {
    let latest = pypi.ok().and_then(|list| list.last());
    let min_required = effective_min_version(trigger, manifest);
    let installed_ver = runtime.version.as_deref().and_then(Pep440Version::parse);
    let deprecated = is_deprecated(installed_ver.as_ref(), min_required.as_ref(), trigger, latest);
    let update_available = match (installed_ver.as_ref(), latest) {
        (Some(inst), Some(lat)) => *inst < lat.parsed,
        (None, Some(_)) => true,
        _ => false,
    };
    json!({
        "installed": runtime.version,
        "latest_pypi": latest.map(|c| c.version.as_str()),
        "newest_accepted": latest.map(|c| c.version.as_str()),
        "min_accepted": min_required.as_ref().map(|(s, _)| s.as_str()),
        "deprecated": deprecated,
        "update_available": update_available,
        "mode": state.pinned.as_ref().map_or("auto", |_| "pinned"),
        "pinned": state.pinned,
        "previous": state.previous,
        "agent_api": runtime.agent_api["version"],
        "missing_capabilities": missing_capabilities(&runtime.agent_api),
        "failed_versions": state.failed_versions,
        "last_check_unix": state.last_check_unix,
        "last_upgrade_unix": state.last_upgrade_unix,
        "pypi_error": pypi.err().map(|e| e.message.as_str()),
    })
}

fn missing_capabilities(agent_api: &Value) -> Vec<&'static str> {
    let present = agent_api["capabilities"].as_array();
    USED_CAPABILITIES
        .into_iter()
        .filter(|name| !present.is_some_and(|list| list.iter().any(|item| item == name)))
        .collect()
}

fn effective_min_version(
    trigger: Option<&UpgradeTrigger>,
    manifest: Option<&VerifiedManifest>,
) -> Option<(String, Pep440Version)> {
    let mut best: Option<(String, Pep440Version)> = None;
    for candidate in [
        trigger.and_then(|t| t.min_version.as_deref()),
        manifest.map(|m| m.min_accepted.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(parsed) = Pep440Version::parse(candidate) {
            let replace = best.as_ref().is_none_or(|(_, cur)| parsed > *cur);
            if replace {
                best = Some((candidate.to_owned(), parsed));
            }
        }
    }
    best
}

fn is_deprecated(
    installed: Option<&Pep440Version>,
    min_required: Option<&(String, Pep440Version)>,
    trigger: Option<&UpgradeTrigger>,
    latest: Option<&CandidateRelease>,
) -> bool {
    let Some(inst) = installed else {
        return true;
    };
    if let Some((_, min_ver)) = min_required
        && *inst < *min_ver
    {
        return true;
    }
    trigger.is_some_and(|t| t.reason.as_deref() == Some("http_426_upgrade_required"))
        && latest.is_some_and(|lat| *inst < lat.parsed)
}

fn probe_runtime() -> Result<RuntimeInfo, Failure> {
    let python = resolve_python();
    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    let output = cmd
        .args(["-c", RUNTIME_PROBE_SCRIPT])
        .output()
        .map_err(|err| failure("needs_action", format!("Python runtime could not run ({python}): {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(failure(
            "needs_action",
            format!("Python runtime probe failed: {}", stderr.trim()),
        ));
    }
    let val: Value = serde_json::from_slice(&output.stdout).map_err(|err| {
        failure(
            "needs_action",
            format!("Python runtime probe returned invalid JSON: {err}"),
        )
    })?;
    Ok(RuntimeInfo {
        version: val["version"].as_str().map(str::to_owned),
        site_packages: val["site_packages"].as_str().map(PathBuf::from),
        agent_api: val["agent_api"].clone(),
        py_tag: val["py_tag"].as_str().unwrap_or("cp312").to_owned(),
        os_tag: val["os_tag"].as_str().unwrap_or("linux").to_owned(),
        arch_tag: val["arch_tag"].as_str().unwrap_or("x86_64").to_owned(),
        import_error: val["import_error"].as_str().map(str::to_owned),
    })
}

fn run_smoke_probe(expected_version: &str) -> Result<Value, Failure> {
    let python = resolve_python();
    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    let output = cmd
        .args(["-c", SMOKE_PROBE_SCRIPT, expected_version])
        .output()
        .map_err(|err| failure("needs_action", format!("smoke probe failed to launch: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(failure(
            "needs_action",
            format!("post-upgrade smoke probe failed for openforage {expected_version}: {}", stderr.trim()),
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|err| {
        failure(
            "needs_action",
            format!("post-upgrade smoke probe returned invalid JSON: {err}"),
        )
    })
}

fn discover_pypi_releases(runtime: &RuntimeInfo) -> Result<Vec<CandidateRelease>, Failure> {
    if let Ok(index_url) = std::env::var(PYPI_INDEX_VAR)
        && !index_url.trim().is_empty()
    {
        return discover_from_simple_index(index_url.trim(), runtime);
    }
    let url = std::env::var(PYPI_JSON_VAR).unwrap_or_else(|_| PYPI_JSON_DEFAULT.to_owned());
    discover_from_pypi_json(&url, runtime)
}

fn discover_from_pypi_json(url: &str, runtime: &RuntimeInfo) -> Result<Vec<CandidateRelease>, Failure> {
    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
    let body: Value = agent
        .get(url)
        .set("User-Agent", "forager-library-updater/1.0")
        .call()
        .map_err(|err| failure("server_unavailable", format!("PyPI query failed ({url}): {err}")))?
        .into_json()
        .map_err(|err| failure("server_unavailable", format!("PyPI returned invalid JSON: {err}")))?;

    let releases = body["releases"].as_object().ok_or_else(|| {
        failure("server_unavailable", "PyPI JSON response has no releases object")
    })?;

    let mut out = Vec::new();
    for (ver_str, files_val) in releases {
        let Some(parsed) = Pep440Version::parse(ver_str) else {
            continue;
        };
        if parsed.is_prerelease() {
            continue;
        }
        let Some(files) = files_val.as_array() else {
            continue;
        };
        let mut hashes = Vec::new();
        let mut compatible = false;
        for file in files {
            if file["packagetype"].as_str() != Some("bdist_wheel") {
                continue;
            }
            if file["yanked"].as_bool() == Some(true) {
                continue;
            }
            let Some(filename) = file["filename"].as_str() else {
                continue;
            };
            if wheel_matches_platform(filename, &runtime.py_tag, &runtime.os_tag, &runtime.arch_tag) {
                compatible = true;
            }
            if let Some(sha) = file["digests"]["sha256"].as_str()
                && sha.len() == 64
            {
                hashes.push(sha.to_ascii_lowercase());
            }
        }
        if compatible {
            out.push(CandidateRelease {
                version: ver_str.clone(),
                parsed,
                hashes,
                source: "pypi_json",
            });
        }
    }
    out.sort_by(|a, b| a.parsed.cmp(&b.parsed));
    Ok(out)
}

fn discover_from_simple_index(
    index_url: &str,
    runtime: &RuntimeInfo,
) -> Result<Vec<CandidateRelease>, Failure> {
    let base = index_url.trim_end_matches('/');
    let url = format!("{base}/openforage/");
    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
    let resp = agent
        .get(&url)
        .set("User-Agent", "forager-library-updater/1.0")
        .set("Accept", "application/vnd.pypi.simple.v1+json, text/html;q=0.9")
        .call()
        .map_err(|err| failure("server_unavailable", format!("PEP 503 index query failed ({url}): {err}")))?;
    let content_type = resp.content_type().to_ascii_lowercase();
    let text = resp
        .into_string()
        .map_err(|err| failure("server_unavailable", format!("PEP 503 response unreadable: {err}")))?;

    let entries = if content_type.contains("json") || text.trim_start().starts_with('{') {
        parse_pep691_json(&text)?
    } else {
        parse_pep503_html(&text)
    };

    let mut by_ver: BTreeMap<String, (Pep440Version, Vec<String>)> = BTreeMap::new();
    for (filename, sha256, yanked) in entries {
        if yanked || !is_wheel_filename(&filename) {
            continue;
        }
        if !wheel_matches_platform(&filename, &runtime.py_tag, &runtime.os_tag, &runtime.arch_tag) {
            continue;
        }
        let Some(ver_str) = wheel_version(&filename) else {
            continue;
        };
        let Some(parsed) = Pep440Version::parse(&ver_str) else {
            continue;
        };
        if parsed.is_prerelease() {
            continue;
        }
        let entry = by_ver
            .entry(ver_str)
            .or_insert_with(|| (parsed, Vec::new()));
        if let Some(sha) = sha256 {
            entry.1.push(sha);
        }
    }

    let mut out: Vec<CandidateRelease> = by_ver
        .into_iter()
        .map(|(version, (parsed, hashes))| CandidateRelease {
            version,
            parsed,
            hashes,
            source: "pep503_index",
        })
        .collect();
    out.sort_by(|a, b| a.parsed.cmp(&b.parsed));
    Ok(out)
}

fn parse_pep691_json(text: &str) -> Result<Vec<(String, Option<String>, bool)>, Failure> {
    let val: Value = serde_json::from_str(text)
        .map_err(|err| failure("server_unavailable", format!("PEP 691 index JSON invalid: {err}")))?;
    let mut out = Vec::new();
    if let Some(files) = val["files"].as_array() {
        for file in files {
            let Some(name) = file["filename"].as_str() else {
                continue;
            };
            let yanked = match &file["yanked"] {
                Value::Bool(b) => *b,
                Value::String(s) => !s.is_empty(),
                _ => false,
            };
            let sha = file["hashes"]["sha256"]
                .as_str()
                .filter(|s| s.len() == 64)
                .map(str::to_ascii_lowercase);
            out.push((name.to_owned(), sha, yanked));
        }
    }
    Ok(out)
}

fn parse_pep503_html(html: &str) -> Vec<(String, Option<String>, bool)> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(rel_start) = lower[cursor..].find("<a ") {
        let start = cursor + rel_start;
        let Some(rel_end) = lower[start..].find("</a>") else {
            break;
        };
        let end = start + rel_end;
        let snippet = &html[start..end];
        let snippet_lower = &lower[start..end];
        cursor = end + 4;
        let Some(tag_close) = snippet.find('>') else {
            continue;
        };
        let open_tag = &snippet[..tag_close];
        let open_lower = &snippet_lower[..tag_close];
        let yanked = open_lower.contains("data-yanked");
        let href = extract_attr(open_tag, "href").unwrap_or_default();
        let sha = href
            .split("#sha256=")
            .nth(1)
            .map(|rest| rest.chars().take_while(char::is_ascii_hexdigit).collect::<String>())
            .filter(|s| s.len() == 64)
            .map(|s| s.to_ascii_lowercase());
        let text_name = snippet[tag_close + 1..].trim();
        let filename = if is_wheel_filename(text_name) {
            text_name.to_owned()
        } else {
            href.split('#')
                .next()
                .unwrap_or("")
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_owned()
        };
        if !filename.is_empty() {
            out.push((filename, sha, yanked));
        }
    }
    out
}

fn extract_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{name}=");
    let pos = lower.find(&needle)? + needle.len();
    let rest = tag[pos..].trim_start();
    if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split('"').next().map(str::to_owned)
    } else if let Some(quoted) = rest.strip_prefix('\'') {
        quoted.split('\'').next().map(str::to_owned)
    } else {
        rest.split_whitespace().next().map(str::to_owned)
    }
}

fn is_wheel_filename(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("whl"))
}

fn wheel_version(filename: &str) -> Option<String> {
    let stem = filename.strip_suffix(".whl")?;
    let mut parts = stem.split('-');
    let _dist = parts.next()?;
    let ver = parts.next()?;
    (!ver.is_empty()).then(|| ver.to_owned())
}

fn wheel_matches_platform(filename: &str, py_tag: &str, os_tag: &str, arch_tag: &str) -> bool {
    let Some(stem) = filename.strip_suffix(".whl") else {
        return false;
    };
    let parts: Vec<&str> = stem.split('-').collect();
    if parts.len() < 5 {
        return false;
    }
    let py_part = parts[parts.len() - 3];
    let plat_part = parts[parts.len() - 1];
    let py_ok = py_part.split('.').any(|tag| {
        tag == py_tag || tag == "py3" || tag == "py2.py3" || tag == "cp3" || tag == "abi3"
    });
    if !py_ok {
        return false;
    }
    if plat_part == "any" {
        return true;
    }
    match (os_tag, arch_tag) {
        ("linux", "x86_64") => plat_part.contains("linux") && plat_part.contains("x86_64"),
        ("linux", "arm64") => {
            plat_part.contains("linux")
                && (plat_part.contains("aarch64") || plat_part.contains("arm64"))
        }
        ("macos", "arm64") => {
            plat_part.contains("macosx")
                && (plat_part.contains("arm64") || plat_part.contains("universal2"))
        }
        ("macos", "x86_64") => {
            plat_part.contains("macosx")
                && (plat_part.contains("x86_64") || plat_part.contains("universal2"))
        }
        ("windows", "x86_64") => plat_part.contains("win_amd64"),
        _ => false,
    }
}

fn install_wheel(
    candidate: &CandidateRelease,
    no_deps: bool,
    enforce_hashes: bool,
) -> Result<(), Failure> {
    let python = resolve_python();
    let custom_index = std::env::var(PYPI_INDEX_VAR)
        .ok()
        .filter(|val| !val.trim().is_empty());

    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    cmd.args([
        "-m",
        "pip",
        "install",
        "--quiet",
        "--disable-pip-version-check",
        "--no-input",
        "--no-cache-dir",
        "--only-binary=:all:",
    ]);

    if let Some(index_url) = custom_index.as_deref() {
        cmd.args(["--index-url", index_url]);
    }
    if no_deps {
        cmd.args(["--no-deps", "--force-reinstall"]);
    }

    let req_file = supervisor::home().join("run").join("library-requirement.txt");
    if enforce_hashes && !candidate.hashes.is_empty() && no_deps {
        let hashes: Vec<String> = candidate
            .hashes
            .iter()
            .map(|h| format!("--hash=sha256:{h}"))
            .collect();
        let req = format!("openforage=={} {}\n", candidate.version, hashes.join(" "));
        if let Some(parent) = req_file.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&req_file, req)
            .map_err(|err| failure("needs_action", format!("{}: {err}", req_file.display())))?;
        cmd.args(["--require-hashes", "-r"]).arg(&req_file);
    } else {
        cmd.arg(format!("openforage=={}", candidate.version));
    }

    let output = cmd
        .output()
        .map_err(|err| failure("needs_action", format!("pip could not run: {err}")))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(failure(
        "needs_action",
        format!(
            "pip install openforage=={} failed: {}",
            candidate.version,
            stderr.trim()
        ),
    ))
}

fn backup_root() -> PathBuf {
    supervisor::home().join("previous").join("library")
}

fn backup_installed_package(site_packages: &Path, version: &str) -> Result<PathBuf, Failure> {
    let dest = backup_root().join(version);
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest)
        .map_err(|err| failure("needs_action", format!("backup dir failed: {err}")))?;
    for entry in matching_site_entries(site_packages)? {
        let name = entry
            .file_name()
            .ok_or_else(|| failure("needs_action", "invalid package entry name"))?;
        copy_recursive(&entry, &dest.join(name))
            .map_err(|err| failure("needs_action", format!("backup copy failed: {err}")))?;
    }
    Ok(dest)
}

fn restore_installed_package(site_packages: &Path, backup_dir: &Path) -> Result<(), Failure> {
    for entry in matching_site_entries(site_packages)? {
        if entry.is_dir() {
            let _ = fs::remove_dir_all(&entry);
        } else {
            let _ = fs::remove_file(&entry);
        }
    }
    let entries = fs::read_dir(backup_dir)
        .map_err(|err| failure("needs_action", format!("cannot read backup dir: {err}")))?;
    for entry in entries {
        let entry = entry.map_err(|err| failure("needs_action", err.to_string()))?;
        copy_recursive(&entry.path(), &site_packages.join(entry.file_name()))
            .map_err(|err| failure("needs_action", format!("restore copy failed: {err}")))?;
    }
    Ok(())
}

fn matching_site_entries(site_packages: &Path) -> Result<Vec<PathBuf>, Failure> {
    let entries = fs::read_dir(site_packages)
        .map_err(|err| failure("needs_action", format!("cannot scan site-packages: {err}")))?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| failure("needs_action", err.to_string()))?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        if text == "openforage"
            || (text.starts_with("openforage-") && text.ends_with(".dist-info"))
            || text.starts_with("openforage.libs")
        {
            found.push(entry.path());
        }
    }
    Ok(found)
}

fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if fs::hard_link(src, dst).is_err() {
            fs::copy(src, dst)?;
        }
        Ok(())
    }
}

struct QuiescedEngine {
    data_dir: Option<String>,
    via_supervisor: bool,
}

fn quiesce_running_engine() -> Option<QuiescedEngine> {
    if supervisor::running()
        && let Ok(state) = supervisor::call("engine.state", &json!({}))
        && state["value"]["running"].as_bool() == Some(true)
    {
        let data_dir = state["value"]["data_dir"].as_str().map(str::to_owned);
        let _ = supervisor::call("engine.stop", &json!({}));
        return Some(QuiescedEngine {
            data_dir,
            via_supervisor: true,
        });
    }
    let python = resolve_python();
    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    let out = cmd
        .args([
            "-c",
            "import json, openforage, openforage.background as bg\ntry:\n st = bg.status()\nexcept Exception:\n st = {}\nif st.get('running'):\n openforage.stop()\n print('STOPPED')\n",
        ])
        .output()
        .ok()?;
    if out.status.success() && String::from_utf8_lossy(&out.stdout).contains("STOPPED") {
        return Some(QuiescedEngine {
            data_dir: None,
            via_supervisor: false,
        });
    }
    None
}

fn resume_engine(quiesced: &QuiescedEngine) {
    if quiesced.via_supervisor {
        if let Some(data_dir) = quiesced.data_dir.as_deref()
            && supervisor::running()
        {
            let _ = supervisor::call("engine.start", &json!({"data_dir": data_dir}));
        }
        return;
    }
    let python = resolve_python();
    let mut cmd = Command::new(&python);
    apply_runtime_env(&mut cmd);
    let _ = cmd
        .args(["-c", "import openforage; openforage.start()"])
        .output();
}

fn read_signed_manifest_optional() -> Option<VerifiedManifest> {
    let key_text = std::env::var(MANIFEST_KEY_VAR).ok()?;
    let bytes: [u8; 32] = URL_SAFE_NO_PAD
        .decode(key_text.trim())
        .ok()?
        .try_into()
        .ok()?;
    let key = VerifyingKey::from_bytes(&bytes).ok()?;
    let url = std::env::var(MANIFEST_URL_VAR).unwrap_or_else(|_| MANIFEST_URL_DEFAULT.to_owned());
    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
    let signed: SignedManifest = agent.get(&url).call().ok()?.into_json().ok()?;
    if signed.format != FORMAT || signed.key_id != key_id(&key) {
        return None;
    }
    let raw = URL_SAFE_NO_PAD.decode(&signed.manifest_b64url).ok()?;
    let sig_bytes = URL_SAFE_NO_PAD.decode(&signed.signature_b64url).ok()?;
    let sig = Signature::from_slice(&sig_bytes).ok()?;
    key.verify(&[DOMAIN, &raw].concat(), &sig).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn key_id(key: &VerifyingKey) -> String {
    let digest = Sha256::digest(key.to_bytes());
    digest.iter().take(8).fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn state_path() -> PathBuf {
    supervisor::home().join("library.json")
}

fn trigger_path() -> PathBuf {
    supervisor::home().join("run").join("library-upgrade-needed.json")
}

fn read_trigger() -> Option<UpgradeTrigger> {
    let bytes = fs::read(trigger_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn clear_trigger_file() {
    let _ = fs::remove_file(trigger_path());
}

fn read_state() -> LibraryState {
    fs::read(state_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_state(state: &LibraryState) -> Result<(), Failure> {
    let path = state_path();
    let text = serde_json::to_string_pretty(state)
        .map_err(|err| failure("needs_action", err.to_string()))?;
    crate::fs_util::atomic_write(&path, text.as_bytes(), false)
        .map_err(|err| failure("needs_action", format!("{}: {err}", path.display())))
}

fn cooldown_secs() -> u64 {
    std::env::var(COOLDOWN_SECS_VAR)
        .ok()
        .and_then(|val| val.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_COOLDOWN_SECS)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pep440_orders_numerically_and_excludes_prereleases() {
        let v_old = Pep440Version::parse("0.2.9");
        let v_cur = Pep440Version::parse("0.2.49");
        let v_new = Pep440Version::parse("0.2.50");
        let v_big = Pep440Version::parse("0.2.100");
        let v_rc = Pep440Version::parse("0.2.50rc1");
        let v_dev = Pep440Version::parse("0.2.50.dev2");
        assert!(v_old < v_cur);
        assert!(v_cur < v_new);
        assert!(v_new < v_big);
        assert!(v_dev < v_rc);
        assert!(v_rc < v_new);
        assert!(v_rc.is_some_and(|v| v.is_prerelease()));
        assert!(v_dev.is_some_and(|v| v.is_prerelease()));
        assert!(v_new.is_some_and(|v| !v.is_prerelease()));
    }

    #[test]
    fn pep503_html_skips_yanked_and_extracts_sha256() {
        let html = r#"
            <html><body>
            <a href="openforage-0.2.99-py3-none-any.whl#sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa">openforage-0.2.99-py3-none-any.whl</a>
            <a href="openforage-0.2.100-py3-none-any.whl#sha256=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" data-yanked="broken build">openforage-0.2.100-py3-none-any.whl</a>
            </body></html>
        "#;
        let rows = parse_pep503_html(html);
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].2);
        assert_eq!(
            rows[0].1.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(rows[1].2);
    }

    #[test]
    fn platform_wheel_matching_covers_all_five_targets() {
        assert!(wheel_matches_platform(
            "openforage-0.2.49-cp312-cp312-manylinux_2_28_x86_64.whl",
            "cp312",
            "linux",
            "x86_64"
        ));
        assert!(wheel_matches_platform(
            "openforage-0.2.49-cp312-cp312-manylinux_2_28_aarch64.whl",
            "cp312",
            "linux",
            "arm64"
        ));
        assert!(wheel_matches_platform(
            "openforage-0.2.49-cp312-cp312-macosx_11_0_arm64.whl",
            "cp312",
            "macos",
            "arm64"
        ));
        assert!(wheel_matches_platform(
            "openforage-0.2.49-cp312-cp312-macosx_10_13_x86_64.whl",
            "cp312",
            "macos",
            "x86_64"
        ));
        assert!(wheel_matches_platform(
            "openforage-0.2.49-cp312-cp312-win_amd64.whl",
            "cp312",
            "windows",
            "x86_64"
        ));
        assert!(!wheel_matches_platform(
            "openforage-0.2.49-cp311-cp311-manylinux_2_28_x86_64.whl",
            "cp312",
            "linux",
            "x86_64"
        ));
        assert!(wheel_matches_platform(
            "openforage-0.2.99-py3-none-any.whl",
            "cp312",
            "linux",
            "x86_64"
        ));
    }
}
