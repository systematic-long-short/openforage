import datetime

from forager_runtime import supervisor
from forager_skills import experiment_tools, experiment_view, stack_tools

GROUPS = {"data": "Data pipelines", "model": "Models", "view": "View pipelines"}
TONES = {"running": "good", "fitted": "good", "paused": "warn", "retired": "faint"}
PARAMS = (("entry_z", "entry |z| {}"), ("exit_z", "exit {}"), ("half_life_days", "half-life {} d"))
RULE = "Up a rung: the next rung wins its experiment in shadow, with at least 10 ended views in each arm. Down a rung: the last 20 ended views below zero."
EMPTY = "No views stack on this machine yet. Create data pipelines, models and view pipelines with pipeline.create and model.create."
UNREAD = "Not read in this version: the views rejected today, which come from the server's view status, and the ended views at the rung, which the shadow run counts."
RUNS_SHOWN = 5


def pipelines_view():
    pipelines = [stack_tools._pipeline(folder) for folder in stack_tools._folders("pipelines")]
    models = [stack_tools._model(folder) for folder in stack_tools._folders("models")]
    views = [entry for entry in pipelines if entry.get("kind") == "view"]
    rows = [_data_row(entry) for entry in pipelines if entry.get("kind") == "data"]
    rows += [_model_row(entry) for entry in models] + [_view_row(entry) for entry in views]
    rung = stack_tools._ladder()
    spans = _header(rung)
    shown = {"summary": "".join(span["text"] for span in spans), "summary_spans": spans, "rows": rows, "rule": RULE, "ladder": _ladder(rung), "unread": UNREAD}
    if not rows:
        shown["empty"] = EMPTY
    foot = _foot(views)
    if foot:
        shown["foot"] = foot
    return shown


def _row(entry, kind, what, last, checks, state=None):
    state = state or entry.get("state") or "—"
    return {
        "id": entry.get("id"),
        "group": GROUPS[kind],
        "what": what or "—",
        "state": state,
        "state_tone": TONES.get(state),
        "last": _when(last) or "—",
        "checks": checks or "—",
        "every": _every(entry.get("cadence_minutes")),
        "detail": _detail(entry, kind, state),
    }


def _latest(entry):
    versions = [version for version in entry.get("versions") or [] if isinstance(version, dict)]
    return versions[-1] if versions else {}


def _last_run(entry):
    runs = entry.get("runs") or []
    return runs[0].get("at") if runs and isinstance(runs[0], dict) else None


def _data_row(entry):
    latest = _latest(entry)
    spec = latest.get("spec") if isinstance(latest.get("spec"), dict) else {}
    named = ", ".join(str(part) for part in (entry.get("name"), spec.get("interval")) if part)
    version = latest.get("version")
    later = f"v{version}" if isinstance(version, int) and version > 1 else None
    what = " · ".join(part for part in (named, later) if part)
    return _row(entry, "data", what, _last_run(entry), _data_checks(entry.get("checks")))


def _counted(count, word):
    return f"{count} {word}" + ("" if count == 1 else "s")


def _data_checks(checks):
    if not isinstance(checks, dict):
        return None
    parts = []
    if isinstance(checks.get("fresh"), bool):
        parts.append("fresh" if checks["fresh"] else "stale")
    if isinstance(checks.get("gaps"), int):
        parts.append(_counted(checks["gaps"], "gap"))
    if checks.get("schema"):
        parts.append(f"schema {checks['schema']}")
    if isinstance(checks.get("outliers"), int) and checks["outliers"] > 0:
        parts.append(_counted(checks["outliers"], "outlier"))
    if isinstance(checks.get("backfilled"), int) and checks["backfilled"] > 0:
        parts.append(f"{checks['backfilled']} backfilled")
    return " · ".join(parts) or None


def _model_row(entry):
    params = entry.get("params") if isinstance(entry.get("params"), dict) else {}
    pairs = params.get("pairs") if isinstance(params.get("pairs"), list) else []
    what = " · ".join(part for part in (entry.get("kind"), ", ".join(str(pair) for pair in pairs)) if part)
    fit = entry.get("fit") if isinstance(entry.get("fit"), dict) else {}
    state = entry.get("state")
    shown = "fitted" if fit and state not in ("paused", "retired") else state
    return _row(entry, "model", what, fit.get("at"), _model_checks(params, entry.get("data")), shown)


def _model_checks(params, data):
    parts = [words.format(params[key]) for key, words in PARAMS if isinstance(params.get(key), (int, float))]
    if params.get("refit"):
        parts.append(f"refits {params['refit']}")
    if isinstance(data, list) and data:
        parts.append("on " + ", ".join(str(part) for part in data))
    return " · ".join(parts) or None


def _view_row(entry):
    model = entry.get("model")
    what = f"{model} → views" if model else "→ views"
    checks = entry.get("checks") if isinstance(entry.get("checks"), dict) else {}
    counts = [f"{checks[key]} {word}" for key, word in (("drafted", "drafted"), ("checked", "checked"), ("submitted", "sent")) if isinstance(checks.get(key), int)]
    window = checks.get("window_days")
    words = " · ".join(counts) + (f" in {window} days" if isinstance(window, int) and counts else "")
    return _row(entry, "view", what, _last_run(entry), words)


def _when(text):
    moment = experiment_view._moment(text) if text else None
    if moment is None:
        return None
    minutes = int((datetime.datetime.now(datetime.UTC) - moment).total_seconds() // 60)
    if 0 <= minutes < 60:
        return f"{minutes} min ago"
    local = moment.astimezone()
    if local.date() == datetime.datetime.now().astimezone().date():
        return local.strftime("%H:%M")
    return experiment_view._stamp(text)


def _every(minutes):
    if not isinstance(minutes, int) or isinstance(minutes, bool):
        return "—"
    return f"{minutes // 60} h" if minutes >= 60 and minutes % 60 == 0 else f"{minutes} min"


def _steps(rung):
    steps = rung.get("of")
    return steps if isinstance(steps, list) and steps else stack_tools.RUNGS


def _header(rung):
    model = rung.get("model")
    spans = [{"text": f"{model}'s ladder " if model else "the ladder "}]
    for index, step in enumerate(_steps(rung)):
        if index:
            spans.append({"text": " · "})
        spans.append({"text": str(step), "tone": "good" if model and step == rung.get("pairs") else None})
    spans.append({"text": " pairs"})
    for part in (_at_rung(rung), _shadow(rung)):
        if part:
            spans.append({"text": f"  │  {part}"})
    return spans


def _points(rung):
    points = rung.get("points_at_rung")
    if not isinstance(points, (int, float)) or isinstance(points, bool):
        return None
    return experiment_view._signed(points, 1) + " points"


def _at_rung(rung):
    if not rung.get("model"):
        return "no model holds a rung yet"
    since = experiment_view._stamp(rung.get("settled_at_rung"))
    head = f"at this rung since {since}" if since else "at this rung"
    points = _points(rung)
    return f"{head}: {points}" if points else head


def _experiment(name):
    found = next((row for row in experiment_tools.records() if row.get("id") == name), None)
    if found is None or found.get("state") not in experiment_tools.LIVE:
        return found
    return experiment_tools.progressed(found, supervisor.running())


def _progress(row):
    parts = [experiment_view._sample(row)]
    interval = experiment_view._interval(row)
    if interval:
        parts.append(f"{interval[0]} so far")
    return [part for part in parts if part and part != "—"]


def _shadow(rung):
    step = rung.get("next")
    if not rung.get("model") or step is None:
        return None
    name = rung.get("next_rung_experiment")
    if not name:
        return f"next rung {step} pairs: no experiment in shadow yet"
    found = _experiment(name)
    parts = [str(name)] + ([] if found is None else _progress(found))
    return f"{step} pairs in shadow: " + ", ".join(parts)


def _ladder(rung):
    model = rung.get("model")
    steps = " · ".join(str(step) for step in _steps(rung))
    facts = [{"label": "model on the ladder", "text": model or "none yet"}, {"label": "rung", "text": f"{rung.get('pairs')} pairs, of {steps}" if model else f"none, of {steps}"}]
    if not model:
        return facts
    facts.append({"label": "at this rung since", "text": experiment_view._stamp(rung.get("settled_at_rung")) or "—"})
    facts.append({"label": "points at this rung", "text": _points(rung) or "—"})
    facts.append({"label": "next rung", "text": "none: this is the top rung" if rung.get("next") is None else f"{rung['next']} pairs"})
    if rung.get("next") is not None:
        facts.append({"label": "its experiment in shadow", "text": _shadow(rung)})
    return facts


def _foot(views):
    live = [entry for entry in views if entry.get("state") == "running"] or views
    if not live:
        return None
    entry = live[0]
    checks = entry.get("checks") if isinstance(entry.get("checks"), dict) else {}
    sent, window = checks.get("submitted"), checks.get("window_days")
    if not isinstance(sent, int):
        return entry.get("id")
    return f"{entry.get('id')} · {_counted(sent, 'view')} sent" + (f" in {window} days" if isinstance(window, int) else "")


def _value(key, value):
    if isinstance(value, bool):
        return "yes" if value else "no"
    if isinstance(value, list):
        return ", ".join(str(item) for item in value)
    if key == "at" or key.endswith("_at"):
        return experiment_view._stamp(value) or str(value)
    return str(value)


def _named(entry, names):
    return [{"label": name, "text": " · ".join(f"{key} {_value(key, value)}" for key, value in entry[name].items()) or "—"} for name in names if isinstance(entry.get(name), dict)]


def _run(run):
    made = experiment_view._stamp(run.get("at")) or "—"
    if not run.get("ok"):
        return {"label": f"run {made}", "text": "failed" + (f" · {run['error']}" if run.get("error") else ""), "tone": "bad"}
    counts = [_counted(run[key], word) for key, word in (("rows", "row"), ("drafts", "draft")) if isinstance(run.get(key), int)]
    return {"label": f"run {made}", "text": " · ".join(["ok", *counts])}


def _detail(entry, kind, state):
    facts = [{"label": "kind", "text": str(entry.get("kind") or "—")}, {"label": "state", "text": state}]
    if entry.get("state_reason"):
        facts.append({"label": "why", "text": str(entry["state_reason"])})
    for version in entry.get("versions") or []:
        if isinstance(version, dict):
            made = experiment_view._stamp(version.get("created_at"))
            words = " · ".join(str(part) for part in (version.get("source_hash"), made, version.get("reason")) if part)
            facts.append({"label": f"v{version.get('version')}", "text": words or "—"})
    if kind == "model":
        return facts + _named(entry, ("params", "fit", "backtest"))
    runs = [_run(run) for run in (entry.get("runs") or [])[:RUNS_SHOWN] if isinstance(run, dict)]
    return facts + _named(entry, ("checks",)) + runs
