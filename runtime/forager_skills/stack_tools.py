from forager_skills import file_lock as fcntl
import json
import os
import re

from forager_skills import settings
from forager_skills.errors import bad_input, needs_action

RUNGS = [1, 2, 10, 50]
KINDS = ("data", "model", "view")
NO_PART = "{tool}: no {what} {id} in this machine's views stack; pipeline.list lists them"
VERSION_KEYS = ("version", "source_hash", "created_at", "reason")
RUN_KEYS = ("at", "ok", "rows", "drafts", "error")
CADENCE = (5, 1440)
PART_IDS = {"pipelines": re.compile(r"(DP|VP)-[1-9][0-9]*"), "models": re.compile(r"M-[1-9][0-9]*")}
STACK_LOCK = "stack.lock"
UNWRITABLE = "The views stack cannot be written from here, so nothing changed; only the Views miner's wake writes it"


def pipeline_list(kind=None):
    pipelines = [_pipeline(folder) for folder in _folders("pipelines")]
    models = [_model(folder) for folder in _folders("models")]
    listed = {
        "rung": _ladder(),
        "data": [_data_row(entry) for entry in pipelines if entry.get("kind") == "data"],
        "models": [_model_row(entry) for entry in models],
        "views": [_view_row(entry) for entry in pipelines if entry.get("kind") == "view"],
    }
    if kind is None:
        return listed
    return {**listed, **{name: [] for name, part in (("data", "data"), ("models", "model"), ("views", "view")) if part != kind}}


def pipeline_inspect(id):
    found = next((entry for entry in map(_pipeline, _folders("pipelines")) if entry.get("id") == id), None)
    if found is None:
        raise bad_input(NO_PART.format(tool="pipeline.inspect", what="pipeline", id=id))
    shown = {key: found.get(key) for key in ("id", "kind", "state")}
    latest = found["versions"][-1] if found["versions"] and isinstance(found["versions"][-1], dict) else {}
    runs = [{key: run[key] for key in RUN_KEYS if key in run} for run in found["runs"] if isinstance(run, dict)]
    return {**shown, "versions": _shown_versions(found), "spec": latest.get("spec"), "runs": runs, "checks": found["checks"]}


def model_inspect(id):
    found = next((entry for entry in map(_model, _folders("models")) if entry.get("id") == id), None)
    if found is None:
        raise bad_input(NO_PART.format(tool="model.inspect", what="model", id=id))
    shown = {key: found.get(key) for key in ("id", "kind", "params")}
    ladder = _ladder()
    rung = ladder.get("pairs") if ladder.get("model") == id else None
    return {**shown, "versions": _shown_versions(found), "fit": found["fit"], "backtest": found["backtest"], "rung": rung}


def _shown_versions(found):
    return [{key: version.get(key) for key in VERSION_KEYS} for version in found["versions"] if isinstance(version, dict)]


def _root():
    return settings.home() / "views"


def _folders(name):
    root = _root() / name
    if not root.is_dir():
        return []
    return sorted((folder for folder in root.iterdir() if folder.is_dir()), key=_order)


def _order(folder):
    prefix, _, tail = folder.name.partition("-")
    return (prefix, int(tail) if tail.isdigit() else 0, folder.name)


def _json(path, default=None):
    if not path.is_file():
        return default
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise needs_action(f"{path} cannot be read ({error})") from error


def _lines(path):
    if not path.is_file():
        return []
    try:
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    except ValueError as error:
        raise needs_action(f"{path} has a line that cannot be read ({error})") from error


def _versions(folder):
    paths = sorted(folder.glob("v*/version.json"), key=lambda path: int(path.parent.name[1:]) if path.parent.name[1:].isdigit() else 0)
    return [_json(path) for path in paths]


def _pipeline(folder):
    entry = _json(folder / "pipeline.json", {})
    runs = list(reversed(_lines(folder / "runs.jsonl")))
    return {**entry, "versions": _versions(folder), "runs": runs, "checks": _json(folder / "checks.json")}


def _model(folder):
    entry = _json(folder / "model.json", {})
    return {**entry, "versions": _versions(folder), "fit": _json(folder / "fit.json"), "backtest": _json(folder / "backtest.json")}


def _ladder():
    found = _json(_root() / "ladder.json")
    if isinstance(found, dict):
        return found
    return {"model": None, "pairs": RUNGS[0], "of": RUNGS, "settled_at_rung": None, "points_at_rung": None, "next_rung_experiment": None, "next": None}


def _data_row(entry):
    runs = entry.get("runs") or []
    return {"id": entry.get("id"), "name": entry.get("name"), "state": entry.get("state"), "last_run": runs[0].get("at") if runs else None, "checks": entry.get("checks"), "cadence_minutes": entry.get("cadence_minutes")}


def _model_row(entry):
    params = entry.get("params") if isinstance(entry.get("params"), dict) else {}
    pairs = params.get("pairs")
    return {"id": entry.get("id"), "kind": entry.get("kind"), "pairs": len(pairs) if isinstance(pairs, list) else None, "refit": params.get("refit"), "backtest": entry.get("backtest")}


def _view_row(entry):
    checks = entry.get("checks") if isinstance(entry.get("checks"), dict) else {}
    return {"id": entry.get("id"), "model": entry.get("model"), "state": entry.get("state"), "drafted": checks.get("drafted"), "checked": checks.get("checked"), "submitted": checks.get("submitted"), "cadence_minutes": entry.get("cadence_minutes")}


def pipeline_set(id, cadence_minutes=None, state=None, reason=None):
    if cadence_minutes is None and state is None:
        raise bad_input("pipeline.set needs cadence_minutes or state")
    if cadence_minutes is not None and not _cadence(cadence_minutes):
        raise bad_input(f"pipeline.set: cadence_minutes must be whole minutes from {CADENCE[0]} to {CADENCE[1]}")
    if state == "paused" and not _given(reason):
        raise bad_input("pipeline.set needs a reason to pause a pipeline")
    folder = _part("pipelines", id, "pipeline.set")
    return _changed(lambda: _set(folder, id, cadence_minutes, state, reason))


def pipeline_retire(id, reason):
    if not _given(reason):
        raise bad_input("pipeline.retire needs a reason")
    folder = _part("pipelines", id, "pipeline.retire")
    return _changed(lambda: _retire_pipeline(folder, id, reason))


def model_retire(id, reason):
    if not _given(reason):
        raise bad_input("model.retire needs a reason")
    folder = _part("models", id, "model.retire")
    return _changed(lambda: _retire_model(folder, id, reason))


def _set(folder, id, cadence_minutes, state, reason):
    entry = _live(folder / "pipeline.json", "pipeline.set", id)
    if state == "running":
        _runnable(entry, id)
    if cadence_minutes is not None:
        entry["cadence_minutes"] = cadence_minutes
    if state is not None:
        entry["state"] = state
        entry["state_reason"] = reason if state == "paused" else None
    _write(folder / "pipeline.json", entry)
    return {"id": id, "state": entry.get("state"), "cadence_minutes": entry.get("cadence_minutes")}


def _retire_pipeline(folder, id, reason):
    entry = _live(folder / "pipeline.json", "pipeline.retire", id)
    users = [model.get("id") for model in map(_model, _folders("models")) if model.get("state") != "retired" and id in (model.get("data") or [])]
    if users:
        raise bad_input(f"pipeline.retire: {id} is still used by {', '.join(users)}; retire or change those first")
    _write(folder / "pipeline.json", _retired(entry, reason))
    return {"id": id, "state": "retired"}


def _retire_model(folder, id, reason):
    entry = _live(folder / "model.json", "model.retire", id)
    paused = [_pause(view, id, reason) for view in _folders("pipelines") if _uses(view, id)]
    _write(folder / "model.json", _retired(entry, reason))
    return {"id": id, "state": "retired", "paused": paused}


def _uses(folder, model_id):
    entry = _json(folder / "pipeline.json", {})
    return entry.get("kind") == "view" and entry.get("model") == model_id and entry.get("state") not in ("retired", "paused")


def _pause(folder, model_id, reason):
    entry = _json(folder / "pipeline.json", {})
    _write(folder / "pipeline.json", {**entry, "state": "paused", "state_reason": f"model {model_id} retired: {reason}"})
    return entry.get("id")


def _retired(entry, reason):
    return {**entry, "state": "retired", "state_reason": reason, "retired_at": settings.now()}


def _part(kind, id, tool):
    what = "model" if kind == "models" else "pipeline"
    if not isinstance(id, str) or not PART_IDS[kind].fullmatch(id):
        raise bad_input(NO_PART.format(tool=tool, what=what, id=id))
    folder = _root() / kind / id
    if not (folder / f"{what}.json").is_file():
        raise bad_input(NO_PART.format(tool=tool, what=what, id=id))
    return folder


def _live(path, tool, id):
    entry = _json(path, {})
    if not isinstance(entry, dict):
        raise needs_action(f"{path} does not hold a record")
    if entry.get("state") == "retired":
        raise bad_input(f"{tool}: {id} is retired")
    return entry


def _changed(change):
    try:
        _root().mkdir(parents=True, exist_ok=True)
        with (_root() / STACK_LOCK).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return change()
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def _write(path, value):
    staged = path.with_name(path.name + ".tmp")
    staged.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(staged, path)


def _cadence(value):
    return isinstance(value, int) and not isinstance(value, bool) and CADENCE[0] <= value <= CADENCE[1]


def _given(text):
    return isinstance(text, str) and bool(text.strip())


def _runnable(entry, id):
    model_id = entry.get("model")
    if entry.get("kind") != "view" or not isinstance(model_id, str) or not PART_IDS["models"].fullmatch(model_id):
        return
    model = _json(_root() / "models" / model_id / "model.json", {})
    if isinstance(model, dict) and model.get("state") == "retired":
        raise bad_input(f"pipeline.set: {id} uses model {model_id}, which is retired, so it cannot run")
