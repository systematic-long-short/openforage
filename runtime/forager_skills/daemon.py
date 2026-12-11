import gc
import importlib
import json
import os
import threading
import time
import traceback
from pathlib import Path

import openforage
from openforage.config.settings import resolve_data_dir

from forager_runtime import messages, supervisor
from forager_skills import budget_tools, doctor, locks, playbook, registry, settings, settings_tools, supervisor_tools, wallet, warning_states
from forager_skills.errors import ToolFailure, bad_input, needs_action, server_unavailable

SUBMISSIONS_NOT_READ = "the latest submissions are read from the server, which this build does not do yet"
TERMS = (
    "OpenForage's Terms and Conditions are at https://openforage.ai/terms and the privacy notice "
    "at https://openforage.ai/privacy. Start again with --accept-terms to accept them."
)
VIEWS_NOT_BUILT = "The Views miner is not in this build of the Forager Agent; start with --miners signals."
PROVIDER_VARIABLES = {
    "openrouter": "OPENROUTER_API_KEY",
    "anthropic": "ANTHROPIC_API_KEY",
    "openai": "OPENAI_API_KEY",
    "google": "GOOGLE_API_KEY",
    "moonshot": "MOONSHOT_API_KEY",
}
SERVER_SECONDS = 130
DAILY_WAIT_SECONDS = 10
DAILY_FRESH_MS = 60_000
NOT_REPORTED = "not_reported_by_library"
NO_ANSWER = "The server did not answer within {seconds} seconds; it may be down."
MAY_ARRIVE = " This submit may still reach it, so whether it arrived is not known yet: send the same signal again unchanged, and if it arrived, the answer says it was already submitted."


def start(miners=None, budget=None, accept_terms=False, data_dir=None, models=None, cpu=None, memory=None, split=None, rules_dir=None):
    values = settings.read()
    chosen = _chosen_miners(miners, values)
    _require_terms(values, accept_terms)
    if budget is not None:
        values.setdefault("budget", {})["owner_cap_usd"] = _budget(budget)
    _apply_start_flags(values, models=models, cpu=cpu, memory=memory, split=split, rules_dir=rules_dir)
    values["miners"] = list(chosen)
    settings.write(values)
    for miner in chosen:
        playbook.ensure(miner)
    address = reach(lambda: openforage.register(data_dir=data_dir)).address
    payload = start_search(data_dir)
    registry.mark(settings.KNOWN_MINERS, False)
    hardware = settings_tools.settings_read()["hardware"]
    sharing = settings_tools.settings_read()["sharing"]
    return {"status": "started", "wallet": address, "hardware": hardware, "sharing": sharing, **_report(payload, values, chosen)}


def _apply_start_flags(values, models=None, cpu=None, memory=None, split=None, rules_dir=None):
    for item in models or ():
        agent, sep, model_id = str(item).partition("=")
        agent = agent.strip().lower()
        model_id = model_id.strip()
        if not sep or agent not in ("lead", "signals", "views") or "/" not in model_id:
            raise bad_input(f"--model {item!r} must be <agent>=<provider>/<model>")
        values.setdefault("models", {})[agent] = model_id
    if cpu is not None:
        if int(cpu) < 1:
            raise bad_input("--cpu must be a positive integer")
        values.setdefault("hardware", {})["cpu_cores"] = int(cpu)
    if memory is not None:
        if float(memory) < 1:
            raise bad_input("--memory must be at least 1 GB")
        values.setdefault("hardware", {})["memory_gb"] = int(round(float(memory)))
    if split:
        parsed = {}
        for part in str(split).split(","):
            name, sep, raw = part.partition("=")
            name = name.strip().lower()
            if not sep or name not in ("signals", "views") or not raw.strip().isdigit():
                raise bad_input("--split must be signals=P,views=P with integer percentages")
            parsed[name] = int(raw.strip())
        if sum(parsed.values()) != 100:
            raise bad_input("--split percentages must sum to 100")
        values.setdefault("hardware", {})["split"] = {
            "signals": parsed.get("signals", 0),
            "views": parsed.get("views", 0),
        }
    if rules_dir:
        values["rules_dir"] = str(Path(rules_dir).expanduser())


_STATUS_CACHE_LOCK = threading.Lock()
_STATUS_CACHE = {}
_STATUS_CACHE_TTL_S = 2.0


def _invalidate_library_status_cache():
    with _STATUS_CACHE_LOCK:
        _STATUS_CACHE.clear()


def start_search(data_dir=None):
    _invalidate_library_status_cache()
    payload = _start_engine(data_dir)
    _refuse_configuration(payload)
    _invalidate_library_status_cache()
    return payload


def stop_library(data_dir=None):
    _invalidate_library_status_cache()
    if _engine_state().get("running"):
        res = supervisor.call("engine.stop")
        _invalidate_library_status_cache()
        return res
    if (settings.home() / "run" / "engine.json").exists():
        return {"running": False, "reason": "engine_gone"}
    payload = _call(lambda: _library_status(data_dir, fresh=True))
    if not payload.get("running"):
        return payload
    res = _call(lambda: openforage.stop(data_dir=data_dir))
    _invalidate_library_status_cache()
    return res


def _library_status(data_dir, fresh=False):
    key = (str(settings.home()), None if data_dir is None else str(data_dir))
    if not fresh and os.environ.get("FORAGER_NO_STATUS_CACHE") != "1":
        now = time.monotonic()
        with _STATUS_CACHE_LOCK:
            cached = _STATUS_CACHE.get(key)
            if cached is not None and (now - cached[0]) < _STATUS_CACHE_TTL_S:
                return dict(cached[1])
    result = importlib.import_module("openforage.background").status(data_dir=data_dir)
    with _STATUS_CACHE_LOCK:
        _STATUS_CACHE[key] = (time.monotonic(), dict(result))
    return result


def _start_engine(data_dir):
    try:
        engine = supervisor.call("engine.start", {"data_dir": str(resolve_data_dir(data_dir))})
    except supervisor.SupervisorFailure as failure:
        if failure.kind != "sandbox_off":
            raise
        return _call(lambda: openforage.start(data_dir=data_dir))
    return {**_call(lambda: _library_status(data_dir)), "running": True, "engine": engine}


def _engine_state():
    if not supervisor.running():
        return {"running": False}
    return supervisor.call("engine.state")


def library_payload(data_dir=None):
    payload = _call(lambda: _library_status(data_dir))
    if _engine_state().get("running"):
        return {**payload, "running": True}
    return payload


def status(data_dir=None):
    payload = library_payload(data_dir)
    values = settings.read()
    chosen = tuple(values.get("miners", ["signals"]))
    return {**payload, "wallet": _wallet(data_dir), "data_download_progress": _progress(payload), **_report(payload, values, chosen), "daily_rejections": daily_rejections(data_dir)}


def _wallet(data_dir):
    try:
        return wallet.wallet_show(data_dir)["address"]
    except ToolFailure:
        return None


def _progress(payload):
    progress = payload.get("data_download_progress") or {}
    total = progress.get("total_bytes") if progress.get("total_bytes_known", True) else None
    return {**progress, "done_gb": warning_states.gigabytes(progress.get("completed_bytes")), "total_gb": warning_states.gigabytes(total)}


def _report(payload, values, chosen):
    budget = budget_tools.summary()
    providers = [name for name, variable in PROVIDER_VARIABLES.items() if os.environ.get(variable)]
    return {
        "warnings": warning_states.current(payload, values, budget, providers),
        "miners": registry.states(payload, chosen, registry.stopped()),
        "budget": budget,
        "providers": providers,
        "daemon": _daemon_state(),
        "playbooks": {miner: {"version": book["version"], "updated": book["updated_at"]} for miner, book in playbook.playbook_show().items()},
        "submissions": None,
        "submissions_reason": SUBMISSIONS_NOT_READ,
        "messages_for_you": {"unread": messages.unread_count("person"), "latest": _latest_for_person()},
        "supervisor": supervisor_tools.block(),
        "objectives": {
            "signals": {"name": "signal_score", "value": None, "trend": None, "reason": "no_results_yet"},
            "views": {"name": "view_score", "value": None, "trend": None, "reason": "not_chosen" if locks.views_open() else "views_locked"},
        },
    }


def _daemon_state():
    try:
        state = json.loads((settings.home() / "run" / "daemon.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"running": False}
    pid = state.get("pid")
    alive = isinstance(pid, int) and doctor._pid_alive(pid) and state.get("state") == "running"
    return {
        "running": alive,
        "waking": state.get("waking") if alive else None,
        "heartbeat_min": state.get("heartbeat_min"),
        "wakes": state.get("wakes", {}),
        "next_wake_at_ms": state.get("next_wake_at_ms") if alive else None,
    }


def _latest_for_person():
    path = messages.folder() / "person.jsonl"
    lines = path.read_text(encoding="utf-8").splitlines() if path.is_file() else []
    return json.loads(lines[-1]) if lines else None


def _chosen_miners(miners, values):
    names = tuple(dict.fromkeys(miners)) if miners else tuple(values.get("miners", ["signals"]))
    registry.check_names(names)
    if "views" in names:
        raise needs_action(VIEWS_NOT_BUILT)
    return names


def _require_terms(values, accept_terms):
    if values.get("terms", {}).get("accepted_at"):
        return
    if not accept_terms:
        raise needs_action(TERMS)
    values["terms"] = {"accepted_at": settings.now()}


def _budget(value):
    amount = float(value)
    if amount <= 0:
        raise bad_input("--budget must be a positive number of US dollars a day")
    return amount


def _refuse_configuration(payload):
    if payload.get("status") in {"error", "refused"}:
        raise needs_action(str(payload.get("reason") or payload.get("message") or "the library refused to start"))


def _call(action):
    try:
        return action()
    except _network_errors() as error:
        raise server_unavailable(str(error)) from error
    except _library_errors() as error:
        raise needs_action(str(error)) from error


def _bounded(action, may_arrive=False, seconds=SERVER_SECONDS):
    done = {}

    def attempt():
        try:
            done["value"] = action()
        except BaseException as error:
            if error.__traceback__ is not None:
                traceback.clear_frames(error.__traceback__)
            done["error"] = error
        finally:
            gc.collect()

    worker = threading.Thread(target=attempt, name="forager-server-call", daemon=True)
    worker.start()
    worker.join(seconds)
    if worker.is_alive():
        raise server_unavailable(NO_ANSWER.format(seconds=seconds) + (MAY_ARRIVE if may_arrive else ""))
    if "error" in done:
        raise done["error"]
    return done.get("value")


def reach(action):
    return _call(lambda: _bounded(action))


def daily_rejections(data_dir=None):
    reader = getattr(openforage, "daily_limits", None)
    if reader is None:
        return _uncounted(NOT_REPORTED)
    address = _wallet(data_dir)
    kept = _daily_kept(address)
    if kept is not None:
        return kept
    counted = _daily_read(reader, data_dir)
    _daily_keep(address, counted)
    return counted


def _daily_read(reader, data_dir):
    try:
        pair = _bounded(lambda: _signed_read(reader, data_dir), seconds=DAILY_WAIT_SECONDS)
    except ToolFailure as failure:
        return _uncounted("server_unavailable" if failure.kind == "server_unavailable" else "not_signed_in")
    except (ConnectionError, *_network_errors()):
        return _uncounted("server_unavailable")
    except (*_library_errors(), RuntimeError) as error:
        return _uncounted(str(getattr(error, "reason", "") or type(error).__name__))
    return {"counter": pair["counter"], "used": pair["used"], "limit": pair["limit"], "reason": None, "read_at_ms": _now_ms()}


def _signed_read(reader, data_dir):
    from forager_skills import server

    server._sign_in(data_dir)
    return reader()


def _uncounted(reason):
    return {"counter": None, "used": None, "limit": None, "reason": reason}


def _daily_path():
    return settings.home() / "run" / "daily-rejections.json"


def _daily_kept(address):
    try:
        kept = json.loads(_daily_path().read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(kept, dict) or kept.get("wallet") != address:
        return None
    age = _now_ms() - kept.get("kept_at_ms", 0)
    return kept.get("pair") if 0 <= age < DAILY_FRESH_MS else None


def _daily_keep(address, counted):
    path = _daily_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    staged = path.with_name(f".{path.name}.{os.getpid()}")
    staged.write_text(json.dumps({"wallet": address, "kept_at_ms": _now_ms(), "pair": counted}), encoding="utf-8")
    os.replace(staged, path)


def _now_ms():
    return int(time.time() * 1000)


def _network_errors():
    kind = getattr(importlib.import_module("openforage.auth"), "NetworkError", None)
    return (kind,) if isinstance(kind, type) else (ConnectionError,)


def _library_errors():
    library = getattr(importlib.import_module("openforage.errors"), "OpenForageError", None)
    settings_err = getattr(importlib.import_module("openforage.config.settings"), "SettingsError", None)
    extra = []
    for mod_name, cls_name in (
        ("openforage.local_server.errors", "LocalServerError"),
        ("openforage.local_server", "LocalServerSubmissionContextError"),
    ):
        try:
            cls = getattr(importlib.import_module(mod_name), cls_name, None)
            if isinstance(cls, type):
                extra.append(cls)
        except Exception:
            pass
    kinds = tuple(kind for kind in (library, settings_err, *extra) if isinstance(kind, type))
    return kinds or (RuntimeError,)
