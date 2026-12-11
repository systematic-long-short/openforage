import importlib
import math
import os

from forager_skills import settings
from forager_skills.errors import bad_input, needs_action

RELEASE = "1.1.0"
SYSTEM_MEMORY_GB = 4
STARTING_AGENTS = {
    "llm_parallel": 4,
    "turn_timeout_min": 10,
    "cell_timeout_min": 10,
    "run_code": True,
    "heartbeat_min": 30,
    "wake_effects": ["read", "local"],
}
EFFECTS = ("read", "local", "server")
STARTING_PLAYBOOK = {"digest_max_entries": 20}


def settings_read():
    values = settings.read()
    chosen = values.get("miners", ["signals"])
    owner_cap = settings.owner_cap(values)
    budget = values.get("budget", {})
    caps = {**settings.agent_caps(chosen, owner_cap), **budget.get("caps", {})}
    caps = {agent: float(caps.get(agent, 0.0)) for agent in ("lead", "signals", "views")}
    sharing_cfg = values.get("sharing", {})
    sharing_on = bool(sharing_cfg.get("on", True))
    return {
        "miners": chosen,
        "views_prepare": bool(values.get("views_prepare", False)),
        "self_edit": str(values.get("self_edit", "on")),
        "budget": {
            "owner_cap_usd": owner_cap,
            **caps,
            "day_starts_at": budget.get("day_starts_at", "00:00"),
            "earnings_share": float(budget.get("earnings_share", 0.0)),
        },
        "hardware": _hardware(values.get("hardware", {})),
        "sharing": {
            "on": sharing_on,
            "bytes_today": int(sharing_cfg.get("bytes_today", 0)),
            "last_upload_at": sharing_cfg.get("last_upload_at"),
            "queue_bytes": int(sharing_cfg.get("queue_bytes", 0)),
            "dropped_today": int(sharing_cfg.get("dropped_today", 0)),
            "queue_max_mb": int(sharing_cfg.get("queue_max_mb", 2048)),
        },
        "providers": {"allow": values.get("providers", {}).get("allow", ["*"]), "deny": values.get("providers", {}).get("deny", [])},
        "updates": {"forager_version": RELEASE, "library_version": _library_version(), "library_mode": values.get("updates", {}).get("library_mode", "auto")},
        "folders": {"agent": str(settings.home()), "library": os.path.expanduser("~/.openforage")},
        "agents": {**STARTING_AGENTS, **values.get("agents", {})},
        "playbook": {**STARTING_PLAYBOOK, **values.get("playbook", {})},
    }


def settings_set(pairs, confirmed=False):
    values = settings.read()
    changed = []
    for key, text in pairs.items():
        _apply(values, key, str(text), confirmed)
        changed.append(key)
    _check_caps(values)
    settings.write(values)
    return {**settings_read(), "changed": changed}


def settings_defaults():
    values = settings.read()
    for name in ("miners", "hardware", "providers", "agents", "playbook", "views_prepare", "updates"):
        values.pop(name, None)
    values["budget"] = {"owner_cap_usd": settings.DEFAULT_OWNER_CAP_USD}
    settings.write(values)
    return {**settings_read(), "changed": ["defaults"]}


def _apply(values, key, text, confirmed):
    setter = SETTERS.get(key) or (_agent_cap if key.startswith("budget.") else None)
    if setter is None:
        raise bad_input(f"{key} is not a setting; `forager settings show` lists them")
    setter(values, key, text, confirmed)


def _self_edit(values, key, text, _confirmed):
    val = text.strip().lower()
    if val not in ("on", "off"):
        raise bad_input(f"{key} is on or off")
    values["self_edit"] = val


def _sync_library_sharing_opt_out(enable):
    import pathlib, re
    env_path = os.environ.get("OPENFORAGE_SETTINGS_PATH")
    cfg = pathlib.Path(env_path).expanduser() if env_path else (pathlib.Path.home() / ".openforage" / "settings.yaml")
    if not cfg.is_file():
        return
    try:
        raw = cfg.read_text(encoding="utf-8")
    except OSError:
        return
    opt_out_str = "false" if enable else "true"
    pattern = re.compile(r"^contributor_stats_upload_opt_out\s*:.*$", re.MULTILINE)
    if pattern.search(raw):
        updated = pattern.sub(f"contributor_stats_upload_opt_out: {opt_out_str}", raw, count=1)
    else:
        sep = "" if (not raw or raw.endswith("\n")) else "\n"
        updated = f"{raw}{sep}contributor_stats_upload_opt_out: {opt_out_str}\n"
    try:
        cfg.write_text(updated, encoding="utf-8")
    except OSError:
        pass


def _sharing(values, key, text, confirmed):
    val = text.strip().lower()
    if val not in ("on", "off", "true", "false"):
        raise bad_input(f"{key} is on or off")
    enable = val in ("on", "true")
    currently = bool(values.get("sharing", {}).get("on", True))
    if enable and not currently and not confirmed:
        raise needs_action("turning sharing back on needs a person at the terminal to confirm it")
    values.setdefault("sharing", {})["on"] = enable
    _sync_library_sharing_opt_out(enable)


def _earnings_share(values, key, text, _confirmed):
    try:
        share = float(text)
    except ValueError as error:
        raise bad_input(f"{key} is a fraction between 0.0 and 1.0") from error
    if not math.isfinite(share) or share < 0.0 or share > 1.0:
        raise bad_input(f"{key} must be between 0.0 and 1.0")
    values.setdefault("budget", {})["earnings_share"] = share


def _hardware_split(values, key, text, _confirmed):
    parsed = {}
    for part in text.split(","):
        sep = ":" if ":" in part else "="
        name, found, raw = part.partition(sep)
        name = name.strip().lower()
        if not found or name not in ("signals", "views") or not raw.strip().isdigit():
            raise bad_input(f"{key} must be signals:P,views:P summing to 100")
        parsed[name] = int(raw.strip())
    if sum(parsed.values()) != 100:
        raise bad_input(f"{key} percentages must sum to 100")
    values.setdefault("hardware", {})["split"] = {
        "signals": parsed.get("signals", 0),
        "views": parsed.get("views", 0),
    }


def _model(values, key, text, _confirmed):
    name = text.strip()
    if "/" not in name or any(character.isspace() for character in name):
        raise bad_input(f"{key} takes a catalogue id, provider/model, for example openrouter/anthropic/claude-haiku-5.5")
    values.setdefault("models", {})[key.split(".", 1)[1]] = name


def _miners(values, _key, text, _confirmed):
    names = [name.strip() for name in text.split(",") if name.strip()]
    if not names or any(name not in settings.KNOWN_MINERS for name in names):
        raise bad_input("miners is signals, views, or both, separated by a comma")
    if "views" in names:
        raise needs_action("the Views miner is not in this build of the Forager Agent; choose signals")
    values["miners"] = names


def _owner_cap(values, _key, text, confirmed):
    amount = _positive(text, "budget.owner_cap_usd")
    if amount > settings.owner_cap(values) and not confirmed:
        raise needs_action("raising the owner cap needs a person at the terminal to confirm it")
    values.setdefault("budget", {})["owner_cap_usd"] = amount


def _agent_cap(values, key, text, _confirmed):
    agent = key.split(".", 1)[1]
    if agent not in ("lead", "signals", "views"):
        raise bad_input(f"{key} is not a setting; the agents are lead, signals and views")
    values.setdefault("budget", {}).setdefault("caps", {})[agent] = _amount(text, key)


def _day_start(values, key, text, _confirmed):
    hours, _, minutes = text.partition(":")
    if not (hours.isdigit() and minutes.isdigit() and int(hours) < 24 and int(minutes) < 60):
        raise bad_input(f"{key} is a time of day as HH:MM, in UTC")
    values.setdefault("budget", {})["day_starts_at"] = f"{int(hours):02d}:{int(minutes):02d}"


def _hardware_value(values, key, text, _confirmed):
    name = key.split(".", 1)[1]
    total = _hardware({})[f"{name}_total"]
    number = _count(text, key)
    if number > total:
        raise bad_input(f"{key} is at most {total} on this machine")
    values.setdefault("hardware", {})[name] = number


def _listed(values, key, text, _confirmed):
    section, name = key.split(".", 1)
    values.setdefault(section, {})[name] = [part.strip() for part in text.split(",") if part.strip()]


def _counted(values, key, text, _confirmed):
    section, name = key.split(".", 1)
    values.setdefault(section, {})[name] = _count(text, key)


def _views_prepare(values, key, text, _confirmed):
    if text not in ("true", "false"):
        raise bad_input(f"{key} is true or false")
    values["views_prepare"] = text == "true"


def _flag(values, key, text, _confirmed):
    if text not in ("true", "false"):
        raise bad_input(f"{key} is true or false")
    section, name = key.split(".", 1)
    values.setdefault(section, {})[name] = text == "true"


def _effects(values, key, text, _confirmed):
    chosen = [part.strip() for part in text.split(",") if part.strip()]
    if not chosen or any(part not in EFFECTS for part in chosen):
        raise bad_input(f"{key} is one or more of {', '.join(EFFECTS)}, separated by a comma")
    values.setdefault("agents", {})["wake_effects"] = chosen


def _library_mode(values, key, text, _confirmed):
    if text not in ("auto", "pinned"):
        raise bad_input(f"{key} is auto or pinned")
    values.setdefault("updates", {})["library_mode"] = text


SETTERS = {
    "miners": _miners,
    "self_edit": _self_edit,
    "sharing": _sharing,
    "budget.owner_cap_usd": _owner_cap,
    "budget.day_starts_at": _day_start,
    "budget.earnings_share": _earnings_share,
    "hardware.cpu_cores": _hardware_value,
    "hardware.memory_gb": _hardware_value,
    "hardware.split": _hardware_split,
    "providers.allow": _listed,
    "providers.deny": _listed,
    "agents.llm_parallel": _counted,
    "agents.turn_timeout_min": _counted,
    "agents.cell_timeout_min": _counted,
    "agents.run_code": _flag,
    "agents.heartbeat_min": _counted,
    "agents.wake_effects": _effects,
    "playbook.digest_max_entries": _counted,
    "views_prepare": _views_prepare,
    "updates.library_mode": _library_mode,
    "models.default": _model,
    "models.lead": _model,
    "models.signals": _model,
    "models.views": _model,
}


def _check_caps(values):
    owner_cap = settings.owner_cap(values)
    chosen = values.get("miners", ["signals"])
    caps = {**settings.agent_caps(chosen, owner_cap), **values.get("budget", {}).get("caps", {})}
    total = sum(caps[agent] for agent in caps if agent == "lead" or agent in chosen)
    if total > owner_cap + 1e-9:
        raise bad_input(f"the agents' caps add up to ${total:.2f}, above the owner cap of ${owner_cap:.2f}")


def _hardware(chosen):
    cores = os.cpu_count() or 1
    memory = _memory_gb()
    return {
        "cpu_cores": chosen.get("cpu_cores", max(1, cores - 1)),
        "cpu_cores_total": cores,
        "memory_gb": chosen.get("memory_gb", max(1, min(memory * 3 // 4, memory - SYSTEM_MEMORY_GB))),
        "memory_gb_total": memory,
        "split": chosen.get("split", {"signals": 100, "views": 0}),
        "beta_thread_cap": 1,
    }


def _memory_gb():
    try:
        return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") // (1024**3)
    except (ValueError, OSError, AttributeError):
        return 0


def _library_version():
    try:
        return importlib.import_module("openforage").__version__
    except (ImportError, AttributeError):
        return None


def _positive(text, key):
    amount = _amount(text, key)
    if amount <= 0:
        raise bad_input(f"{key} must be above zero")
    return amount


def _amount(text, key):
    try:
        amount = float(text)
    except ValueError as error:
        raise bad_input(f"{key} is an amount in US dollars a day") from error
    if not math.isfinite(amount):
        raise bad_input(f"{key} is an amount in US dollars a day")
    if amount < 0:
        raise bad_input(f"{key} cannot be negative")
    return amount


def _count(text, key):
    if not text.isdigit() or int(text) < 1:
        raise bad_input(f"{key} is a whole number from 1")
    return int(text)
