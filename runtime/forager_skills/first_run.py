import importlib
import os
import re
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
POPULAR = ("openrouter", "anthropic", "openai", "moonshot")
SET_UP_PERSON = "Only a person at this keyboard sets up this machine's wallet and starts it."
KEY_HOMES = ("openforage._auth_support", "openforage.auth_primitives", "openforage.auth")
WALLET_HOMES = ("openforage.agent_onboarding", "openforage._onboarding_wallet")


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
    return {"text": text, "version": found.group(1) if found else FALLBACK_TERMS_VERSION, "url": TERMS_URL, "privacy_url": PRIVACY_URL}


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


def _provider(name):
    variable = daemon.PROVIDER_VARIABLES[name]
    stored = (settings.home() / "auth" / f"{name}.key").is_file()
    if os.environ.get(variable):
        status = f"{variable} found in your environment"
    else:
        status = "key stored" if stored else "not set"
    return {"id": name, "how": "API key", "status": status, "ready": status != "not set"}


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
    if key:
        _import_key(key, data_dir)
    return {"address": daemon.reach(lambda: openforage.register(data_dir=data_dir)).address}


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
    return {
        "terms": terms_document(),
        "accepted": values.get("terms", {}),
        "providers": [_provider(name) for name in POPULAR],
        "wallet": _wallet(),
        "hardware": settings_tools.settings_read()["hardware"],
        "budget": settings_tools.settings_read()["budget"],
        "data": _data(),
        "run_code": settings_tools.settings_read()["agents"]["run_code"],
    }
