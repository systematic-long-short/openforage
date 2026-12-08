import importlib
import json
import os
from datetime import datetime, timezone

import openforage

from forager_skills import era as era_reads
from forager_skills import experiment_tools, registry, set_up, settings as app_settings
from forager_skills.daemon import _call, daily_rejections, stop_library
from forager_skills.errors import ToolFailure, bad_input, needs_action

LOAD_POLICY_CAP = 1
TEMPLATES = ("genetic", "random_weighted")
ALLOWED_SETTINGS = ("template", "mutation", "family_weights", "max_depth", "seed")
SIGNALS_STOPPED = "The Signals miner is stopped. Start it again with `forager start` or miners.start."
DIRECT_FORBIDDEN = "threads.scale: direct=true is for a person or an outside agent over MCP, never a miner wake"
NO_THREAD_CONTROL = (
    "this version of the openforage library cannot stop, pause or resume one thread; "
    "update it with `forager update`, or stop every thread with threads.stop and no id"
)


def threads_list(data_dir=None):
    payload = _call(lambda: _background().status(data_dir=data_dir))
    threads = [_thread(entry, payload) for entry in payload.get("threads") or []]
    return {
        "threads": threads,
        "cpu_cores_used": sum(1 for thread in threads if thread["state"] == "running"),
        "daily_rejections": daily_rejections(data_dir),
    }


def threads_start(template="genetic", threads=1, hypothesis=None, data_dir=None):
    if template not in TEMPLATES:
        raise bad_input(f"template must be one of {', '.join(TEMPLATES)}")
    count = int(threads)
    if not 1 <= count <= LOAD_POLICY_CAP:
        raise bad_input(f"during the closed beta a search runs at most {LOAD_POLICY_CAP} thread")
    if "signals" in registry.stopped():
        raise needs_action(SIGNALS_STOPPED)
    _call(lambda: openforage.start(algorithm=template, n_jobs=count, data_dir=data_dir))
    return {
        "ids": [str(lane) for lane in range(count)],
        "status": "started",
        "template": template,
        "threads": count,
        "hypothesis": hypothesis,
    }


def threads_stop(id=None, data_dir=None):
    if id is None:
        ids = [thread["id"] for thread in threads_list(data_dir)["threads"]]
        stop_library(data_dir)
        return {"status": "stopped", "ids": ids}
    _set(id, "stopped", data_dir)
    return {"status": "stopped", "ids": [str(id)]}


def threads_pause(id, data_dir=None):
    return _set(id, "paused", data_dir)


def threads_resume(id, data_dir=None):
    return _set(id, "running", data_dir)


def threads_scale(threads=None, settings=None, hypothesis=None, direct=False, caller=None, data_dir=None):
    if threads is None and settings is None:
        raise bad_input("threads.scale needs threads or settings")
    if direct and caller in ("signals", "views", "lead"):
        raise bad_input(DIRECT_FORBIDDEN)
    count = None
    if threads is not None:
        if type(threads) is not int or not 1 <= threads <= LOAD_POLICY_CAP:
            raise bad_input(f"during the closed beta a search runs at most {LOAD_POLICY_CAP} thread")
        count = threads
    if settings is not None:
        _check_thread_settings(settings, data_dir)
    result = {"ok": True, "threads": count or LOAD_POLICY_CAP, "cpu_cores": count or LOAD_POLICY_CAP}
    if settings is not None:
        if direct:
            _save_thread_settings(settings, untested=True)
            result["settings"] = settings
            result["untested"] = True
        else:
            started = experiment_tools.experiment_start(
                b={"settings": settings},
                hypothesis=hypothesis or "search settings change from threads.scale",
                caller=caller,
                data_dir=data_dir,
            )
            result["settings"] = settings
            result["experiment"] = started.get("id") or started.get("queue_position")
    return result


def threads_inspect(id, data_dir=None):
    number = _thread_id(id)
    listed = threads_list(data_dir)["threads"]
    found = next((entry for entry in listed if entry["id"] == str(number)), None)
    if found is None:
        known = ", ".join(entry["id"] for entry in listed) or "none"
        raise bad_input(f"threads.inspect: no search thread {number}; the threads are {known}")
    stored = _load_thread_settings()
    chosen = set_up.chosen()
    era_obj = None if chosen is None else {"market_id": chosen[0], "era_number": chosen[1]}
    exps = [
        {
            "id": row.get("id"),
            "campaign": row.get("campaign"),
            "hypothesis": row.get("hypothesis"),
            "share": row.get("share"),
            "sample": row.get("sample"),
            "effect": row.get("effect"),
            "matched": row.get("matched"),
            "label": row.get("label"),
            "decision": row.get("decision"),
            "playbook_entry": (row.get("b") or {}).get("proposal") if isinstance(row.get("b"), dict) else None,
        }
        for row in reversed(experiment_tools.records())
        if row.get("miner") == "signals"
    ]
    return {
        "id": found["id"],
        "template": found["template"],
        "settings": stored.get("settings") or {"mutation": None, "max_depth": None, "family_weights": None, "seed": None},
        "era": era_obj,
        "tried": found["tried"],
        "passed_local_checks": found["passed_local_checks"],
        "sent": found["sent"],
        "accepted": found["accepted"],
        "last_error": None,
        "experiments": exps,
    }


def _check_thread_settings(cfg, data_dir):
    if not isinstance(cfg, dict) or not cfg:
        raise bad_input("threads.scale: settings must be a non-empty object")
    extra = sorted(set(cfg) - set(ALLOWED_SETTINGS))
    if extra:
        raise bad_input(f"threads.scale: settings takes no {', '.join(extra)}")
    if "template" in cfg and cfg["template"] not in TEMPLATES:
        raise bad_input(f"threads.scale: template must be one of {', '.join(TEMPLATES)}")
    if "max_depth" in cfg:
        depth = cfg["max_depth"]
        if type(depth) is not int or depth < 0:
            raise bad_input("threads.scale: max_depth must be a whole number of 0 or more")
        try:
            rules = era_reads.era_rules(data_dir=data_dir)
            limit = (rules.get("limits") or {}).get("max_depth")
            if type(limit) is int and depth > limit:
                raise bad_input(f"threads.scale: max_depth {depth} exceeds the era's limit of {limit} (rule 3)")
        except ToolFailure:
            pass


def _settings_path():
    return app_settings.home() / "run" / "thread_settings.json"


def _save_thread_settings(cfg, untested):
    path = _settings_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    payload = {"settings": cfg, "untested": untested, "updated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")}
    tmp.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def _load_thread_settings():
    path = _settings_path()
    if not path.is_file():
        return {}
    try:
        val = json.loads(path.read_text(encoding="utf-8"))
        return val if isinstance(val, dict) else {}
    except ValueError:
        return {}


def _set(thread, state, data_dir):
    number = _thread_id(thread)
    control = getattr(_background(), "set_thread_state", None)
    if control is None:
        raise needs_action(NO_THREAD_CONTROL)
    known = [entry["id"] for entry in threads_list(data_dir)["threads"]]
    if known and str(number) not in known:
        raise bad_input(f"no search thread {number}; the threads are {', '.join(known)}")
    answer = _call(lambda: control(number, state, data_dir=data_dir))
    return {"id": str(answer["id"]), "state": answer["state"]}


def _thread_id(value):
    try:
        return int(value)
    except (TypeError, ValueError) as error:
        raise bad_input(f"a thread id is a whole number, not {value!r}") from error


def _thread(entry, payload):
    at = entry.get("last_activity_ms")
    return {
        "id": str(entry.get("id")),
        "template": payload.get("algorithm"),
        "state": entry.get("state"),
        "tried": entry.get("tried", 0),
        "evaluated": entry.get("evaluated", 0),
        "passed_local_checks": entry.get("passed_local_checks"),
        "sent": entry.get("sent"),
        "accepted": None,
        "last_activity": None if at is None else datetime.fromtimestamp(at / 1000, timezone.utc).isoformat(),
    }


def _background():
    return importlib.import_module("openforage.background")
