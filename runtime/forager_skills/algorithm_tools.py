import ast
from forager_skills import file_lock as fcntl
import hashlib
import json
import os
from datetime import datetime, timezone

from forager_skills import era as era_reads
from forager_skills import experiment_tools, playbook
from forager_skills.errors import ToolFailure, bad_input, needs_action

TEMPLATES = ("genetic", "random_weighted")
LOCK = "algorithms.lock"
UNWRITABLE = "The algorithms store cannot be written from here, so nothing was recorded"
NOT_BUILT = {
    "share": "this build does not read the engine's split of search time",
    "index": "an index needs a finished trial against the best template",
    "accepted": "this build does not read the wallet's list of submissions",
}


def algorithm_list(state=None):
    entries = [_listed(entry) for entry in _templates() + _registered()]
    return {"algorithms": [entry for entry in entries if state in (None, entry["state"])], "not_built": NOT_BUILT}


def algorithm_inspect(id, version=None):
    entry = _find(id, "algorithm.inspect")
    versions = entry["versions"]
    if version is not None:
        versions = [row for row in versions if row["version"] == version]
        if not versions:
            raise bad_input(f"algorithm.inspect: {id} has no version {version}")
    trials = [
        {"experiment": row.get("id"), "label": row.get("label"), "effect": row.get("effect")}
        for row in reversed(experiment_tools.records())
        if row.get("b") == {"algorithm": id}
    ]
    shown = {key: entry.get(key) for key in ("id", "parent", "state", "hypothesis")}
    return {
        **shown,
        "versions": versions,
        "trials": trials,
        "share": None,
        "index": None,
        "funnel": None,
        "not_built": {**NOT_BUILT, "funnel": "this build does not read the engine's counters"},
    }


def algorithm_create(source, hypothesis, name=None, data_dir=None, **kwargs):
    parent = kwargs.pop("from", None)
    if kwargs:
        raise bad_input(f"algorithm.create takes no {', '.join(sorted(kwargs))}")
    if not isinstance(parent, str) or not parent.strip():
        raise bad_input("algorithm.create needs from")
    if not isinstance(hypothesis, str) or not hypothesis.strip():
        raise bad_input("algorithm.create needs hypothesis in words")
    _check_parent(parent)
    source_hash = _check_source(source, "algorithm.create", data_dir)
    return _locked(lambda: _write_new(parent, source, source_hash, hypothesis.strip(), name))


def algorithm_edit(id, source, reason, data_dir=None):
    if id in TEMPLATES:
        raise bad_input(f"algorithm.edit: {id} is a template; templates can be forked, never edited or retired")
    if not isinstance(reason, str) or not reason.strip():
        raise bad_input("algorithm.edit needs reason in words")
    source_hash = _check_source(source, "algorithm.edit", data_dir)
    return _locked(lambda: _write_edit(id, source, source_hash, reason.strip()))


def algorithm_trial(id, share=None, sample=None, reason=None, caller=None, data_dir=None):
    if id in TEMPLATES:
        raise bad_input(f"algorithm.trial: {id} is a template; fork it with algorithm.create before a trial")
    entry = _find(id, "algorithm.trial")
    if entry.get("state") not in ("draft", "trial"):
        raise bad_input(f"algorithm.trial: {id} is {entry.get('state')}; only a draft or trial algorithm starts a trial")
    incumbent = _incumbent()
    started = experiment_tools.experiment_start(
        b={"algorithm": id},
        hypothesis=entry.get("hypothesis") or f"trial {id} against {incumbent}",
        share=share,
        sample=sample,
        reason=reason,
        caller=caller,
        data_dir=data_dir,
        arms={"a": {"algorithm": incumbent}, "b": {"algorithm": id}},
    )
    if entry.get("state") != "trial":
        _locked(lambda: _set_state(id, "trial"))
    out = {"experiment": started["id"], "against": incumbent, "state": "trial"}
    if "queue_position" in started:
        out["queue_position"] = started["queue_position"]
    return out


def algorithm_retire(id, reason):
    if id in TEMPLATES:
        raise bad_input(f"algorithm.retire: {id} is a template; templates can be forked, never edited or retired")
    if not isinstance(reason, str) or not reason.strip():
        raise bad_input("algorithm.retire needs reason in words")
    return _locked(lambda: _retire(id, reason.strip()))


def _find(id, tool):
    entry = next((found for found in _templates() + _registered() if found["id"] == id), None)
    if entry is None:
        raise bad_input(f"{tool}: no algorithm {id} on this machine; algorithm.list lists them")
    return entry


def _check_parent(parent):
    if parent in TEMPLATES:
        return
    found = next((entry for entry in _registered() if entry["id"] == parent), None)
    if found is None:
        raise bad_input(f"algorithm.create: unknown parent {parent}; name a template or an active algorithm")
    if found.get("state") != "active":
        raise bad_input(f"algorithm.create: {parent} is {found.get('state')}, not active")


def _check_source(source, tool, data_dir):
    if not isinstance(source, str) or not source.strip():
        raise bad_input(f"{tool} needs non-empty Python source")
    try:
        tree = ast.parse(source)
    except SyntaxError as error:
        raise bad_input(f"{tool}: source is not valid Python ({error.msg} at line {error.lineno})") from error
    _check_depth_literals(tree, tool, data_dir)
    return hashlib.sha256(source.encode("utf-8")).hexdigest()[:16]


def _check_depth_literals(tree, tool, data_dir):
    limit = _era_depth_limit(data_dir)
    if limit is None:
        return
    for node in ast.walk(tree):
        if isinstance(node, ast.keyword) and node.arg == "max_depth" and isinstance(node.value, ast.Constant):
            if type(node.value.value) is int and node.value.value > limit:
                raise bad_input(f"{tool}: max_depth {node.value.value} exceeds the era's limit of {limit} (rule 3)")


def _era_depth_limit(data_dir):
    try:
        rules = era_reads.era_rules(data_dir=data_dir)
    except ToolFailure:
        return None
    limit = (rules.get("limits") or {}).get("max_depth")
    return limit if type(limit) is int else None


def _incumbent():
    active = [entry for entry in _templates() + _registered() if entry.get("state") == "active"]
    ranked = [entry for entry in active if isinstance(entry.get("index"), (int, float))]
    if ranked:
        return max(ranked, key=lambda item: item["index"])["id"]
    return TEMPLATES[0]


def _stamp():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def _root():
    folder = playbook._root() / "algorithms"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def _locked(fn):
    try:
        folder = _root()
        with (folder / LOCK).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return fn()
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def _write_json(path, value):
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def _next_id():
    nums = [int(entry["id"][2:]) for entry in _registered() if entry["id"].startswith("A-") and entry["id"][2:].isdigit()]
    return f"A-{max(nums or [0]) + 1}"


def _write_new(parent, source, source_hash, hypothesis, name):
    aid = _next_id()
    when = _stamp()
    folder = _root() / aid
    ver_dir = folder / "v1"
    ver_dir.mkdir(parents=True, exist_ok=True)
    record = {"id": aid, "parent": parent, "name": name, "state": "draft", "hypothesis": hypothesis, "created_at": when}
    version = {"version": 1, "source_hash": source_hash, "created_at": when, "reason": hypothesis}
    (ver_dir / "source.py").write_text(source, encoding="utf-8")
    _write_json(ver_dir / "version.json", version)
    _write_json(folder / "algorithm.json", record)
    return {"id": aid, "version": 1, "state": "draft", "source_hash": source_hash}


def _write_edit(id, source, source_hash, reason):
    folder = _root() / id
    if not (folder / "algorithm.json").is_file():
        raise bad_input(f"algorithm.edit: no algorithm {id} on this machine; algorithm.list lists them")
    entry = _entry(folder)
    if entry.get("state") == "retired":
        raise bad_input(f"algorithm.edit: {id} is retired")
    next_ver = (entry["versions"][-1]["version"] if entry["versions"] else 0) + 1
    new_state = "trial" if entry.get("state") == "active" else entry.get("state", "draft")
    when = _stamp()
    ver_dir = folder / f"v{next_ver}"
    ver_dir.mkdir(parents=True, exist_ok=True)
    (ver_dir / "source.py").write_text(source, encoding="utf-8")
    _write_json(ver_dir / "version.json", {"version": next_ver, "source_hash": source_hash, "created_at": when, "reason": reason})
    stored = json.loads((folder / "algorithm.json").read_text(encoding="utf-8"))
    stored["state"] = new_state
    _write_json(folder / "algorithm.json", stored)
    return {"id": id, "version": next_ver, "state": new_state, "source_hash": source_hash}


def _set_state(id, state):
    folder = _root() / id
    stored = json.loads((folder / "algorithm.json").read_text(encoding="utf-8"))
    stored["state"] = state
    _write_json(folder / "algorithm.json", stored)


def _retire(id, reason):
    folder = _root() / id
    if not (folder / "algorithm.json").is_file():
        raise bad_input(f"algorithm.retire: no algorithm {id} on this machine; algorithm.list lists them")
    stored = json.loads((folder / "algorithm.json").read_text(encoding="utf-8"))
    if stored.get("state") == "retired":
        raise bad_input(f"algorithm.retire: {id} is already retired")
    active = [entry for entry in _templates() + _registered() if entry.get("state") == "active"]
    if stored.get("state") == "active" and len(active) <= 1:
        raise bad_input(f"algorithm.retire: {id} is the last active algorithm and cannot be retired")
    stored["state"] = "retired"
    stored["retired_at"] = _stamp()
    stored["retired_reason"] = reason
    _write_json(folder / "algorithm.json", stored)
    return {"id": id, "state": "retired", "moved_threads": []}


def _listed(entry):
    latest = entry["versions"][-1]["version"] if entry["versions"] else None
    return {"id": entry["id"], "parent": entry["parent"], "version": latest, "state": entry["state"], "share": None, "index": None, "accepted": None}


def _templates():
    built_in = {"version": 1, "source_hash": None, "created_at": None, "reason": "a template the library ships"}
    return [{"id": name, "parent": None, "state": "active", "hypothesis": None, "versions": [built_in]} for name in TEMPLATES]


def _registered():
    root = playbook._root() / "algorithms"
    if not root.is_dir():
        return []
    return [_entry(folder) for folder in sorted(root.iterdir(), key=_order) if folder.is_dir()]


def _order(folder):
    tail = folder.name.removeprefix("A-")
    return (0, int(tail), "") if tail.isdigit() else (1, 0, folder.name)


def _entry(folder):
    try:
        entry = json.loads((folder / "algorithm.json").read_text(encoding="utf-8"))
        versions = [json.loads(path.read_text(encoding="utf-8")) for path in sorted(folder.glob("v*/version.json"), key=lambda path: int(path.parent.name[1:]))]
    except (OSError, ValueError) as error:
        raise needs_action(f"the algorithm record {folder} cannot be read ({error})") from error
    return {**entry, "versions": versions}
