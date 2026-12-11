import json
import os
import re
import threading
import time
from functools import reduce
from operator import add

from forager_runtime import supervisor
from forager_skills import settings, settings_tools
from forager_skills.errors import needs_action

AGENTS = ("lead", "signals", "views")
DAY_MS = 24 * 60 * 60 * 1000
CLOCK = re.compile(r"([+-]?[0-9]+):([+-]?[0-9]+)")
LEDGER = "spend_ledger.jsonl"
RAISE = "raising the owner cap needs a person at the terminal to confirm it: run `forager settings set budget.owner_cap_usd <amount>`"


_REPORT_CACHE_LOCK = threading.Lock()
_REPORT_CACHE = {}
_REPORT_CACHE_TTL_S = 1.0


def invalidate_report_cache():
    with _REPORT_CACHE_LOCK:
        _REPORT_CACHE.clear()


def report():
    home_key = str(settings.home())
    if os.environ.get("FORAGER_NO_STATUS_CACHE") != "1":
        now = time.monotonic()
        with _REPORT_CACHE_LOCK:
            cached = _REPORT_CACHE.get(home_key)
            if cached is not None and (now - cached[0]) < _REPORT_CACHE_TTL_S:
                return dict(cached[1])
    if supervisor.running():
        res = supervisor.call("budget.read")
        with _REPORT_CACHE_LOCK:
            _REPORT_CACHE[home_key] = (time.monotonic(), dict(res))
        return res
    values = settings.read()
    owner_cap = settings.owner_cap(values)
    started = day_start_ms(values)
    spent = _spent_since(started)
    return {
        "owner_cap_usd": owner_cap,
        "caps_usd": _caps(values, owner_cap),
        "spent_usd": spent,
        "spent_total_usd": total(spent.values()),
        "day_started_at_ms": started,
    }


def summary():
    current = report()
    return {
        "spent_usd": current["spent_total_usd"],
        "cap_usd": total(current["caps_usd"].values()),
        "owner_cap_usd": current["owner_cap_usd"],
        "agents": current["caps_usd"],
        "spent_by_agent_usd": current["spent_usd"],
    }


def total(amounts):
    return reduce(add, amounts, 0.0)


def budget_get(agent=None):
    current = report()
    names = (*AGENTS, "owner") if agent is None else (agent,)
    return {"budgets": [_row(name, current) for name in names]}


def budget_set(agent, cap_usd):
    cap = float(cap_usd)
    if agent == "owner":
        return _set_owner(cap)
    values = settings.read()
    values.setdefault("budget", {}).setdefault("caps", {})[agent] = cap
    settings_tools._check_caps(values)
    if supervisor.running():
        res = supervisor.call("budget.set", {"agent": agent, "cap_usd": cap})
        invalidate_report_cache()
        return res
    settings_tools.settings_set({f"budget.{agent}": repr(cap)})
    invalidate_report_cache()
    return {"agent": agent, "cap_usd": cap}


def _set_owner(cap):
    if cap > settings.owner_cap(settings.read()):
        raise needs_action(RAISE)
    settings_tools.settings_set({"budget.owner_cap_usd": repr(cap)})
    invalidate_report_cache()
    return {"agent": "owner", "cap_usd": cap}


def _row(name, current):
    if name == "owner":
        return {"agent": name, "cap_usd": current["owner_cap_usd"], "spent_usd": current["spent_total_usd"], "earnings_share": 0.0}
    return {"agent": name, "cap_usd": current["caps_usd"].get(name, 0.0), "spent_usd": current["spent_usd"].get(name, 0.0)}


def _caps(values, owner_cap):
    shares = settings.agent_caps(values.get("miners") or ["signals"], owner_cap)
    chosen = values.get("budget", {}).get("caps", {})
    return {agent: min(float(chosen.get(agent, share)), owner_cap) for agent, share in sorted(shares.items())}


def day_start_ms(values):
    now_ms = time.time_ns() // 1_000_000
    offset = _minutes_after_midnight(values.get("budget", {}).get("day_starts_at")) * 60_000
    return now_ms - (now_ms - offset) % DAY_MS


def _minutes_after_midnight(text):
    clock = CLOCK.fullmatch(text) if isinstance(text, str) else None
    if clock is None:
        return 0
    hours, minutes = int(clock.group(1)), int(clock.group(2))
    return hours * 60 + minutes if 0 <= hours < 24 and 0 <= minutes < 60 else 0


def _spent_since(since_ms):
    spent = {}
    for entry in entries():
        if entry["at_ms"] >= since_ms:
            spent[entry["agent"]] = spent.get(entry["agent"], 0.0) + entry["cost_usd"]
    return dict(sorted(spent.items()))


def entries():
    target = settings.home() / LEDGER
    try:
        lines = target.read_text(encoding="utf-8").splitlines()
    except FileNotFoundError:
        return []
    return [_entry(target, line) for line in lines]


def _entry(target, line):
    try:
        entry = json.loads(line)
        at_ms, agent, cost = entry["at_ms"], entry["agent"], entry["cost_usd"]
    except (ValueError, KeyError, TypeError) as error:
        raise needs_action(f"{target}: a line cannot be read ({error})") from error
    if type(at_ms) is not int or type(agent) is not str or type(cost) not in (int, float):
        raise needs_action(f"{target}: a line cannot be read (at_ms, agent or cost_usd has the wrong kind)")
    return {**entry, "cost_usd": float(cost)}
