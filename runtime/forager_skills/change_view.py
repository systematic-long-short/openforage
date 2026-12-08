from forager_skills import experiment_tools, experiment_view, playbook

NAMES = {"signals": "Signals", "views": "Views"}
CHANGES = ("kept", "retired", "rollback")
OUTCOMES = {"kept": "kept", "retired": "retired", "rollback": "rolled back"}
MEASURES = {"signals": "signal score per hour of computing", "views": "view score"}
NO_CHANGE = "No change has been kept yet: each playbook holds only its starter. A change is kept when the supervisor's judge keeps an experiment."


def playbook_change(miner=None, version=None):
    changes = _changes()
    if not changes:
        return {"empty": NO_CHANGE}
    at = _position(changes, miner, version)
    name, row = changes[at]
    record = _experiment(row)
    shown = {
        "miner": name,
        "version": row.get("version"),
        "top": _top(name, row),
        "changed": _changed(name, row),
        "why": _why_tried(row),
        "test": _test(name, record),
        "sure": _sure(record),
        "decision": _decision(name, row, record),
        "since": _since(record),
        "undo": _undo(row),
        "previous": _neighbour(changes, at - 1),
        "next": _neighbour(changes, at + 1),
        "foot": f"{NAMES[name]} playbook v{row.get('version')}",
    }
    return {key: value for key, value in shown.items() if value is not None}


def _changes():
    found = [(name, row) for name in playbook.MINERS for row in playbook.ensure(name) if row.get("outcome") in CHANGES]
    return sorted(found, key=lambda pair: (str(pair[1].get("created_at") or ""), pair[0], pair[1].get("version") or 0))


def _position(changes, miner, version):
    for index, (name, row) in enumerate(changes):
        if name == miner and row.get("version") == version:
            return index
    return len(changes) - 1


def _neighbour(changes, index):
    if not 0 <= index < len(changes):
        return None
    name, row = changes[index]
    return {"miner": name, "version": row.get("version")}


def _experiment_id(row):
    summary = row.get("experiment")
    return summary.get("id") if isinstance(summary, dict) else summary


def _experiment(row):
    wanted = _experiment_id(row)
    if not wanted:
        return None
    return next((record for record in experiment_tools.records() if record.get("id") == wanted), None)


def _top(name, row):
    experiment = _experiment_id(row)
    which = " · ".join(part for part in (row.get("id"), f"experiment {experiment}" if experiment else None) if part)
    outcome = OUTCOMES.get(row.get("outcome"), row.get("outcome"))
    when = experiment_view._at(row.get("created_at"))
    return [NAMES[name], f"change v{row.get('version')}", which or "—", " ".join(part for part in (outcome, when) if part)]


def _words(entry):
    if not isinstance(entry, dict):
        return None
    return entry.get("title") or entry.get("content") or entry.get("id")


def _changed(name, row):
    before = playbook._state(playbook.ensure(name), (row.get("version") or 1) - 1)
    pairs = [{"before": _words(before.get(entry.get("id"))) or "not in the playbook", "now": _words(entry) or "—"} for entry in row.get("entries") or [] if isinstance(entry, dict)]
    pairs += [{"before": _words(before.get(gone)) or str(gone), "now": "removed from the playbook"} for gone in row.get("removed") or []]
    return pairs or [{"before": "—", "now": str(row.get("changes") or "—")}]


def _why_tried(row):
    if row.get("outcome") == "rollback":
        return f"You rolled the playbook back to v{row.get('restored_version')}."
    evidence = [item for item in row.get("evidence") or [] if isinstance(item, dict)]
    if not evidence:
        trigger = str(row.get("trigger") or "").replace("_", " ")
        return f"It was {OUTCOMES.get(row.get('outcome'), row.get('outcome'))} on {trigger}." if trigger else "No evidence was recorded."
    parts = [f"{item.get('count')} × {str(item.get('reason_code')).replace('_', ' ')} on {item.get('submission_id')}" for item in evidence]
    return "The rejections it answered: " + "; ".join(parts) + "."


def _test(name, record):
    if record is None:
        return None
    measure = experiment_view._interval(record)
    rows = [{"label": MEASURES.get(name, "the measure"), "text": measure[0] if measure else "—"}]
    rows += [{"label": "guard", "text": experiment_view._guard(guard)} for guard in record.get("guards") or [] if isinstance(guard, dict)]
    return {"design": experiment_view._design(record)["text"], "rows": rows}


def _sure(record):
    found = experiment_view._interval(record) if record else None
    return f"90% interval: {found[0]}" if found else None


def _decision(name, row, record):
    made = f"This made {NAMES[name]} playbook v{row.get('version')}."
    if row.get("outcome") == "kept" and record is not None:
        why = experiment_view._why(record, "kept")
        return f"Kept: {why['text']}. {made}" if why else f"Kept. {made}"
    return f"{str(OUTCOMES.get(row.get('outcome'), row.get('outcome'))).capitalize()}. {made}"


def _since(record):
    found = experiment_view._long_run(record) if record else None
    return found["text"] if found else None


def _undo(row):
    if row.get("outcome") != "kept" or not row.get("id"):
        return None
    return f"To undo it: /playbook rollback {row['id']}. Only you can do this."
