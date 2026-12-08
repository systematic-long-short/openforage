import datetime

from forager_runtime import supervisor
from forager_skills import (
    earnings,
    experiment_tools,
    locks,
    playbook,
    registry,
    settings,
    stack_tools,
    threads,
)
from forager_skills.errors import ToolFailure, bad_input

MINERS = ("signals", "views")
NAMES = {"signals": "signal_score", "views": "view_score"}
MIN_DAYS = 1
MAX_DAYS = 90
FLAT_EXPERIMENTS = 5


def objective_read(miner=None, days=30, data_dir=None):
    if miner is not None and miner not in MINERS:
        raise bad_input("objective.read: miner must be signals or views")
    if type(days) is not int or not MIN_DAYS <= days <= MAX_DAYS:
        raise bad_input(f"objective.read: days must be a whole number from {MIN_DAYS} to {MAX_DAYS}")
    wanted = (miner,) if miner is not None else MINERS
    configured = settings.read()
    chosen = set(configured.get("miners") or [])
    judged = supervisor.running()
    records = experiment_tools.records()
    result = {name: _miner_objective(name, days, chosen, judged, records, data_dir) for name in wanted}
    return result[miner] if miner is not None else result


def _miner_objective(miner, days, chosen, judged, records, data_dir):
    reason = _unavailable_reason(miner, chosen)
    live = _live_experiment(miner, judged, records)
    checks = _signals_checks(data_dir) if miner == "signals" else _views_checks()
    funnel = _signals_funnel(data_dir) if miner == "signals" else _views_funnel()
    climb = _climb(miner, records)
    out = {
        "name": NAMES[miner],
        "value": None,
        "reason": reason,
        "trend": None,
        "history": _empty_history(days),
        "experiment": live,
        "checks": checks,
        "funnel": funnel,
        "climb": climb,
    }
    if miner == "signals":
        out["per_cpu_hour"] = None
    return out


def _unavailable_reason(miner, chosen):
    if miner == "views" and not locks.views_open():
        return "views_locked"
    if miner not in chosen:
        return "not_chosen"
    if not _has_model_key():
        return "no_model_key"
    return "no_results_yet"


def _has_model_key():
    auth = settings.home() / "auth"
    if auth.is_dir() and any(path.suffix == ".key" for path in auth.iterdir()):
        return True
    if supervisor.running():
        try:
            listed = supervisor.call("providers.list")
            return bool(listed.get("connected"))
        except supervisor.SupervisorFailure:
            return False
    return False


def _empty_history(days):
    today = datetime.datetime.now(datetime.UTC).date()
    return [
        {"day": (today - datetime.timedelta(days=offset)).isoformat(), "value": None}
        for offset in range(days - 1, -1, -1)
    ]


def _live_experiment(miner, judged, records):
    live = [row for row in records if row.get("miner") == miner and row.get("state") in experiment_tools.LIVE]
    if not live:
        return None
    row = experiment_tools.progressed(live[-1], judged)
    effect = row.get("effect") if isinstance(row.get("effect"), dict) else None
    shown_effect = (
        {key: effect.get(key) for key in ("name", "delta", "low", "high")}
        if effect is not None
        else None
    )
    return {"id": row.get("id"), "effect": shown_effect}


def _signals_checks(data_dir):
    earned_30d = None
    try:
        listed = earnings.earnings_records(limit=500, data_dir=data_dir)
        earned_30d = _earned_last_30_days(listed.get("records") or [])
    except ToolFailure:
        earned_30d = None
    return {"earned_30d": earned_30d, "os_pass_rate": None, "pending": None}


def _earned_last_30_days(rows):
    cutoff = datetime.datetime.now(datetime.UTC) - datetime.timedelta(days=30)
    total = 0
    seen = False
    for row in rows:
        if not isinstance(row, dict):
            continue
        at = _timestamp(row.get("recorded_at") or row.get("created_at") or row.get("at"))
        if at is not None and at < cutoff:
            continue
        amount = row.get("amount_atomic") or row.get("atomic")
        if type(amount) is int:
            total += amount
            seen = True
    if not seen:
        return None
    return {"atomic": total, "currency": "USDC", "decimals": 6}


def _timestamp(value):
    if not isinstance(value, str):
        return None
    try:
        dt = datetime.datetime.fromisoformat(value.replace("Z", "+00:00"))
        return dt if dt.tzinfo else dt.replace(tzinfo=datetime.UTC)
    except ValueError:
        return None


def _views_checks():
    return {"calibration_error": None, "scoring_gap": None, "pending": None}


def _signals_funnel(data_dir):
    tried = passed = sent = None
    try:
        listed = threads.threads_list(data_dir=data_dir)["threads"]
        if listed:
            tried = sum(int(item.get("tried") or 0) for item in listed)
            passed_vals = [item.get("passed_local_checks") for item in listed if type(item.get("passed_local_checks")) is int]
            sent_vals = [item.get("sent") for item in listed if type(item.get("sent")) is int]
            passed = sum(passed_vals) if passed_vals else None
            sent = sum(sent_vals) if sent_vals else None
    except ToolFailure:
        pass
    return {
        "tried": tried,
        "passed_local_checks": passed,
        "sent": sent,
        "accepted": None,
        "useful": None,
        "paid": None,
        "by_algorithm": {},
        "by_family": {},
    }


def _views_funnel():
    listed = stack_tools.pipeline_list()
    views = listed.get("views") or []
    drafted = sum(int(item["drafted"]) for item in views if type(item.get("drafted")) is int) or None
    checked = sum(int(item["checked"]) for item in views if type(item.get("checked")) is int) or None
    submitted = sum(int(item["submitted"]) for item in views if type(item.get("submitted")) is int) or None
    return {
        "drafted": drafted,
        "checked": checked,
        "submitted": submitted,
        "admitted": None,
        "settled": None,
        "points": None,
        "by_pipeline": {},
        "by_model": {},
        "by_pair": {},
    }


def _climb(miner, records):
    kept = []
    try:
        rows = playbook._rows(miner)
    except ValueError:
        rows = []
    for row in rows:
        if row.get("version", 0) <= 1 or row.get("outcome") != "kept":
            continue
        exp = row.get("experiment") if isinstance(row.get("experiment"), dict) else {}
        entries = row.get("entries") or []
        entry_id = entries[0].get("id") if entries and isinstance(entries[0], dict) else None
        kept.append(
            {
                "version": row.get("version"),
                "entry": entry_id,
                "experiment": exp.get("id"),
                "effect": exp.get("effect"),
                "long_run": row.get("long_run"),
            }
        )
    decided = [row for row in records if row.get("miner") == miner and row.get("state") not in experiment_tools.LIVE]
    since_last_keep = 0
    for row in reversed(decided):
        if row.get("state") == "kept":
            break
        since_last_keep += 1
    stopped = miner in registry.stopped()
    if stopped:
        state, reason = "paused", "miner_stopped"
    elif miner == "views" and not locks.views_open():
        state, reason = "paused", "views_locked"
    elif since_last_keep >= FLAT_EXPERIMENTS:
        state, reason = "flat", f"{since_last_keep} experiments decided since the last keep"
    elif kept:
        state, reason = "climbing", None
    else:
        state, reason = "flat", "no kept playbook changes yet"
    return {"kept": kept, "since_last_keep": since_last_keep, "state": state, "reason": reason}
