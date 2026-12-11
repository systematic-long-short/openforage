from forager_skills import file_lock as fcntl
import hashlib
import json
import os
from contextlib import contextmanager
from datetime import datetime, timezone

from forager_runtime import supervisor
from forager_skills import experiment_tools, playbook
from forager_skills.errors import bad_input, needs_action

FOLDER = "campaigns"
OPENING = "campaign.json"
TRANSITIONS = "transitions.jsonl"
PROTOCOL = "protocol.jsonl"
STAGES = "stages.jsonl"
REPORT = "report.json"
INITIAL = "bootstrapping"
ACTIVE = ("bootstrapping", "baseline", "research", "experiment", "comparison")
HOLDS = ("paused", "needs-input")
ENDS = ("exhausted", "stopped", "completed")
STATES = ACTIVE + HOLDS + ENDS
DEFINITION = "openforage-campaign-state-machine, revision 2026-09-22"
OWNERS = {None: "local", "mcp": "mcp", "signals": "signals", "lead": "lead", "views": "views"}
SIGNALS = "signals"
UNWRITABLE = "The playbook cannot be written from here, so nothing was recorded; a sandboxed wake reads the playbook but cannot write it yet"
SUBMISSIONS_UNREAD = "The library keeps the submission records and this version does not read them, so sent, pending and settled counts are unknown, not zero."


def stamp():
    return datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z")


def owner(caller):
    return OWNERS.get(caller, caller)


def local_in_a_wake(caller):
    return caller is None and bool(os.environ.get(supervisor.CHANNEL))


def digest(value):
    text = json.dumps(value, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(text.encode("utf-8")).hexdigest()[:16]


def root():
    return playbook._root() / FOLDER


@contextmanager
def locked():
    folder = root()
    try:
        folder.mkdir(parents=True, exist_ok=True)
        with (folder / ".lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            yield folder
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def ids():
    folder = root()
    if not folder.is_dir():
        return []
    named = [entry.name for entry in folder.iterdir() if entry.is_dir() and entry.name[:2] == "C-" and entry.name[2:].isdigit()]
    return sorted(named, key=lambda name: int(name[2:]))


def read_json(path):
    try:
        value = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise needs_action(f"{path} cannot be read ({error})") from error
    if not isinstance(value, dict):
        raise needs_action(f"{path} is not a campaign record")
    return value


def write_json(path, value):
    temporary = path.with_name(path.name + ".tmp")
    with temporary.open("w", encoding="utf-8") as handle:
        handle.write(json.dumps(value, indent=2, sort_keys=True) + "\n")
        handle.flush()
        os.fsync(handle.fileno())
    os.replace(temporary, path)


def opening(campaign_id):
    return read_json(root() / campaign_id / OPENING)


def rows(campaign_id, name):
    path = root() / campaign_id / name
    if not path.is_file():
        return []
    try:
        found = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    except ValueError as error:
        raise needs_action(f"{path} has a line that cannot be read ({error})") from error
    return [row for row in found if isinstance(row, dict)]


def append(campaign_id, name, row):
    with (root() / campaign_id / name).open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(row, sort_keys=True) + "\n")
        handle.flush()
        os.fsync(handle.fileno())


def held(campaign_id):
    state, target, revision, since = INITIAL, None, 1, None
    for row in rows(campaign_id, TRANSITIONS):
        target = row.get("from") if row.get("to") in HOLDS else None
        state, revision, since = row.get("to"), row.get("owner_revision", revision), row.get("timestamp")
    return {"state": state, "resume_target": target, "revision": revision, "since": since}


def open_one():
    live = [name for name in ids() if held(name)["state"] not in ENDS]
    return live[-1] if live else None


def chosen(wanted, tool):
    if wanted is not None:
        if wanted not in ids():
            raise bad_input(f"{tool}: no campaign {wanted} on this machine; forager campaign list lists them")
        return wanted
    live = open_one()
    if live is None:
        raise bad_input(f"{tool}: no campaign is open; name one by its id (forager campaign list lists them)")
    return live


def trials(campaign_id):
    found = [row for row in reversed(experiment_tools.records()) if row.get("campaign") == campaign_id]
    return [_trial(row) for row in found]


def _trial(row):
    effect = row.get("effect")
    delta = effect.get("delta") if isinstance(effect, dict) else None
    return {"id": row.get("id"), "hypothesis": row.get("hypothesis"), "effect": delta, "decision": row.get("decision"), "matched": row.get("matched"), "label": row.get("label")}


def has_result(campaign_id):
    return any(trial["effect"] is not None or trial["decision"] is not None for trial in trials(campaign_id)) or bool(rows(campaign_id, "comparisons.jsonl"))


def write_report(campaign_id):
    path = root() / campaign_id / REPORT
    if path.is_file():
        return read_json(path)
    state = held(campaign_id)["state"]
    subs = live_submissions()
    pending = {"pending": subs["pending"], "ambiguous": subs["ambiguous"], "results_through": subs["results_through"], "submitted": subs["submitted"], "accepted": subs["accepted"], "rejected": subs["rejected"]}
    report = {"id": campaign_id, "state": state, "outcome": state, "trials": trials(campaign_id), "pending": pending, "relaunch_prevented": True}
    write_json(path, report)
    return report


def live_engine_snapshot(data_dir=None):
    try:
        from forager_skills import daemon as daemon_mod

        payload = daemon_mod.library_payload(data_dir)
    except Exception as exc:
        return {
            "availability": "unavailable",
            "error": f"{type(exc).__name__}: {exc}",
            "threads_total": None,
            "threads_running": None,
            "completed_evaluations": None,
            "failed_evaluations": None,
            "signals_passed_locally": None,
            "signals_submitted": None,
            "observed_at": stamp(),
        }
    if not isinstance(payload, dict):
        return {
            "availability": "unavailable",
            "error": "library payload is not a mapping",
            "threads_total": None,
            "threads_running": None,
            "completed_evaluations": None,
            "failed_evaluations": None,
            "signals_passed_locally": None,
            "signals_submitted": None,
            "observed_at": stamp(),
        }
    if payload.get("store_error") or payload.get("status") in ("error", "refused"):
        err = payload.get("store_error") or payload.get("reason") or payload.get("message") or "engine status refused"
        return {
            "availability": "unavailable",
            "error": str(err),
            "threads_total": None,
            "threads_running": None,
            "completed_evaluations": None,
            "failed_evaluations": None,
            "signals_passed_locally": None,
            "signals_submitted": None,
            "observed_at": stamp(),
        }
    rows_list = payload.get("threads") if isinstance(payload.get("threads"), list) else []
    running_threads = sum(
        1 for item in rows_list if isinstance(item, dict) and str(item.get("state", "")).lower() in ("running", "active")
    )
    is_running = bool(payload.get("running"))
    threads_total = len(rows_list) if rows_list else (1 if is_running else 0)
    threads_running = running_threads if rows_list else (1 if is_running else 0)
    thread_completed = sum(
        int(item.get("evaluated", 0) or item.get("completed", 0) or item.get("tried", 0) or 0)
        for item in rows_list
        if isinstance(item, dict)
    )
    store_completed = int(payload.get("total_evaluated") or payload.get("successful_evaluations") or 0)
    thread_failed = sum(int(item.get("failed", 0) or 0) for item in rows_list if isinstance(item, dict))
    store_failed = int(payload.get("failed_evaluations") or 0)
    return {
        "availability": "live",
        "error": None,
        "running": is_running,
        "threads_total": threads_total,
        "threads_running": threads_running,
        "completed_evaluations": max(thread_completed, store_completed),
        "failed_evaluations": max(thread_failed, store_failed),
        "signals_passed_locally": int(payload.get("signals_passed_locally") or payload.get("passed_evaluations") or 0),
        "signals_submitted": int(payload.get("signals_submitted") or 0),
        "observed_at": stamp(),
    }


ACCEPTED_SUBMISSION_STATUSES = frozenset({
    "accepted",
    "useful",
    "paid",
    "passed",
    "is_passed",
    "os_passed",
    "signal_is_passed",
    "signal_os_passed",
})
REJECTED_SUBMISSION_STATUSES = frozenset({
    "rejected",
    "failed",
    "not_useful",
    "is_rejected",
    "os_failed",
    "os_rejected",
    "signal_is_rejected",
    "signal_is_failed",
    "signal_os_failed",
    "signal_os_rejected",
})


def _tally_items(items):
    sub = {"submitted": 0, "pending": 0, "accepted": 0, "rejected": 0, "ambiguous": 0}
    for item in items:
        if not isinstance(item, dict):
            continue
        status = str(item.get("status") or item.get("verdict") or "").lower()
        sub["submitted"] += 1
        if status in ACCEPTED_SUBMISSION_STATUSES:
            sub["accepted"] += 1
        elif status in REJECTED_SUBMISSION_STATUSES:
            sub["rejected"] += 1
        elif status in ("ambiguous", "unknown"):
            sub["ambiguous"] += 1
        else:
            sub["pending"] += 1
    return sub


def _reconcile_submission_counts(local_tally, server_tally, earnings_tally):
    if server_tally is not None and server_tally["submitted"] > 0:
        counts = dict(server_tally)
        if local_tally is not None and local_tally["submitted"] > counts["submitted"]:
            extra = local_tally["submitted"] - counts["submitted"]
            counts["submitted"] += extra
            counts["pending"] += extra
        return counts
    if local_tally is not None and local_tally["submitted"] > 0:
        return dict(local_tally)
    if earnings_tally is not None and earnings_tally["submitted"] > 0:
        return dict(earnings_tally)
    return {"submitted": 0, "pending": 0, "accepted": 0, "rejected": 0, "ambiguous": 0}


def live_submissions(data_dir=None):
    local_tally = None
    server_tally = None
    earnings_tally = None
    sources = []
    errors = []

    try:
        from forager_skills import daemon as daemon_mod

        payload = daemon_mod.library_payload(data_dir)
        if isinstance(payload, dict) and not payload.get("store_error") and payload.get("status") not in ("error", "refused"):
            verdicts = payload.get("signal_verdicts") if isinstance(payload.get("signal_verdicts"), dict) else {}
            local_pending = (
                int(payload.get("submission_pending") or 0)
                + int(payload.get("submission_queued") or 0)
                + int(verdicts.get("pending") or 0)
                + int(verdicts.get("signal_is_validating") or 0)
            )
            local_accepted = (
                int(payload.get("submission_accepted") or 0)
                + sum(int(verdicts.get(k) or 0) for k in ACCEPTED_SUBMISSION_STATUSES)
            )
            local_rejected = (
                int(payload.get("submission_rejected") or 0)
                + sum(int(verdicts.get(k) or 0) for k in REJECTED_SUBMISSION_STATUSES)
            )
            local_ambiguous = int(verdicts.get("ambiguous") or 0)
            categorized = local_pending + local_accepted + local_rejected + local_ambiguous
            raw_submitted = int(payload.get("signals_submitted") or 0)
            if raw_submitted > categorized:
                local_pending += raw_submitted - categorized
                local_submitted = raw_submitted
            else:
                local_submitted = categorized
            local_tally = {
                "submitted": local_submitted,
                "pending": local_pending,
                "accepted": local_accepted,
                "rejected": local_rejected,
                "ambiguous": local_ambiguous,
            }
            sources.append("local_store")
        else:
            errors.append(f"local_store: {payload.get('store_error') if isinstance(payload, dict) else 'invalid payload'}")
    except Exception as exc:
        errors.append(f"local_store: {type(exc).__name__}: {exc}")

    try:
        from forager_skills import server as server_mod

        answer = server_mod.signed_call("/signals/submissions", "GET", data_dir)
        rows = answer.get("submissions") if isinstance(answer, dict) else answer
        if isinstance(rows, list):
            server_tally = _tally_items(rows)
            sources.append("server_submissions")
    except Exception as exc:
        errors.append(f"server_submissions: {type(exc).__name__}: {exc}")

    try:
        from forager_skills import earnings as earnings_mod

        summary = earnings_mod.earnings_records(data_dir=data_dir)
        if isinstance(summary, dict) and summary.get("state") in ("available", "empty"):
            earnings_tally = _tally_items(summary.get("records") or [])
            sources.append("earnings")
        elif isinstance(summary, dict) and summary.get("error"):
            errors.append(f"earnings: {summary['error']}")
    except Exception as exc:
        errors.append(f"earnings: {type(exc).__name__}: {exc}")

    counts = _reconcile_submission_counts(local_tally, server_tally, earnings_tally)

    if not sources:
        return {
            "submitted": None,
            "pending": None,
            "accepted": None,
            "rejected": None,
            "ambiguous": None,
            "results_through": stamp(),
            "source": "unavailable",
            "sources": [],
            "error": "; ".join(errors) or "no live submission source responded",
        }
    return {
        **counts,
        "results_through": stamp(),
        "source": "live",
        "sources": sources,
        "error": None,
    }
