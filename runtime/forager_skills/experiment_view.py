import datetime
import json

from forager_runtime import supervisor
from forager_skills import experiment_tools, playbook, proposal_tools
from forager_skills.errors import needs_action

LIVE = experiment_tools.LIVE
NAMES = {"signals": "Signals", "views": "Views", "lead": "the Lead", "local": "you", "judge": "the judge"}
ORDER = {"signals": 0, "views": 1}
WINDOW_DAYS = 30
SHOWN_DECIDED = 12
NO_EXPERIMENT = "No experiment has started on this machine yet. A miner starts one when it has a change to test, and the supervisor's judge decides it."
NO_PROGRESS = "No supervisor runs on this machine, so the live experiments show no rounds or gain: the judge that measures them is the supervisor's. forager start starts it."
GUARD_WORDS = {"too_similar_rate": "too similar", "model_spend": "model spend", "calibration_error": "calibration error", "own_correlation": "own correlation"}


def experiments_view():
    rows = experiment_tools.records()
    judged = supervisor.running()
    measured = [experiment_tools.progressed(row, judged) for row in rows]
    live = sorted((row for row in measured if row.get("state") in LIVE), key=_live_order)
    decided = sorted((row for row in measured if row.get("state") not in LIVE), key=_decided_order, reverse=True)
    queue = proposal_tools.queues()
    proposals = {row.get("id"): row for row in proposal_tools.proposals()}
    return {
        "summary": _summary(measured, queue),
        "rows": [_row(row, proposals) for row in live + decided[:SHOWN_DECIDED]],
        "queue": _queue_line(queue),
        "waiting": [{"miner": NAMES[miner], "entry": item["entry"], "title": item["title"], "expected": _expected(miner, item["expected"])} for miner, items in queue.items() for item in items],
        "note": NO_PROGRESS if live and not judged else None,
        "empty": NO_EXPERIMENT if not rows else None,
    }


def _number(text):
    tail = str(text or "").removeprefix("E-")
    return int(tail) if tail.isdigit() else 0


def _live_order(row):
    return (ORDER.get(row.get("miner"), 2), _number(row.get("id")))


def _decided_order(row):
    return (str(row.get("decided_at") or ""), _number(row.get("id")))


def _moment(text):
    try:
        moment = datetime.datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    return moment if moment.tzinfo else moment.replace(tzinfo=datetime.UTC)


def _recent(text):
    moment = _moment(text)
    return moment is not None and datetime.datetime.now(datetime.UTC) - moment <= datetime.timedelta(days=WINDOW_DAYS)


def _stamp(text):
    moment = _moment(text)
    if moment is None:
        return None
    local = moment.astimezone()
    return f"{local.day} {local.strftime('%b %H:%M')}"


def _at(text):
    moment = _moment(text)
    if moment is None:
        return None
    local = moment.astimezone()
    if local.date() == datetime.datetime.now().astimezone().date():
        return local.strftime("at %H:%M")
    return f"on {local.day} {local.strftime('%b at %H:%M')}"


def _summary(rows, queue):
    parts = []
    for miner in ("signals", "views"):
        live = sum(1 for row in rows if row.get("miner") == miner and row.get("state") in LIVE)
        waiting = len(queue.get(miner, []))
        parts.append(f"{NAMES[miner]} {live} live" + (f" · {waiting} queued" if waiting else ""))
    recent = [row for row in rows if row.get("state") not in LIVE and _recent(row.get("decided_at"))]
    kept = sum(1 for row in recent if row.get("state") == "kept")
    reverted = sum(1 for row in recent if row.get("state") in ("reverted", "stopped"))
    parts.append(f"last {WINDOW_DAYS} days: {kept} kept · {reverted} reverted · {_retired()} retired")
    return "  │  ".join(parts)


def _retired():
    count = 0
    for miner in playbook.MINERS:
        try:
            history = playbook._rows(miner)
        except ValueError as error:
            raise needs_action(f"The {miner} playbook's history has a line that cannot be read ({error})") from error
        count += sum(1 for row in history if row.get("outcome") == "retired" and _recent(row.get("created_at")))
    return count


def _row(row, proposals):
    state, state_tone = _state(row)
    gain, gain_tone = _gain(row)
    return {
        "id": row.get("id"),
        "experiment": f"{row.get('id')} {NAMES.get(row.get('miner'), row.get('miner'))}",
        "change": _change(row, proposals),
        "share": _share(row.get("share")),
        "sample": _sample(row),
        "gain": gain,
        "gain_tone": gain_tone,
        "state": state,
        "state_tone": state_tone,
        "live": row.get("state") in LIVE,
        "detail": _detail(row, state),
    }


def _raw(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False)


def _figure(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return str(value)
    if isinstance(value, float) and round(value, 2) == value:
        return f"{value:.2f}"
    return f"{value:g}"


def _setting(name, value):
    if name == "family_weights" and isinstance(value, dict):
        return ", ".join(f"{family} family weight {_figure(weight)}" for family, weight in value.items())
    return f"{name} {_figure(value)}"


def _rival(row):
    arms = row.get("arms") if isinstance(row.get("arms"), dict) else {}
    a = arms.get("a")
    return a.get("algorithm") if isinstance(a, dict) else a if isinstance(a, str) else None


def _change(row, proposals):
    b = row.get("b")
    if not isinstance(b, dict) or len(b) == 0:
        return _raw(b)
    if "proposal" in b:
        try:
            shown = proposal_tools._shown(proposals[b["proposal"]])
        except (KeyError, TypeError):
            return f"proposal {b['proposal']}"
        return f"{shown['entry']}: {shown['title']}"
    if isinstance(b.get("settings"), dict) and b["settings"]:
        return ", ".join(_setting(name, value) for name, value in b["settings"].items())
    if "algorithm" in b:
        rival = _rival(row)
        return f"algorithm {b['algorithm']}" + (f", against {rival}" if rival else "")
    for kind in ("model", "pipeline"):
        if kind in b:
            return f"{kind} {b[kind]} v{b.get('version')}"
    if "rung" in b:
        return f"rung {b['rung']}"
    return _raw(b)


def _share(share):
    if share == "shadow":
        return "shadow"
    if isinstance(share, (int, float)) and not isinstance(share, bool):
        return f"{round(share * 100)}%"
    return "—"


def _dict(row, name):
    value = row.get(name)
    return value if isinstance(value, dict) else {}


def _day(row):
    moment = _moment(row.get("plan_recorded_at"))
    return None if moment is None else (datetime.datetime.now(datetime.UTC) - moment).days + 1


def _sample(row):
    sample, effect = _dict(row, "sample"), _dict(row, "effect")
    if row.get("miner") == "views":
        days, day = sample.get("window_days"), _day(row)
        if row.get("state") in LIVE:
            return f"day {day} of {days}" if day and days else "—"
        return f"{days} days" if days else "—"
    rounds = sample.get("done") if row.get("state") in LIVE else effect.get("pairs")
    if rounds is None:
        return "—"
    planned = sample.get("min_pairs")
    return f"{rounds} of {planned} rounds" if planned and row.get("state") in LIVE else f"{rounds} rounds"


def _signed(value, digits, unit=""):
    return (f"{value:+.{digits}f}" + unit).replace("-", "−")


def _readable(effect):
    return isinstance(effect.get("delta"), (int, float)) or isinstance(_dict(effect, "absolute").get("delta"), (int, float))


def _interval(row):
    effect = _dict(row, "effect")
    if not _readable(effect):
        return None
    if row.get("miner") == "views":
        absolute = _dict(effect, "absolute")
        figures, unit, scale, digits = (absolute.get("delta"), absolute.get("low"), absolute.get("high")), " pts", 1, 1
    else:
        figures, unit, scale, digits = (effect.get("delta"), effect.get("low"), effect.get("high")), "%", 100, 1
    if any(not isinstance(figure, (int, float)) for figure in figures):
        return None
    delta, low, high = (figure * scale for figure in figures)
    if unit == " pts":
        text = f"{_signed(delta, digits, unit)} ({_signed(low, digits)} to {_signed(high, digits)})"
    else:
        text = f"{_signed(delta, digits, unit)} ({_signed(low, digits, unit)} to {_signed(high, digits, unit)})"
    return text, low, high


def _gain(row):
    found = _interval(row)
    if found is None:
        return "—", "faint"
    text, low, high = found
    return text, "good" if low > 0 else "bad" if high < 0 else None


def _worse(row):
    guards = row.get("guards") if isinstance(row.get("guards"), list) else []
    return [guard.get("name") for guard in guards if isinstance(guard, dict) and guard.get("worse")]


def _state(row):
    state = row.get("state")
    if state in LIVE:
        return ("smoke test" if state == "smoke" else "running"), "good"
    if state == "kept":
        version = row.get("version")
        return (f"kept · {NAMES.get(row.get('miner'), row.get('miner'))} v{version}" if version else "kept"), "good"
    if state == "reverted":
        return "reverted · " + _why_reverted(row), "warn"
    if state == "stopped":
        worse = _worse(row)
        return "stopped · " + (f"{_guard_name(worse[0])} worse" if worse else "worse"), "bad"
    if state == "ended_by_era":
        return "ended · the era changed", "warn"
    return str(state), None


def _why_reverted(row):
    if row.get("decided_by") == "local":
        return "stopped by you"
    worse = _worse(row)
    if worse:
        return f"{_guard_name(worse[0])} worse"
    found = _interval(row)
    if found is None:
        return "too few rounds"
    _, low, high = found
    if low <= 0 <= high:
        return "a tie"
    return "worse" if high < 0 else "by " + NAMES.get(row.get("decided_by"), str(row.get("decided_by")))


def _guard_name(name):
    return "local checks" if name == "local_check_pass_share" else GUARD_WORDS.get(name, str(name))


def _one_in(share):
    return f"1 in {round(1 / share):,}" if isinstance(share, (int, float)) and share > 0 else "none"


def _guard(guard):
    name, a, b, delta = guard.get("name"), guard.get("a"), guard.get("b"), guard.get("delta")
    if not isinstance(a, (int, float)) or not isinstance(b, (int, float)):
        text = f"{_guard_name(name)} {_signed(delta, 3) if isinstance(delta, (int, float)) else '—'}"
    elif name == "local_check_pass_share":
        text = f"passed local checks {_one_in(a)} → {_one_in(b)}"
    elif name == "too_similar_rate":
        text = f"too similar {a:.0%} → {b:.0%}"
    elif name == "novelty":
        text = f"novelty {_signed(b - a, 2)}"
    elif name == "model_spend":
        text = f"model spend ${a:.2f} → ${b:.2f}"
    else:
        text = f"{_guard_name(name)} {_figure(a)} → {_figure(b)}"
    return text + (" (worse)" if guard.get("worse") else "")


def _guards(row):
    guards = [guard for guard in (row.get("guards") or []) if isinstance(guard, dict)]
    if not guards:
        return {"label": "guards", "text": "none measured yet" if row.get("state") in LIVE else "none recorded", "tone": None}
    return {"label": "guards", "text": " · ".join(_guard(guard) for guard in guards), "tone": "bad" if _worse(row) else "good"}


def _title(row, state):
    if row.get("state") in LIVE:
        since = _stamp(row.get("plan_recorded_at"))
        return f"{row.get('id')} · {state}" + (f" since {since}" if since else "")
    who = NAMES.get(row.get("decided_by"), row.get("decided_by"))
    at = _at(row.get("decided_at"))
    return f"{row.get('id')} · {state.split(' · ')[0]}" + (f" {at}" if at else "") + (f" by {who}" if who else "")


def _plan(row):
    when = _stamp(row.get("plan_recorded_at"))
    if when is None:
        return {"label": "plan", "text": "not recorded", "tone": "warn"}
    by = " by the supervisor" if row.get("plan_recorded_by") == "supervisor" else ""
    after = ", before the first block" if row.get("label") == "registered" else " · exploratory"
    return {"label": "plan", "text": f"recorded{by} {when}{after}", "tone": None}


def _design(row):
    design, effect, sample = _dict(row, "design"), _dict(row, "effect"), _dict(row, "sample")
    pairs = sample.get("done") if row.get("state") in LIVE else effect.get("pairs")
    minutes = design.get("block_minutes")
    blocks = f"{minutes}-minute blocks" if minutes else "blocks"
    count = f"{pairs} pairs" if isinstance(pairs, int) else "pairs"
    return {"label": "design", "text": f"{count} of {blocks}, random order, a new seed each", "tone": None}


def _why(row, state):
    word = state.split(" · ")[0]
    if row.get("state") in LIVE:
        effect = _dict(row, "effect")
        if row.get("unmeasured"):
            return {"label": "so far", "text": row["unmeasured"], "tone": "warn"}
        if not _readable(effect) and effect.get("reason"):
            return {"label": "so far", "text": effect["reason"], "tone": None}
        return None
    if row.get("state") == "kept":
        sample, effect = _dict(row, "sample"), _dict(row, "effect")
        planned, pairs = sample.get("min_pairs"), effect.get("pairs")
        at = " at the sample" if isinstance(planned, int) and isinstance(pairs, int) and pairs >= planned else ""
        return {"label": "why kept", "text": f"the interval cleared zero{at}; no guard worse", "tone": None}
    reason = row.get("reason") or (_dict(row, "effect").get("reason"))
    return {"label": f"why {word}", "text": str(reason) if reason else "no reason was recorded", "tone": None}


def _long_run(row):
    if row.get("state") != "kept":
        return None
    run = _dict(row, "long_run")
    if not run:
        return {"label": "long run", "text": "not followed yet: this version does not follow kept changes", "tone": "faint"}
    if run.get("in") is not None and run.get("of") is not None:
        return {"label": "long run", "text": f"{run.get('state', 'following')} · {run['in']} of {run['of']} out-of-sample results in", "tone": None}
    return {"label": "long run", "text": _raw(run), "tone": None}


def _detail(row, state):
    facts = [_plan(row), _design(row), _guards(row), _why(row, state), _long_run(row)]
    return {"title": _title(row, state), "facts": [fact for fact in facts if fact], "full": _full(row)}


def _full(row):
    found = _interval(row)
    pairs = _dict(row, "effect").get("pairs")
    words = {
        "share": _share(row.get("share")),
        "effect": f"{found[0]} over {pairs} pairs" if found else None,
        "guards": _guards(row)["text"],
        "decided_by": NAMES.get(row.get("decided_by"), row.get("decided_by")),
        "plan_recorded_at": _stamp(row.get("plan_recorded_at")),
    }
    shown = []
    for key in experiment_tools.REPORTED:
        value = words.get(key) if words.get(key) is not None else row.get(key)
        if value is not None:
            shown.append({"label": key.replace("_", " "), "text": value if isinstance(value, str) else _raw(value)})
    if row.get("unmeasured"):
        shown.append({"label": "unmeasured", "text": row["unmeasured"]})
    return shown


def _expected(miner, value):
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        return str(value)
    return _signed(value, 1, " pts") if miner == "views" else _signed(value * 100, 1, "%")


def _queue_line(queue):
    best = [f"{NAMES[miner]}: {items[0]['entry']}, {items[0]['title']} (expected {_expected(miner, items[0]['expected'])})" for miner, items in queue.items() if items]
    return "Queue · " + ("  │  ".join(best) if best else "nothing waiting")
