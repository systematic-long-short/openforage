from forager_skills import lead_view, locks, pipeline_view, settings, spend, stack_tools

NOT_SENT = "The server serves views, but view.submit is not built in this version yet, so this machine has sent no view."
NOT_ENDED = "The server serves views, but view.status and view.calibration are not built in this version yet, so the ended views and their calibration are not read."
NOT_SCORED = "objective.read is not in this version yet, so the view score per day is not drawn."
NOT_COUNTED = "Open, ended, right way and view score count the views each model sent; view.submit is not built in this version yet."
NO_VIEW_PIPELINE = "no view pipeline yet"
NO_CADENCE = "no view pipeline has a cadence"
PAUSED = "view pipelines paused"
NOT_RUN = "not run in this version"


def views_view():
    lock = locks.views()
    ledger = spend.today(settings.read())
    shown = {"open": lock["open"], "spent_today_usd": ledger["by_agent"].get("views", 0.0)}
    if not lock["open"]:
        return shown
    models = [entry for entry in map(stack_tools._model, stack_tools._folders("models")) if entry.get("state") != "retired"]
    pipelines = [entry for entry in map(stack_tools._pipeline, stack_tools._folders("pipelines")) if entry.get("kind") == "view" and entry.get("state") != "retired"]
    shown.update({
        "views": lead_view._status().get("miners", {}).get("views", {}),
        "summary": f"{_models(len(models))} · {_cadence(pipelines)}",
        "open_views": NOT_SENT,
        "ended": NOT_ENDED,
        "score": NOT_SCORED,
        "models": [_row(entry) for entry in models],
    })
    shown.update({"models_unread": NOT_COUNTED} if models else {"empty": pipeline_view.EMPTY})
    return shown


def _models(count):
    if not count:
        return "no models yet"
    return f"{count} model" + ("" if count == 1 else "s")


def _cadence(pipelines):
    running = [entry for entry in pipelines if entry.get("state") == "running"]
    minutes = sorted({entry["cadence_minutes"] for entry in running if stack_tools._cadence(entry.get("cadence_minutes"))})
    if minutes:
        every = _listed([pipeline_view._every(value) for value in minutes])
        return ("view pipeline every " if len(minutes) == 1 else "view pipelines every ") + every + ", " + NOT_RUN
    if running:
        return NO_CADENCE
    return PAUSED if pipelines else NO_VIEW_PIPELINE


def _row(entry):
    params = entry.get("params") if isinstance(entry.get("params"), dict) else {}
    pairs = params.get("pairs") if isinstance(params.get("pairs"), list) else []
    parts = [entry.get("kind"), _listed([str(pair) for pair in pairs if pair])]
    if entry.get("state") == "paused":
        parts.append("paused")
    row = {"id": entry.get("id"), "what": " · ".join(part for part in parts if part) or "—"}
    refit = params.get("refit")
    if isinstance(refit, str) and refit.strip():
        row["refit"] = refit
    return row


def _listed(items):
    if len(items) <= 2:
        return " and ".join(items)
    return ", ".join(items[:-1]) + " and " + items[-1]
