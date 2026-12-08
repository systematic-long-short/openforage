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
    pending = {"pending": None, "ambiguous": None, "results_through": None, "reason": SUBMISSIONS_UNREAD}
    report = {"id": campaign_id, "state": state, "outcome": state, "trials": trials(campaign_id), "pending": pending, "relaunch_prevented": True}
    write_json(path, report)
    return report
