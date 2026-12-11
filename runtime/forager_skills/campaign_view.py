import json

from forager_skills import campaign_records as records
from forager_skills import campaign_tools, experiment_tools, experiment_view

NONE_OPENED = "No research campaign has been opened on this machine. The Signals miner opens one with campaign.open, and you can with /campaign new <objective>."
OWNERS = {"signals": "Signals", "mcp": "an outside agent over MCP"}
DASH = "—"


def campaign_view():
    named = records.ids()
    if not named:
        return {"empty": NONE_OPENED}
    campaign_id = records.open_one() or named[-1]
    status = campaign_tools.campaign_status(campaign_id)
    held_by = records.opening(campaign_id)["ownership"]["owner_session_identity"]
    protocol = records.rows(campaign_id, records.PROTOCOL)
    trials = [_trial(row) for row in reversed(experiment_tools.records()) if row.get("campaign") == campaign_id]
    live = records.live_engine_snapshot()
    subs = records.live_submissions()
    baseline_path = records.root() / campaign_id / "baseline.json"
    baseline = json.loads(baseline_path.read_text(encoding="utf-8")) if baseline_path.is_file() else None
    completed_val = live.get("completed_evaluations")
    completed_str = "unavailable" if completed_val is None else f"{int(completed_val):,}"
    base_val = baseline.get("observed_completed") if isinstance(baseline, dict) else completed_val
    base_str = "unavailable" if base_val is None else f"{int(base_val):,} of {campaign_tools.TARGET:,}"
    th_run = "unavailable" if live.get("threads_running") is None else str(live.get("threads_running"))
    th_tot = "unavailable" if live.get("threads_total") is None else str(live.get("threads_total"))
    base_th = baseline.get("threads_total") if isinstance(baseline, dict) else live.get("threads_total")
    sub_str = (
        f"unavailable ({subs.get('error')})"
        if subs.get("source") != "live"
        else f"{subs.get('submitted')} · {subs.get('accepted')} · {subs.get('rejected')}"
    )
    shown = {
        "id": campaign_id,
        "state": status["state"],
        "chain": list(records.ACTIVE),
        "top": [f"era {status['era']['era_number']}", f"owner {OWNERS.get(held_by, held_by)}", status["objective"]],
        "baseline": [
            ["kind", "frozen" if baseline else live.get("availability", "unavailable")],
            ["completed", base_str],
            ["threads", "unavailable" if base_th is None else str(base_th)],
        ],
        "protocol": _protocol(protocol[-1]) if protocol else [["preregistered", "not yet"], ["primary metric", DASH], ["seeds", DASH], ["allocation", DASH]],
        "progress": [
            ["completed", completed_str],
            ["running · total threads", f"{th_run} · {th_tot}"],
            ["stages", _stages(status["stages"])],
        ],
        "server": [
            ["submitted · accepted · rejected", sub_str],
            ["pending", "unavailable" if subs.get("pending") is None else str(subs.get("pending"))],
            ["fencing token", str(records.opening(campaign_id)["ownership"].get("fencing_token", 1))],
        ],
        "trials": trials,
        "foot": f"{campaign_id} · {status['state']} · {completed_str} completed",
    }
    return shown


def _protocol(row):
    given = row.get("protocol") if isinstance(row.get("protocol"), dict) else {}
    seeds = given.get("seeds")
    when = experiment_view._stamp(row.get("recorded_at")) or DASH
    return [
        ["preregistered", f"{when} · {str(row.get('hash') or DASH)[:8]}"],
        ["primary metric", given.get("primary_metric") or _left(row, "primary_metric")],
        ["seeds", ", ".join(str(seed) for seed in seeds) if seeds else _left(row, "seeds")],
        ["allocation", _allocation(given.get("allocations")) or _left(row, "allocations")],
    ]


def _left(row, field):
    reasons = row.get("unavailable_reasons") if isinstance(row.get("unavailable_reasons"), dict) else {}
    return f"left out: {reasons[field]}" if field in reasons else DASH


def _allocation(allocations):
    if not isinstance(allocations, dict) or not allocations:
        return None
    return " · ".join(f"{arm} {amount:,}" if type(amount) is int else f"{arm} {amount}" for arm, amount in allocations.items())


def _stages(stages):
    done = [name for name in campaign_tools.STAGE_NAMES if stages.get(name)]
    following = next((name for name in campaign_tools.STAGE_NAMES if not stages.get(name)), None)
    return f"{len(done)} of 5" + (f" · {following} next" if following else "")


def _trial(row):
    gain, gain_tone = experiment_view._gain(row)
    decision, decision_tone = experiment_view._state(row)
    found = experiment_view._interval(row)
    negative = found is not None and found[2] < 0
    label = (row.get("label") or DASH) + (" · negative" if negative else "")
    label_tone = "good" if row.get("label") == "registered" else "warn" if row.get("label") == "exploratory" else None
    plain = None if decision_tone == "warn" else decision_tone
    return {"id": row.get("id"), "hypothesis": row.get("hypothesis") or DASH, "gain": gain, "gain_tone": gain_tone, "decision": decision, "decision_tone": plain, "label": label, "label_tone": label_tone}
