import importlib
import json
import os
import platform
import shutil
import subprocess
import urllib.error
import urllib.request
from pathlib import Path

from forager_runtime import supervisor
from forager_skills import settings

RELEASE = "1.1.0"
ERA_DATA_GB = 25
SERVER_TIMEOUT_SECONDS = 10
DEFAULT_SERVER = "https://api.openforage.ai"
AGENT_BWRAP = "/usr/local/lib/forager/bwrap"
MACOS_SANDBOX_EXEC = "/usr/bin/sandbox-exec"
SANDBOX_PROBE_SECONDS = 20
KEY_VARIABLE_ENDINGS = ("_API_KEY", "_TOKEN")


def _data_folder(data_dir=None):
    if data_dir:
        return Path(data_dir).expanduser()
    try:
        from openforage.config.settings import resolve_data_dir

        return resolve_data_dir(None)
    except Exception:
        candidate = Path.home() / ".openforage" / "data"
        legacy = Path.home() / ".openforage"
        if (legacy / "wallet.key").is_file() and not (candidate / "wallet.key").is_file():
            return legacy
        return candidate


def doctor(data_dir=None, fix=False):
    repaired = _repair_local() if fix else []
    folder = _data_folder(data_dir)
    checks = [_binary(), _runtime(), _settings_yaml(), _wallet(folder), _server(), _disk(folder), _provider(), _sandbox()]
    return {
        "checks": checks,
        "problems": sum(1 for check in checks if check["status"] != "ok"),
        "repaired": repaired,
    }


def _pid_alive(pid):
    if not isinstance(pid, int) or pid <= 0:
        return False
    if platform.system() == "Linux":
        return Path(f"/proc/{pid}").exists()
    if os.name == "nt":
        try:
            out = subprocess.run(
                ["tasklist", "/FI", f"PID eq {pid}", "/NH", "/FO", "CSV"],
                capture_output=True,
                text=True,
                timeout=5,
                check=False,
            )
            return out.returncode == 0 and f'"{pid}"' in out.stdout
        except (OSError, subprocess.TimeoutExpired):
            return False
    try:
        os.kill(pid, 0)
        return True
    except PermissionError:
        return True
    except OSError:
        return False


def _repair_local():
    fixed = []
    home = settings.home()
    for sub in ("logs", "run", "playbook", "views", "sock"):
        target = home / sub
        if not target.exists():
            target.mkdir(parents=True, exist_ok=True)
            fixed.append(f"created {target}")
    daemon_file = home / "run" / "daemon.json"
    if daemon_file.is_file():
        try:
            info = json.loads(daemon_file.read_text(encoding="utf-8"))
            pid = info.get("pid")
            if isinstance(pid, int) and not _pid_alive(pid):
                daemon_file.unlink()
                fixed.append("removed stale daemon.json")
        except (OSError, ValueError):
            daemon_file.unlink(missing_ok=True)
            fixed.append("removed unreadable daemon.json")
    try:
        from forager_skills import first_run as fr_mod
        health = fr_mod.first_run_check_settings()
        if health.get("needs_migration"):
            res = fr_mod.first_run_migrate_settings(confirmed=True, settings_path=health["path"])
            if res.get("migrated"):
                fixed.append(f"backed up legacy settings.yaml to {res['backup_path']} and upgraded via openforage init")
    except Exception:
        pass
    return fixed


def _check(name, detail, problem=None):
    entry = {"name": name, "status": "ok" if problem is None else "error", "detail": detail}
    if problem is not None:
        key, label, action = problem
        entry["reason"] = {"key": key, "label": label, "action": action}
    return entry


def _binary():
    return _check("binary", f"forager {RELEASE}")


def _runtime():
    python = f"Python {platform.python_version()}"
    try:
        version = importlib.import_module("openforage").__version__
    except (ImportError, AttributeError) as error:
        return _check("runtime", python, ("library_missing", f"The openforage library cannot load: {error}", "run `forager update`"))
    return _check("runtime", f"{python}, openforage {version}")


def _wallet(folder):
    path = folder / "wallet.key"
    if not path.is_file():
        return _check("wallet", str(path), ("no_wallet", "There is no wallet yet", "run `forager start`, which creates it"))
    if os.name != "nt" and (path.stat().st_mode & 0o077):
        return _check("wallet", str(path), ("wallet_permissions", "Other users can read the wallet file", f"run `chmod 600 {path}`"))
    return _check("wallet", f"{path}, owner-only")


def _server():
    url = f"{DEFAULT_SERVER}/healthz"
    try:
        with urllib.request.urlopen(url, timeout=SERVER_TIMEOUT_SECONDS) as answer:
            status = answer.status
    except (urllib.error.URLError, OSError) as error:
        return _check("server", url, ("server_unreachable", f"OpenForage's server did not answer: {error}", "check the connection and try again"))
    if status != 200:
        return _check("server", url, ("server_unreachable", f"OpenForage's server answered {status}", "try again later"))
    return _check("server", f"{DEFAULT_SERVER} answers")


def _disk(folder):
    existing = next((path for path in (folder, *folder.parents) if path.exists()), Path(folder.anchor or "/"))
    free = shutil.disk_usage(existing).free // (1024**3)
    detail = f"{free} GB free where the era data goes ({existing}); the era data needs about {ERA_DATA_GB} GB"
    if free < ERA_DATA_GB:
        return _check("disk", detail, ("disk_low", "Not enough free space for the era data", "free space, or start with --data-dir on a larger disk"))
    return _check("disk", detail)


def _provider():
    if supervisor.running():
        connected = [entry["id"] for entry in supervisor.call("providers.list")["connected"]]
    else:
        connected = _keys_here()
    try:
        from forager_skills import first_run as fr_mod
        for spec in fr_mod.CLI_PLANS:
            plan = fr_mod._cli_plan_provider(spec)
            if plan.get("ready") and plan["id"] not in connected:
                connected.append(plan["id"])
    except Exception:
        pass
    if not connected:
        return _check("provider", "no model provider is connected", ("no_provider", "No model provider is connected", "run `forager connect <provider>` (e.g. chatgpt-plan, claude-plan, gemini-plan, openrouter) or set its key variable"))
    return _check("provider", "connected: " + ", ".join(connected))


def _keys_here():
    stored = sorted(path.stem for path in (settings.home() / "auth").glob("*.key"))
    variables = sorted(name for name, value in os.environ.items() if name.endswith(KEY_VARIABLE_ENDINGS) and value.strip())
    return stored + variables


def _sandbox():
    reason = _sandbox_refusal()
    if reason is None:
        return _check("sandbox", "the sandbox starts on this machine; the agents' code runs inside it")
    detail = reason + "; the agents' code runs with your access (docs/forager/without-the-sandbox.md says what it can reach)"
    action = "the installer adds the sandbox's bwrap and its AppArmor profile, with your permission"
    return _check("sandbox", detail, ("sandbox_unavailable", "The sandbox cannot start on this machine", action))


def _sandbox_refusal():
    system = platform.system()
    if system == "Windows":
        return None
    if system == "Darwin":
        if not Path(MACOS_SANDBOX_EXEC).is_file():
            return f"the macOS sandbox runner is missing at {MACOS_SANDBOX_EXEC}"
        probe = [MACOS_SANDBOX_EXEC, "-p", "(version 1)(allow default)(deny network*)", "/usr/bin/true"]
        try:
            started = subprocess.run(probe, capture_output=True, timeout=SANDBOX_PROBE_SECONDS, check=False).returncode == 0
        except (OSError, subprocess.TimeoutExpired) as error:
            return f"macOS sandbox-exec could not run: {error}"
        return None if started else "macOS sandbox-exec refused the isolation probe"
    bwrap = os.environ.get("FORAGER_SANDBOX_BWRAP", AGENT_BWRAP)
    if not Path(bwrap).is_file():
        return f"the sandbox's bwrap is not installed at {bwrap}"
    probe = [bwrap, "--unshare-all", "--die-with-parent", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "true"]
    try:
        started = subprocess.run(probe, capture_output=True, timeout=SANDBOX_PROBE_SECONDS, check=False).returncode == 0
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"the sandbox's bwrap could not run: {error}"
    if started:
        return None
    if _user_namespaces_restricted():
        return "this machine restricts user namespaces (AppArmor) and the sandbox's AppArmor profile is not loaded"
    return "this machine does not allow the sandbox's user namespaces"


def _user_namespaces_restricted():
    try:
        return Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").read_text().strip() == "1"
    except OSError:
        return False


def _settings_yaml():
    try:
        from forager_skills import first_run as fr_mod
        health = fr_mod.first_run_check_settings()
    except Exception as err:
        return _check("settings", str(err), ("settings_error", f"Could not inspect settings.yaml: {err}", "run `forager doctor --fix`"))
    if not health.get("exists"):
        return _check("settings", f"{health['path']} (not created yet)")
    if health.get("status") == "ok":
        return _check("settings", f"{health['path']} valid")
    return _check(
        "settings",
        health.get("error") or health["path"],
        ("legacy_settings", f"Legacy or invalid settings.yaml: {health.get('error')}", "run `forager doctor --fix` to back up (.bak) and upgrade settings.yaml"),
    )
