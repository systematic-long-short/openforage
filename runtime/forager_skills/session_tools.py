import json
import os
import re
from pathlib import Path

from forager_runtime import messages
from forager_skills import daemon, playbook, registry, settings, settings_tools
from forager_skills.errors import bad_input

AGENTS = ("lead", "signals", "views")
CRON_PART = re.compile(r"^[0-9*,/\-]+$")
SECRET_KEYS = ("key", "secret", "token", "password", "private", "wallet_key")
EFFORTS = ("low", "medium", "high")


def agents_list():
    values = settings.read()
    chosen = set(values.get("miners", ["signals"]))
    stopped = set(registry.stopped().keys())
    daemon_state = daemon._daemon_state()
    books = playbook.playbook_show()
    models = values.get("models", {})
    default_model = models.get("default")
    restarts = _read_json(settings.home() / "run" / "restarts.json", {})
    rows = []
    for agent in AGENTS:
        rows.append(
            {
                "id": agent,
                "agent": agent,
                "kind": "lead" if agent == "lead" else "miner",
                "state": _agent_state(agent, chosen, stopped, daemon_state),
                "model": models.get(agent, default_model),
                "parent": None if agent == "lead" else "lead",
                "playbook_version": None if agent == "lead" else books.get(agent, {}).get("version", 0),
                "restarts": int(restarts.get(agent, 0)) if isinstance(restarts, dict) else 0,
                "inbox": messages.unread_count(agent),
            }
        )
    return {"agents": rows}


def agents_export(agent_id, out=None):
    name = (agent_id or "").strip().lower()
    if name not in AGENTS:
        raise bad_input(f"unknown agent {agent_id!r}; expected one of lead, signals, views")
    payload = {
        "schema": "forager.session_export.v1",
        "exported_at": settings.now(),
        "agent": name,
        "session": next(row for row in agents_list()["agents"] if row["id"] == name),
        "messages": _read_jsonl(messages.folder() / f"{name}.jsonl"),
        "goal": _read_json(settings.home() / "run" / "goal.json", None),
        "playbook": playbook.playbook_show().get(name) if name in ("signals", "views") else None,
        "settings": _redact(settings_tools.settings_read()),
    }
    if out:
        dest = Path(out).expanduser()
    else:
        stamp = settings.now().replace(":", "").replace("-", "")
        dest = settings.home() / "exports" / f"{name}-{stamp}.json"
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    os.chmod(tmp, 0o600)
    tmp.replace(dest)
    return {"status": "exported", "agent": name, "path": str(dest), "messages": len(payload["messages"])}


def schedule_list():
    items = _read_json(_schedules_path(), [])
    return {"schedules": items if isinstance(items, list) else []}


def schedule_add(cron, agent="signals", prompt=None):
    expr = (cron or "").strip()
    parts = expr.split()
    if len(parts) != 5 or any(not CRON_PART.match(part) for part in parts):
        raise bad_input("cron must be a 5-field cron expression, for example '0 */6 * * *'")
    target = (agent or "signals").strip().lower()
    if target not in AGENTS:
        raise bad_input(f"unknown agent {agent!r}; expected one of lead, signals, views")
    items = schedule_list()["schedules"]
    next_num = max((int(item["id"].split("-")[1]) for item in items if str(item.get("id", "")).startswith("SC-") and item["id"].split("-")[1].isdigit()), default=0) + 1
    entry = {
        "id": f"SC-{next_num}",
        "cron": expr,
        "agent": target,
        "prompt": (prompt or "").strip() or None,
        "created_at": settings.now(),
        "enabled": True,
    }
    items.append(entry)
    _write_json(_schedules_path(), items)
    return {"status": "added", "schedule": entry}


def schedule_remove(schedule_id):
    wanted = (schedule_id or "").strip()
    items = schedule_list()["schedules"]
    kept = [item for item in items if item.get("id") != wanted]
    if len(kept) == len(items):
        raise bad_input(f"unknown schedule id {wanted!r}")
    _write_json(_schedules_path(), kept)
    return {"status": "removed", "id": wanted}


def goal_update(text=None, clear=False):
    path = settings.home() / "run" / "goal.json"
    if clear:
        if path.exists():
            path.unlink()
        return {"goal": None, "status": "cleared"}
    if text is None or not str(text).strip():
        return {"goal": _read_json(path, None)}
    record = {"text": str(text).strip(), "updated_at": settings.now()}
    _write_json(path, record)
    return {"goal": record, "status": "saved"}


def autonomous_update(mode=None, max_turns=None, max_minutes=None):
    path = settings.home() / "run" / "autonomous.json"
    current = _read_json(path, {"enabled": False, "max_turns": 20, "max_minutes": 60})
    if not isinstance(current, dict):
        current = {"enabled": False, "max_turns": 20, "max_minutes": 60}
    if mode in ("on", "true"):
        current["enabled"] = True
    elif mode in ("off", "false"):
        current["enabled"] = False
    elif mode not in (None, "", "status"):
        raise bad_input("autonomous takes status, on, or off")
    if max_turns is not None:
        turns = int(max_turns)
        if turns < 1:
            raise bad_input("max_turns must be at least 1")
        current["max_turns"] = turns
    if max_minutes is not None:
        minutes = int(max_minutes)
        if minutes < 1:
            raise bad_input("max_minutes must be at least 1")
        current["max_minutes"] = minutes
    current["updated_at"] = settings.now()
    _write_json(path, current)
    return current


def heartbeat_update(minutes=None, now=False):
    values = settings.read()
    agents_cfg = values.setdefault("agents", {})
    if minutes is not None:
        value = int(minutes)
        if value < 5 or value > 1440:
            raise bad_input("heartbeat minutes must be between 5 and 1440")
        agents_cfg["heartbeat_min"] = value
        settings.write(values)
    current = int(agents_cfg.get("heartbeat_min", 30))
    if now:
        _write_json(settings.home() / "run" / "heartbeat_trigger.json", {"requested_at": settings.now()})
        return {"heartbeat_min": current, "triggered": True}
    return {"heartbeat_min": current, "triggered": False}


def reflect_request(miner="signals"):
    target = (miner or "signals").strip().lower()
    if target not in ("signals", "views"):
        raise bad_input(f"unknown miner {miner!r}; expected signals or views")
    record = {"miner": target, "requested_at": settings.now()}
    _write_json(settings.home() / "run" / "reflect_trigger.json", record)
    return {"status": "queued", **record}


def effort_cycle():
    values = settings.read()
    agents_cfg = values.setdefault("agents", {})
    current = str(agents_cfg.get("reasoning_effort", "medium"))
    nxt = EFFORTS[(EFFORTS.index(current) + 1) % len(EFFORTS)] if current in EFFORTS else "medium"
    agents_cfg["reasoning_effort"] = nxt
    settings.write(values)
    return {"reasoning_effort": nxt}


def _agent_state(agent, chosen, stopped, daemon_state):
    if agent == "lead":
        return "running" if daemon_state.get("running") else "idle"
    if agent in stopped:
        return "stopped"
    if agent not in chosen:
        return "idle"
    return "running" if daemon_state.get("running") else "idle"


def _schedules_path():
    return settings.home() / "schedules.json"


def _read_json(path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return default


def _write_json(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    tmp.replace(path)


def _read_jsonl(path):
    if not path.is_file():
        return []
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            rows.append(_redact(json.loads(line)))
        except ValueError:
            continue
    return rows


def _redact(value):
    if isinstance(value, dict):
        return {
            key: ("[redacted]" if any(tok in str(key).lower() for tok in SECRET_KEYS) else _redact(item))
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [_redact(item) for item in value]
    return value
