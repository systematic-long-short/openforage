import json

from forager_runtime import supervisor
from forager_skills import proposal_tools, settings, settings_tools
from forager_skills.errors import bad_input, needs_action

NO_SUPERVISOR = "The supervisor keeps suggestions, and no supervisor runs on this machine, so nothing was kept; forager start starts it."


def supervisor_status():
    return supervisor.call("supervisor.status")


def supervisor_log():
    folder = settings.home() / "supervisor"
    return {
        "decisions": _read_jsonl(folder / "decisions.jsonl")[-25:],
        "went_back": _read_jsonl(folder / "went_back.jsonl")[-25:],
        "suggestions": _read_jsonl(folder / "suggestions.jsonl")[-25:],
        "hosts_today": _read_json(folder / "hosts_today.json", []),
    }


def supervisor_decide(entry, accept, confirmed=False):
    target = (entry or "").strip()
    if not target:
        raise bad_input("an entry id is required")
    if not confirmed:
        raise needs_action("accepting or refusing a waiting change needs a person at the terminal to confirm it")
    folder = settings.home() / "supervisor"
    waiting_path = folder / "waiting.json"
    waiting = _read_json(waiting_path, [])
    found = next((item for item in waiting if item.get("entry") == target), None)
    if found is None:
        raise bad_input(f"no waiting supervisor entry matches {target!r}")
    remaining = [item for item in waiting if item.get("entry") != target]
    folder.mkdir(parents=True, exist_ok=True)
    waiting_path.write_text(json.dumps(remaining, indent=2) + "\n", encoding="utf-8")
    decision = {
        "entry": target,
        "action": "accepted" if accept else "refused",
        "decided_at": settings.now(),
        "item": found,
    }
    with (folder / "decisions.jsonl").open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(decision) + "\n")
    return decision


def _read_json(path, default):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return default


def _read_jsonl(path):
    if not path.is_file():
        return []
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            try:
                rows.append(json.loads(line))
            except ValueError:
                continue
    return rows


def block():
    if not supervisor.running():
        return {
            "running": False,
            "sandbox": "off",
            "reason": "supervisor_not_running",
            "self_edit": "off",
            "release": settings_tools.RELEASE,
            "own_edits": 0,
            "last_good": None,
            "went_back": 0,
        }
    held = supervisor_status()
    return {
        "running": True,
        "sandbox": held["sandbox"],
        "reason": held["reason"],
        "self_edit": held["self_edit"],
        "release": held["version"]["release"],
        "own_edits": held["version"]["own_edits"],
        "last_good": held["last_good"],
        "went_back": len(held["went_back"]),
    }


def supervisor_suggest(text, evidence=None):
    if not text.strip():
        raise bad_input("supervisor.suggest needs text")
    if evidence is not None:
        proposal_tools.evidence_items(evidence, "supervisor.suggest")
    if not supervisor.running():
        raise needs_action(NO_SUPERVISOR)
    return supervisor.call("supervisor.suggest", {"text": text, "evidence": evidence})
