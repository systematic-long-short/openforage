from forager_runtime import supervisor
from forager_skills import algorithm_tools, experiment_tools, experiment_view, set_up

STATE_ORDER = {"active": 0, "trial": 1, "draft": 2, "retired": 3}
TONES = {"active": "good", "trial": "warn", "retired": "faint"}
HEADER = "search time follows the index · a trial takes half its rival's blocks"
UNREAD = "Search time, index and accepted are not read in this version: {share}; {index}; {accepted}."


def algorithms_view():
    listed = algorithm_tools.algorithm_list()
    entries = [entry for _, entry in sorted(enumerate(listed["algorithms"]), key=_order)]
    running = sum(1 for entry in entries if entry["state"] in ("active", "trial"))
    retired = sum(1 for entry in entries if entry["state"] == "retired")
    era = _era()
    summary = f"{running} running · {retired} retired · {HEADER}" + (f" · era {era}" if era is not None else "")
    return {
        "summary": summary,
        "rows": [_row(entry) for entry in entries],
        "trial": _trial(),
        "unread": UNREAD.format(**listed["not_built"]),
    }


def _order(pair):
    index, entry = pair
    known = isinstance(entry.get("index"), (int, float))
    return (STATE_ORDER.get(entry["state"], 4), 0 if known else 1, -(entry["index"] if known else 0), index)


def _era():
    pair = set_up.chosen()
    return None if pair is None else pair[1]


def _figure(value, percent=False):
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        return "—"
    return f"{round(value * 100)}%" if percent else f"{round(value)}"


def _row(entry):
    inspected = algorithm_tools.algorithm_inspect(entry["id"])
    return {
        "id": entry["id"],
        "from": entry["parent"] or "template",
        "version": "—" if entry["version"] is None else str(entry["version"]),
        "state": entry["state"],
        "state_tone": TONES.get(entry["state"]),
        "share": _figure(entry["share"], percent=True),
        "index": _figure(entry["index"]),
        "accepted": _figure(entry["accepted"]),
        "template": entry["parent"] is None,
        "detail": _detail(inspected),
    }


def _detail(inspected):
    lines = [{"label": "from", "text": inspected.get("parent") or "a template the library ships"}, {"label": "state", "text": inspected.get("state")}]
    if inspected.get("hypothesis"):
        lines.append({"label": "why", "text": inspected["hypothesis"]})
    for version in inspected.get("versions") or []:
        made = experiment_view._stamp(version.get("created_at"))
        lines.append({"label": f"v{version.get('version')}", "text": " · ".join(part for part in (made, version.get("reason")) if part) or "—"})
    for trial in inspected.get("trials") or []:
        found = experiment_view._interval({"miner": "signals", "effect": trial.get("effect")})
        lines.append({"label": f"trial {trial.get('experiment')}", "text": " · ".join(part for part in (trial.get("label"), found[0] if found else None) if part) or "—"})
    return lines


def _trial():
    trials = [row for row in experiment_tools.records() if row.get("state") in experiment_tools.LIVE and isinstance(row.get("b"), dict) and "algorithm" in row["b"]]
    if not trials:
        return None
    row = experiment_tools.progressed(trials[-1], supervisor.running())
    rival = experiment_view._rival(row)
    share = row.get("share")
    blocks = "half" if share == 0.5 else experiment_view._share(share)
    since = experiment_view._stamp(row.get("plan_recorded_at"))
    parts = [
        f"against {rival}" if rival else None,
        f"on {blocks} of {rival}'s blocks" if rival and share is not None else None,
        f"since {since}" if since else None,
        experiment_view._sample(row),
        f"campaign {row['campaign']}" if row.get("campaign") else None,
        "smoke test passed" if row.get("state") == "running" else "smoke test running",
    ]
    return {"title": f"Trial {row['b']['algorithm']} · experiment {row.get('id')}", "line": " · ".join(part for part in parts if part and part != "—")}
