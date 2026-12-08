import json
import os
import time

from forager_runtime import supervisor
from forager_skills import locks, settings
from forager_skills.errors import bad_input, needs_action

FILE = "agent_registry.json"
STOPPED = {"state": "off", "reason": "stopped"}


def check_names(names):
    unknown = [name for name in names if name not in settings.KNOWN_MINERS]
    if unknown:
        raise bad_input(f"unknown miner {', '.join(unknown)}; the miners are signals and views")


def asked(miners):
    names = tuple(dict.fromkeys(miners)) if miners else settings.KNOWN_MINERS
    check_names(names)
    return names


def stopped():
    if supervisor.running():
        return supervisor.call("miners.read")["stopped"]
    return _read()


def mark(names, stop):
    if supervisor.running():
        return supervisor.call("miners.mark", {"miners": list(names), "stopped": stop})["stopped"]
    found = _read()
    for name in names:
        if stop:
            found.setdefault(name, time.time_ns() // 1_000_000)
        else:
            found.pop(name, None)
    _write(found)
    return found


def states(payload, chosen, marked):
    return {"signals": signals_state(payload, chosen, marked), "views": views_state(marked)}


def signals_state(payload, chosen, marked):
    if "signals" not in chosen:
        return {"state": "off", "reason": "not_chosen"}
    if "signals" in marked or not payload.get("running"):
        return dict(STOPPED)
    downloading = (payload.get("data_download_progress") or {}).get("phase") == "downloading"
    threads = payload.get("threads") or []
    return {
        "state": "starting" if downloading else "running",
        "threads": len(threads) or payload.get("n_jobs"),
        "tried": sum(int(entry.get("tried", 0)) for entry in threads),
        "sent": payload.get("signals_submitted"),
        "accepted": (payload.get("signal_verdicts") or {}).get("useful"),
        "in_review": (payload.get("signal_verdicts") or {}).get("pending"),
    }


def views_state(marked):
    if "views" in marked:
        return dict(STOPPED)
    if not locks.views_open():
        return {"state": "locked"}
    return {"state": "off", "reason": "not_chosen"}


def _path():
    return settings.home() / FILE


def _read():
    target = _path()
    try:
        text = target.read_text(encoding="utf-8")
    except FileNotFoundError:
        return {}
    found = _parse(text)
    if found is None:
        raise needs_action(f"{target}: the file is not the miners' registry")
    return found


def _parse(text):
    try:
        value = json.loads(text)
    except ValueError:
        return None
    found = value.get("stopped") if isinstance(value, dict) else None
    if isinstance(found, dict) and all(type(at) is int for at in found.values()):
        return found
    return None


def _write(found):
    target = _path()
    target.parent.mkdir(parents=True, exist_ok=True)
    os.chmod(target.parent, 0o700)
    temporary = target.with_name(target.name + ".tmp")
    temporary.write_text(json.dumps({"stopped": found}, sort_keys=True, separators=(",", ":")), encoding="utf-8")
    os.replace(temporary, target)
