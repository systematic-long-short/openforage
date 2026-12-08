import json
import os

from forager_runtime import messages
from forager_skills import daemon, earnings, playbook, settings, settings_tools, spend, threads, wallet
from forager_skills.errors import ToolFailure, bad_input

TRANSCRIPT_LIMIT = 60
RESULT_CHARS = 160
AGENTS = ("lead", "signals", "views")


def _rows(path):
    if not path.is_file():
        return []
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    return rows


def _said(reader, sender, kind):
    return [{"at": row["at"], "kind": kind, "text": row["text"]} for row in _rows(messages.folder() / f"{reader}.jsonl") if row.get("from") == sender]


def _words(key):
    return str(key).replace("_", " ")


def _scalar(value):
    return value is not None and not isinstance(value, (dict, list))


def _nested(key, value):
    if isinstance(value, list):
        return f"{_words(key)} {len(value)}"
    inner = " ".join(f"{_words(name)} {item}" for name, item in value.items() if _scalar(item))
    return f"{_words(key)}: {inner}" if inner else ""


def _brief(value):
    if isinstance(value, dict) and "ok" in value:
        return _brief(value.get("value")) if value.get("ok") else f"refused: {(value.get('error') or {}).get('message', value)}"
    if isinstance(value, list):
        noun = "message" if value and all(isinstance(item, dict) and "from" in item for item in value) else "item"
        return f"{len(value)} {noun}" + ("" if len(value) == 1 else "s")
    if isinstance(value, dict):
        parts = [f"{_words(key)} {item}" if _scalar(item) else _nested(key, item) for key, item in value.items() if item is not None]
        return " · ".join(part for part in parts if part)
    return str(value)


def _short(result):
    text = _brief(result)
    return text if len(text) <= RESULT_CHARS else text[: RESULT_CHARS - 1] + "…"


def _tool_lines():
    folder = settings.home() / "sessions" / "lead"
    paths = sorted(folder.glob("*.jsonl")) if folder.is_dir() else []
    return [{"at": row["at"], "kind": "tool", "name": row["call"], "text": _short(row.get("result"))}
            for path in paths for row in _rows(path) if row.get("call")]


def _transcript(limit):
    items = _said("lead", "person", "user") + _said("person", "lead", "ai") + _tool_lines()
    return sorted(items, key=lambda item: item["at"])[-limit:]


def _status():
    try:
        return daemon.status()
    except ToolFailure as failure:
        return {"unavailable": str(failure)}


def _playbooks():
    shown = playbook.playbook_show()
    return {miner: {"version": book["version"], "updated_at": book["updated_at"]} for miner, book in shown.items()}


def _daemon_started():
    try:
        state = json.loads((settings.home() / "run" / "daemon.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return state.get("started_at_ms") if state.get("phase") == "running" else None


def _models(values, last):
    chosen = values.get("models", {})
    return {agent: chosen.get(agent) or chosen.get("default") or last.get(agent) for agent in AGENTS}


def lead_view(limit=TRANSCRIPT_LIMIT):
    values = settings.read()
    ledger = spend.today(values)
    return {
        "transcript": _transcript(int(limit)),
        "status": _status(),
        "playbooks": _playbooks(),
        "models": _models(values, ledger["last_model"]),
        "spend": {key: ledger[key] for key in ("spent_today_usd", "tokens_today", "by_agent", "tokens_by_agent")},
        "daemon_started_at_ms": _daemon_started(),
        "payouts": earnings.kept_payouts(),
        "set_up": bool(values.get("terms", {}).get("accepted_at")),
        "has_wallet": _has_wallet(),
        "wake_effects": settings_tools.settings_read()["agents"]["wake_effects"],
        "unread": messages.unread_count("lead"),
    }


def _has_wallet():
    try:
        wallet.wallet_show()
    except ToolFailure:
        return False
    return True


def lead_ask(text):
    question = str(text).strip()
    if not question:
        raise bad_input("ask the Lead something")
    return messages.send("person", "lead", question)


def _latest_note(agent):
    folder = settings.home() / "sessions" / agent
    paths = sorted(folder.glob("*.jsonl"), key=lambda path: path.stat().st_mtime) if folder.is_dir() else []
    for path in reversed(paths):
        for row in reversed(_rows(path)):
            report = (row.get("end") or {}).get("report")
            if report:
                return {"at": row["at"], "text": report}
    return None


def signals_view():
    try:
        listed = threads.threads_list()
    except ToolFailure as failure:
        listed = {"unavailable": str(failure)}
    values = settings.read()
    ledger = spend.today(values)
    status = _status()
    return {
        "signals": status.get("miners", {}).get("signals", {}),
        "warnings": status.get("warnings", []),
        "verdicts": status.get("signal_verdicts"),
        "submitted": status.get("signals_submitted"),
        "threads": listed,
        "hardware": settings_tools.settings_read()["hardware"],
        "spent_today_usd": ledger["by_agent"].get("signals", 0.0),
        "models": _models(values, ledger["last_model"]),
        "note": _latest_note("signals"),
    }


def models_view():
    from forager_runtime import supervisor
    from forager_runtime.supervisor import SupervisorFailure

    try:
        listed = supervisor.call("providers.list")
    except SupervisorFailure as failure:
        return {"unavailable": str(failure)}
    variables = daemon.PROVIDER_VARIABLES
    found = sorted(name for name, variable in variables.items() if os.environ.get(variable))
    return {**listed, "environment": found}


def _decisions():
    shown = playbook.playbook_show()
    rows = [{**row, "miner": miner} for miner, book in shown.items() for row in book["history"]]
    return sorted(rows, key=lambda row: row["at"], reverse=True)[:4]


def supervisor_view():
    values = settings.read()
    status = _status()
    ledger = spend.today(values)
    return {
        "supervisor": status.get("supervisor", {}),
        "spent_today_usd": ledger["spent_today_usd"],
        "cap_usd": status.get("budget", {}).get("cap_usd"),
        "owed": (status.get("earnings") or {}).get("owed"),
        "earnings_error": (status.get("earnings") or {}).get("error"),
        "decisions": _decisions(),
        "run_code": bool(values.get("agents", {}).get("run_code", True)),
        "unavailable": status.get("unavailable"),
    }
