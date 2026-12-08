import json
import os
import time

from forager_skills import settings

FIRST_SEEN = "warnings.json"
NETWORK = ("NetworkError", "ConnectionError", "not answering", "unreachable")
UPDATE = ("LibraryUpdateRequired", "library_update_required")
PAUSED = ("backoff", "interrupted")


def _warning(cause, level, text, exit_code=None):
    return {"cause": cause, "level": level, "text": text, "exit": exit_code}


def _no_model_key(providers):
    folder = settings.home() / "auth"
    connected = [path.stem for path in folder.glob("*.key")] if folder.is_dir() else []
    if providers or connected:
        return []
    return [_warning("no_model_key", "info", "No model key. No agent runs: the search threads keep their last settings. Add a key with /connect.")]


def _budgets(values, budget):
    spent = budget.get("spent_by_agent_usd", {})
    starts = str(values.get("budget", {}).get("day_starts_at", "00:00"))
    found = []
    for agent, cap in sorted(budget.get("agents", {}).items()):
        if cap > 0 and spent.get(agent, 0.0) >= cap:
            name = agent.capitalize()
            text = f"The {name} budget is used up for today (${cap:.2f}). {name} pauses until {starts} UTC. Open /budget to change it."
            found.append(_warning(f"budget_{agent}", "warning", text, 5))
    return found


def gigabytes(value):
    return round(value / 1e9, 1) if isinstance(value, (int, float)) else None


def _market_data(payload):
    progress = payload.get("data_download_progress") or {}
    if progress.get("phase") not in PAUSED:
        return []
    done, total = gigabytes(progress.get("completed_bytes")), gigabytes(progress.get("total_bytes"))
    known = None not in (done, total) and progress["total_bytes"]
    where = f" at {done:.1f} of {total:.1f} GB" if known else ""
    return [_warning("market_data_paused", "info", f"Market data paused{where}. It resumes when the network returns. Nothing is lost.")]


def _errors(payload):
    said = [item if isinstance(item, str) else json.dumps(item) for item in payload.get("recent_errors") or []]
    if payload.get("terminal_failure"):
        said.append(json.dumps(payload["terminal_failure"]))
    found = []
    if any(word in text for text in said for word in UPDATE):
        found.append(_warning("version_too_old", "error", "This version is too old for the server. Submissions are paused. Install the new release.", 3))
    if said and any(word in said[-1] for word in NETWORK):
        found.append(_warning("server_not_answering", "warning", "The server is not answering. Search threads keep running; submissions wait in a queue.", 4))
    return found


def _ordered(found):
    path = settings.home() / "run" / FIRST_SEEN
    try:
        seen = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        seen = {}
    now = int(time.time() * 1000)
    kept = {item["cause"]: seen.get(item["cause"], now) for item in found}
    if not os.environ.get("FORAGER_SUPERVISOR_SOCKET"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(kept), encoding="utf-8")
    return sorted(({**item, "since_ms": kept[item["cause"]]} for item in found), key=lambda item: -item["since_ms"])


def current(payload, values, budget, providers):
    return _ordered(_errors(payload) + _budgets(values, budget) + _market_data(payload) + _no_model_key(providers))
