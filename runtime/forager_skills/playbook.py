import json
import os
from pathlib import Path

from forager_skills import settings
from forager_skills.errors import bad_input, needs_action
from forager_skills.settings_tools import RELEASE

MINERS = ("signals", "views")
KINDS = ("prompt", "memory", "skill", "code")
STARTER = Path(__file__).with_name("starter")
FORMAT = 1
ACTIONS = {"starter": "load", "kept": "keep", "retired": "retire", "rollback": "rollback"}


def _root():
    return settings.home() / "playbook"


def _folder(miner):
    return _root() / miner


def _history_path(miner):
    return _folder(miner) / "playbook_history.jsonl"


def _rows(miner):
    path = _history_path(miner)
    if not path.is_file():
        return []
    lines = path.read_text(encoding="utf-8").splitlines()
    return [json.loads(line) for line in lines if line.strip()]


def _append(miner, row):
    with _history_path(miner).open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(row, sort_keys=True) + "\n")


def _write_json(path, value):
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(temporary, path)


def _check_miner(miner):
    if miner not in MINERS:
        raise bad_input(f"a playbook belongs to the signals or the views miner, not {miner}")


def _prepare(miner):
    entries = _folder(miner) / "entries"
    entries.mkdir(parents=True, exist_ok=True)
    os.chmod(_root(), 0o700)
    return entries


def _starter_entry(entry, miner, stamp):
    return {**entry, "source": "starter", "owner_miner": miner, "version": 1, "created_at": stamp, "updated_at": stamp}


def _load_starter(miner):
    starter = json.loads((STARTER / f"{miner}.json").read_text(encoding="utf-8"))
    _prepare(miner)
    _write_json(_folder(miner) / "starter.json", starter)
    stamp = settings.now()
    entries = [_starter_entry(entry, miner, stamp) for entry in starter["entries"]]
    _apply(miner, entries, [])
    _append(miner, {
        "version": 1,
        "outcome": "starter",
        "trigger": "first_run",
        "owner_miner": miner,
        "starter": {"version": starter["version"], "release": starter["release"]},
        "changes": f"starter v{starter['version']} from release {starter['release']}",
        "entries": entries,
        "removed": [],
        "created_at": stamp,
    })


def ensure(miner):
    _check_miner(miner)
    if not _rows(miner):
        _load_starter(miner)
    return _rows(miner)


def _apply(miner, entries, removed):
    folder = _prepare(miner)
    for entry in entries:
        _write_json(folder / f"{entry['id']}.json", entry)
    for gone in removed:
        (folder / f"{gone}.json").unlink(missing_ok=True)


def _state(rows, version=None):
    entries = {}
    for row in rows:
        if version is not None and row["version"] > version:
            break
        entries.update({entry["id"]: entry for entry in row.get("entries", [])})
        for gone in row.get("removed", []):
            entries.pop(gone, None)
    return entries


def _current(rows):
    return rows[-1]["version"] if rows else 0


def _version(rows, value, miner):
    text = str(value).removeprefix("v")
    current = _current(rows)
    if not text.isdigit() or not 1 <= int(text) <= current:
        raise bad_input(f"the {miner} playbook has versions v1 to v{current}, not {value}")
    return int(text)


def _updated_at(rows, version):
    shown = [row for row in rows if row["version"] <= version]
    return shown[-1]["created_at"] if shown else None


def _document(miner, kind=None, version=None):
    rows = ensure(miner)
    shown = _current(rows) if version is None else _version(rows, version, miner)
    entries = sorted(_state(rows, shown).values(), key=lambda entry: entry["id"])
    if kind is not None:
        entries = [entry for entry in entries if entry["kind"] == kind]
    return {
        "miner": miner,
        "version": shown,
        "updated_at": _updated_at(rows, shown),
        "entry_count": len(entries),
        "starter": rows[0]["starter"],
        "entries": entries,
    }


def playbook_read(miner, kind=None, version=None):
    if kind is not None and kind not in KINDS:
        raise bad_input(f"an entry's kind is prompt, memory, skill or code, not {kind}")
    return _document(miner, kind, version)


def _summary(row):
    experiment = row.get("experiment") or {}
    return {
        "at": row["created_at"],
        "version": row["version"],
        "action": ACTIONS.get(row["outcome"], row["outcome"]),
        "entry": row.get("id"),
        "experiment": experiment.get("id"),
        "outcome": row["outcome"],
    }


def playbook_show():
    return {miner: {**_document(miner), "history": [_summary(row) for row in _rows(miner)]} for miner in MINERS}


def playbook_diff(miner, a, b):
    rows = ensure(miner)
    first, second = sorted((_version(rows, a, miner), _version(rows, b, miner)))
    before, after = _state(rows, first), _state(rows, second)
    return {
        "miner": miner,
        "from": first,
        "to": second,
        "added": [after[key] for key in sorted(after.keys() - before.keys())],
        "removed": [before[key] for key in sorted(before.keys() - after.keys())],
        "changed": [{"before": before[key], "after": after[key]} for key in sorted(before.keys() & after.keys()) if before[key] != after[key]],
        "history": [_summary(row) for row in rows if first < row["version"] <= second],
    }


def _commit_row(miner, entry_id):
    rows = [row for row in ensure(miner) if row.get("id") == entry_id and row["outcome"] == "kept"]
    return rows[-1] if rows else None


def _rollback_target(entry_id, miner):
    found = [(name, row) for name in ((miner,) if miner else MINERS) if (row := _commit_row(name, entry_id))]
    if not found:
        raise bad_input(f"no playbook keeps a change named {entry_id}; `forager playbook show` lists the kept changes")
    if len(found) > 1:
        raise bad_input(f"both playbooks keep a change named {entry_id}; name the miner")
    name, row = found[0]
    return name, row["version"] - 1


def playbook_rollback(entry_id, miner=None, confirmed=False):
    name, target = _rollback_target(entry_id, miner)
    rows = _rows(name)
    current = _current(rows)
    if not confirmed:
        raise needs_action(f"rolling back restores the {name} playbook to v{target}, the version before {entry_id} was kept; it is at v{current} now")
    before, after = _state(rows), _state(rows, target)
    changed = [entry for key, entry in sorted(after.items()) if before.get(key) != entry]
    removed = sorted(before.keys() - after.keys())
    _apply(name, changed, removed)
    _append(name, {
        "version": current + 1,
        "outcome": "rollback",
        "trigger": "person",
        "owner_miner": name,
        "id": entry_id,
        "restored_version": target,
        "changes": f"restored v{target}",
        "entries": changed,
        "removed": removed,
        "created_at": settings.now(),
    })
    return {"miner": name, "restored_version": target, "version": current + 1}


def playbook_export(path):
    target = Path(path).expanduser()
    shown = playbook_show()
    document = {"format": FORMAT, "forager_version": RELEASE, "exported_at": settings.now()}
    document.update({miner: {**shown[miner], "rows": _rows(miner)} for miner in MINERS})
    target.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.chmod(target, 0o600)
    return {"path": str(target), **{miner: {"version": shown[miner]["version"], "entry_count": shown[miner]["entry_count"]} for miner in MINERS}}


def _release(text):
    parts = str(text).split(".")
    return tuple(int(part) if part.isdigit() else 0 for part in parts)


def _readable(path):
    source = Path(path).expanduser()
    if not source.is_file():
        raise bad_input(f"no playbook export at {source}")
    try:
        document = json.loads(source.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise bad_input(f"{source} is not a playbook export: {error}") from error
    if document.get("format") != FORMAT or not all(isinstance(document.get(miner, {}).get("rows"), list) for miner in MINERS):
        raise bad_input(f"{source} is not a playbook export from `forager playbook export`")
    if _release(document.get("forager_version", "0")) > _release(RELEASE):
        raise bad_input(f"{source} comes from forager {document['forager_version']}; update to forager {document['forager_version']} or later to import it")
    return document


def _count(number):
    return f"{number} entry" if number == 1 else f"{number} entries"


def _describe(versions):
    return " and ".join(f"the {miner} playbook v{version} ({_count(count)})" for miner, (version, count) in versions.items())


def _replace(miner, rows):
    folder = _prepare(miner)
    for stale in folder.glob("*.json"):
        stale.unlink()
    _apply(miner, list(_state(rows).values()), [])
    temporary = _history_path(miner).with_name("playbook_history.jsonl.tmp")
    temporary.write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in rows), encoding="utf-8")
    os.replace(temporary, _history_path(miner))


def playbook_import(path, confirmed=False):
    document = _readable(path)
    incoming = {miner: (_current(document[miner]["rows"]), len(_state(document[miner]["rows"]))) for miner in MINERS}
    if not confirmed:
        present = {miner: (_current(ensure(miner)), len(_state(_rows(miner)))) for miner in MINERS}
        raise needs_action(f"importing replaces {_describe(present)}, history included, with {_describe(incoming)} from the file")
    for miner in MINERS:
        _replace(miner, document[miner]["rows"])
    return {miner: {"version": version, "entry_count": count} for miner, (version, count) in incoming.items()}
