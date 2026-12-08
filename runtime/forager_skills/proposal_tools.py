from forager_skills import file_lock as fcntl
import json
import posixpath
from datetime import datetime, timezone

from forager_skills import experiment_tools, playbook
from forager_skills.errors import bad_input, needs_action

QUEUE = "proposals.jsonl"
LOCK = "proposals.lock"
EVIDENCE = {"submission_id": str, "reason_code": str, "count": int}
NOT_CHECKED = ["a change already tested and lost in this era: waits for experiment.start, which records each experiment's era"]
TITLE = 80
UNWRITABLE = "The playbook cannot be written from here, so nothing was queued; a sandboxed wake reads the playbook but cannot write it yet"


def playbook_propose(kind, owner_miner, operation, evidence, expected, target_id=None, content=None, review=None, new_evidence=None):
    _operation(kind, owner_miner, operation, target_id, content)
    evidence_items(evidence, "playbook.propose")
    if kind == "code":
        _own_files_only(content or "")
    try:
        with (_path().parent / LOCK).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return _queue(kind, owner_miner, operation, evidence, expected, target_id, content, review, new_evidence)
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def _queue(kind, owner_miner, operation, evidence, expected, target_id, content, review, new_evidence):
    rows = proposals()
    proposal = {
        "id": f"P-{len(rows) + 1}",
        "kind": kind,
        "owner_miner": owner_miner,
        "operation": operation,
        "target_id": target_id,
        "content": content,
        "review": review,
        "evidence": evidence,
        "expected": expected,
        "new_evidence": new_evidence,
        "state": "queued",
        "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    with _path().open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(proposal, sort_keys=True) + "\n")
    order = [row["id"] for row in _queued(rows + [proposal], owner_miner)]
    return {"proposal_id": proposal["id"], "queue_position": order.index(proposal["id"]) + 1, "not_checked": NOT_CHECKED}


def proposals():
    path = _path()
    if not path.is_file():
        return []
    try:
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    except ValueError as error:
        raise needs_action(f"{path} has a line that cannot be read ({error})") from error
    return experiment_tools.merged(row for row in rows if isinstance(row, dict))


def queues(miner=None):
    rows = proposals()
    return {name: [_shown(row) for row in _queued(rows, name)] for name in playbook.MINERS if miner in (None, name)}


def _path():
    playbook._root().mkdir(parents=True, exist_ok=True)
    return playbook._root() / QUEUE


def _queued(rows, miner):
    waiting = [(index, row) for index, row in enumerate(rows) if row.get("owner_miner") == miner and row.get("state") == "queued"]
    return [row for _, row in sorted(waiting, key=lambda pair: (-pair[1]["expected"], pair[0]))]


def _shown(row):
    if row["operation"] == "delete":
        title = f"delete {row['target_id']}"
    else:
        title = (str(row.get("content") or "").strip().splitlines() or [""])[0][:TITLE]
    return {"entry": row.get("target_id") or row["id"], "title": title, "expected": row["expected"]}


def _operation(kind, miner, operation, target_id, content):
    if operation == "create" and target_id is not None:
        raise bad_input("playbook.propose: a create names no target_id")
    if operation != "create":
        _target(kind, miner, operation, target_id)
    if operation == "delete" and content is not None:
        raise bad_input("playbook.propose: a delete takes no content")
    if operation != "delete" and not (content or "").strip():
        raise bad_input(f"playbook.propose: a {operation} needs content")


def _target(kind, miner, operation, target_id):
    if target_id is None:
        raise bad_input(f"playbook.propose: an {operation} names target_id")
    known = {entry["id"] for entry in playbook.playbook_read(miner, kind)["entries"]}
    if target_id not in known:
        raise bad_input(f"playbook.propose: the {miner} playbook has no {kind} entry {target_id}")


def evidence_items(evidence, tool):
    for index, item in enumerate(evidence):
        if not isinstance(item, dict) or sorted(item) != sorted(EVIDENCE):
            raise bad_input(f"{tool}: evidence item {index} holds exactly submission_id, reason_code and count")
        if not all(type(item[name]) is kind for name, kind in EVIDENCE.items()) or item["count"] < 0:
            raise bad_input(f"{tool}: evidence item {index} has text ids and a whole count of 0 or more")


def _own_files_only(patch):
    for line in patch.splitlines():
        if not line.startswith(("--- ", "+++ ")):
            continue
        name = line[4:].split("\t")[0].strip()
        name = name[2:] if name.startswith(("a/", "b/")) else name
        if name == "/dev/null":
            continue
        if not posixpath.normpath(posixpath.join("agent", name)).startswith("agent/"):
            raise bad_input(f"playbook.propose: a code change edits only the agent's own code under ~/.forager/agent/, not {name}")
