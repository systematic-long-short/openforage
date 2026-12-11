import datetime
import importlib
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import openforage

from openforage.config.settings import resolve_data_dir

from forager_skills import daemon, settings, settings_tools, wallet
from forager_skills.errors import ToolFailure, bad_input, needs_action

TERMS = Path(__file__).resolve().parents[2] / "legal" / "terms.md"
TERMS_URL = "https://openforage.ai/terms"
PRIVACY_URL = "https://openforage.ai/privacy"
FALLBACK_TERMS_VERSION = "2026-05-19"
FALLBACK_TERMS_TEXT = (
    "OpenForage Terms & Conditions\n\n"
    f"**Last Updated:** {FALLBACK_TERMS_VERSION}\n\n"
    f"Read the full Terms at {TERMS_URL} and Privacy Policy at {PRIVACY_URL}."
)
DATED = re.compile(r"\*\*Last Updated:\*\*\s*([0-9]{4}-[0-9]{2}-[0-9]{2})")
PERSON_ONLY = "Only a person at this keyboard accepts the terms."
POPULAR = ("openrouter", "anthropic", "openai", "google", "moonshot")
SET_UP_PERSON = "Only a person at this keyboard sets up this machine's wallet and starts it."
KEY_HOMES = ("openforage._auth_support", "openforage.auth_primitives", "openforage.auth")
WALLET_HOMES = ("openforage.agent_onboarding", "openforage._onboarding_wallet")
CLI_PLANS = (
    {
        "id": "chatgpt-plan",
        "name": "ChatGPT Plus / Pro",
        "binary": "codex",
        "status_cmd": ["codex", "login", "status"],
        "login_cmd": "codex login",
        "install_hint": "npm install -g @openai/codex",
    },
    {
        "id": "claude-plan",
        "name": "Claude Code Plan",
        "binary": "claude",
        "status_cmd": ["claude", "auth", "status"],
        "login_cmd": "claude auth login",
        "install_hint": "npm install -g @anthropic-ai/claude-code",
    },
    {
        "id": "gemini-plan",
        "name": "Gemini CLI Plan",
        "binary": "gemini",
        "status_cmd": None,
        "login_cmd": "gemini",
        "install_hint": "npm install -g @google/gemini-cli",
    },
)


def _terms_path():
    for candidate in (
        settings.home() / "legal" / "terms.md",
        settings.home() / "current" / "legal" / "terms.md",
        TERMS,
    ):
        if candidate.is_file():
            return candidate
    return None


def terms_document():
    path = _terms_path()
    text = path.read_text(encoding="utf-8") if path is not None else FALLBACK_TERMS_TEXT
    found = DATED.search(text)
    return {
        "text": text,
        "version": found.group(1) if found else FALLBACK_TERMS_VERSION,
        "url": TERMS_URL,
        "privacy_url": PRIVACY_URL,
    }


def terms_accept(version, confirmed=False):
    if confirmed is not True:
        raise needs_action(PERSON_ONLY)
    current = terms_document()["version"]
    if version != current:
        raise bad_input(f"The terms changed while you read them (now {current}). Read them again.")
    values = settings.read()
    values["terms"] = {"accepted_at": settings.now(), "version": version}
    settings.write(values)
    return values["terms"]


def _cli_plan_provider(spec):
    binary = shutil.which(spec["binary"])
    if not binary:
        return {
            "id": spec["id"],
            "name": spec["name"],
            "transport": "cli_plan",
            "how": "Native plan",
            "status": f"not installed ({spec['install_hint']})",
            "ready": False,
            "installed": False,
            "signed_in": False,
            "login_command": spec["login_cmd"],
            "install_hint": spec["install_hint"],
        }
    if spec["id"] == "gemini-plan":
        agy = shutil.which("agy")
        signed = bool(
            os.environ.get("GEMINI_API_KEY")
            or os.environ.get("GOOGLE_API_KEY")
            or os.environ.get("GOOGLE_CLOUD_PROJECT")
            or agy
        )
        detail = "official Gemini CLI detected (signed in via Google / agy)" if signed else "installed; run `gemini` to sign in"
        return {
            "id": spec["id"],
            "name": spec["name"],
            "transport": "cli_plan",
            "how": "Native plan",
            "status": detail,
            "ready": signed,
            "installed": True,
            "signed_in": signed,
            "login_command": spec["login_cmd"],
            "install_hint": spec["install_hint"],
        }
    try:
        out = subprocess.run(
            [binary, *spec["status_cmd"][1:]],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        combined = f"{out.stdout}\n{out.stderr}".strip()
        lower = combined.lower()
        if spec["id"] == "chatgpt-plan":
            signed = out.returncode == 0 and "logged in" in lower and "not logged in" not in lower
        else:
            signed = out.returncode == 0 and (
                '"loggedin":true' in lower.replace(" ", "")
                or ("logged in" in lower and "not logged in" not in lower)
            )
        detail = combined.splitlines()[0].strip() if combined else ("signed in" if signed else f"not signed in; run `{spec['login_cmd']}`")
    except (OSError, subprocess.TimeoutExpired) as err:
        signed = False
        detail = f"status check failed ({err})"
    return {
        "id": spec["id"],
        "name": spec["name"],
        "transport": "cli_plan",
        "how": "Native plan",
        "status": detail if signed else f"not signed in (run `{spec['login_cmd']}`)",
        "ready": signed,
        "installed": True,
        "signed_in": signed,
        "login_command": spec["login_cmd"],
        "install_hint": spec["install_hint"],
    }


def _provider(name):
    variable = daemon.PROVIDER_VARIABLES.get(name, f"{name.upper()}_API_KEY")
    stored = (settings.home() / "auth" / f"{name}.key").is_file()
    env_hit = bool(os.environ.get(variable))
    if name == "google" and not env_hit and os.environ.get("GEMINI_API_KEY"):
        variable = "GEMINI_API_KEY"
        env_hit = True
    if env_hit:
        status = f"{variable} found in your environment"
    else:
        status = "key stored" if stored else "not set"
    return {
        "id": name,
        "transport": "http_api",
        "how": "API key",
        "status": status,
        "ready": status != "not set",
    }


def _default_settings_yaml(settings_path=None):
    if settings_path:
        return Path(settings_path).expanduser()
    env_path = os.environ.get("OPENFORAGE_SETTINGS_PATH")
    if env_path:
        return Path(env_path).expanduser()
    return Path.home() / ".openforage" / "settings.yaml"


def first_run_check_settings(settings_path=None):
    path = _default_settings_yaml(settings_path)
    if not path.is_file():
        return {"path": str(path), "exists": False, "status": "ok", "needs_migration": False, "error": None}
    try:
        from openforage.config.settings import load_settings
        load_settings(path)
        return {"path": str(path), "exists": True, "status": "ok", "needs_migration": False, "error": None}
    except Exception as err:
        msg = str(err)
        lower = msg.lower()
        needs_mig = (
            "unknown settings key" in lower
            or "missing required settings key" in lower
            or "openforage init" in lower
            or type(err).__name__ == "SettingsError"
        )
        return {
            "path": str(path),
            "exists": True,
            "status": "legacy_settings" if needs_mig else "error",
            "needs_migration": needs_mig,
            "error": msg,
        }


def first_run_migrate_settings(confirmed=False, settings_path=None, data_dir=None):
    if confirmed is not True:
        raise needs_action(SET_UP_PERSON)
    path = _default_settings_yaml(settings_path)
    if not path.is_file():
        return {
            "migrated": False,
            "settings_path": str(path),
            "backup_path": None,
            "detail": "no existing settings.yaml found; nothing to migrate",
        }
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    backup = path.with_name(f"{path.name}.bak.{stamp}")
    original_mode = path.stat().st_mode & 0o777
    shutil.copy2(path, backup)
    if os.name != "nt":
        try:
            os.chmod(backup, original_mode)
        except OSError:
            pass

    cmd = [sys.executable, "-m", "openforage", "init", "--settings-path", str(path)]
    if data_dir:
        cmd.extend(["--data-dir", str(data_dir)])
    proc = subprocess.run(cmd, capture_output=True, text=True, timeout=60, check=False)
    if proc.returncode != 0:
        detail = (proc.stderr or proc.stdout or f"exit {proc.returncode}").strip()
        raise needs_action(
            f"Backup saved at {backup}, but `openforage init --settings-path {path}` failed: {detail}"
        )
    if os.name != "nt":
        try:
            os.chmod(path, original_mode)
        except OSError:
            pass
    health = first_run_check_settings(str(path))
    if health["status"] != "ok":
        raise needs_action(
            f"Backup saved at {backup}, but upgraded settings still failed validation: {health['error']}"
        )
    return {
        "migrated": True,
        "settings_path": str(path),
        "backup_path": str(backup),
        "health": health,
    }


def _wallet():
    try:
        return wallet.wallet_show()
    except ToolFailure:
        return None


def _helper(name, homes):
    for module_name in homes:
        try:
            module = importlib.import_module(module_name)
        except ModuleNotFoundError:
            continue
        if hasattr(module, name):
            return getattr(module, name)
    raise needs_action(f"This library has no {name}; update the library.")


def _import_key(key, data_dir):
    source = Path(str(key).strip()).expanduser()
    text = source.read_text(encoding="utf-8").strip() if source.is_file() else str(key).strip()
    validated = _helper("_validate_private_key", KEY_HOMES)(text)
    folder = resolve_data_dir(data_dir, ensure=True)
    folder.mkdir(parents=True, exist_ok=True)
    _helper("_write_wallet_key", WALLET_HOMES)(folder, validated)


def first_run_register(key=None, confirmed=False, data_dir=None):
    if confirmed is not True:
        raise needs_action(SET_UP_PERSON)
    health = first_run_check_settings()
    if health["needs_migration"]:
        raise needs_action(
            f"legacy_settings: {health['error']} (path: {health['path']})"
        )
    try:
        if key:
            _import_key(key, data_dir)
        return {"address": daemon.reach(lambda: openforage.register(data_dir=data_dir)).address}
    except ToolFailure as err:
        lower = err.message.lower()
        if "unknown settings key" in lower or "missing required settings key" in lower or "openforage init" in lower:
            raise needs_action(f"legacy_settings: {err.message}") from err
        raise


def first_run_download(confirmed=False, data_dir=None):
    if confirmed is not True:
        raise needs_action(SET_UP_PERSON)
    daemon._call(lambda: openforage.start(data_dir=data_dir))
    return {"started": True}


def _data():
    try:
        return daemon.status().get("data_download_progress")
    except ToolFailure:
        return None


def first_run_view():
    values = settings.read()
    current = settings_tools.settings_read()
    providers = [_cli_plan_provider(spec) for spec in CLI_PLANS] + [
        _provider(name) for name in POPULAR
    ]
    return {
        "terms": terms_document(),
        "accepted": values.get("terms", {}),
        "providers": providers,
        "wallet": _wallet(),
        "hardware": current["hardware"],
        "budget": current["budget"],
        "sharing": current["sharing"],
        "data": _data(),
        "run_code": current["agents"]["run_code"],
        "settings_health": first_run_check_settings(),
    }
