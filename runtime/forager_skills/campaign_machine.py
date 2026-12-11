import os

from forager_runtime import supervisor
from forager_skills import campaign_records as records
from forager_skills import campaign_tools
from forager_skills.errors import bad_input, needs_action

ACTIVE, HOLDS = records.ACTIVE, records.HOLDS
EDGES = (
    ("T-baseline-start", ("bootstrapping",), "baseline"),
    ("T-research-start", ("bootstrapping",), "research"),
    ("T-baseline-freeze", ("baseline",), "research"),
    ("T-protocol-open", ("research",), "experiment"),
    ("T-exploratory-compare", ("research",), "comparison"),
    ("T-horizon-reached", ("experiment",), "comparison"),
    ("T-pivot", ("comparison",), "research"),
    ("T-complete", ("comparison",), "completed"),
    ("T-hold", ACTIVE, "paused"),
    ("T-resume", HOLDS, None),
    ("T-input-needed", ACTIVE, "needs-input"),
    ("T-exhausted", ACTIVE, "exhausted"),
    ("T-stop", ACTIVE + HOLDS, "stopped"),
)
STEERING = ("T-hold", "T-resume", "T-stop")
STOPPED = "Asked from this machine's own command line, outside every wake and not over MCP."
MOVE_IN_A_WAKE = "A wake moves a research campaign as its own agent, through its own channel, never through the command line."
STOP_IN_A_WAKE = "A wake may not stop a research campaign, not even through the command line; only a person at the terminal stops one: run `forager campaign stop`"


def campaign_transition(to, reason, caller=None):
    if to == "stopped" and os.environ.get(supervisor.CHANNEL):
        raise needs_action(STOP_IN_A_WAKE)
    if records.local_in_a_wake(caller):
        raise needs_action(MOVE_IN_A_WAKE)
    with records.locked():
        campaign_id = records.open_one()
        if campaign_id is None:
            raise bad_input("campaign.transition: no campaign is open; an ended campaign never starts again, and campaign.open opens a new one")
        held = records.held(campaign_id)
        edge = _edge(campaign_id, held, to)
        if caller is None and edge not in STEERING:
            holder = records.opening(campaign_id)["ownership"]["owner_session_identity"]
            raise bad_input(f"campaign.transition: a person steers {campaign_id} by pausing, resuming or stopping it; its owner, {holder}, moves it along its research")
        if caller is not None and to != "stopped":
            campaign_tools.owned("campaign.transition", caller)
        passed, why, checkpoint = _guard(campaign_id, edge, held, to, reason)
        moved = {"from": held["state"], "to": to}
        if not passed:
            return {"ok": False, **moved, "transition_id": None, "guard": {"id": edge, "passed": False, "why": why}}
        opening = records.opening(campaign_id)
        holder = opening["ownership"]["owner_session_identity"]
        fencing = int(opening["ownership"].get("fencing_token", 1))
        if edge == "T-resume":
            fencing += 1
            opening["ownership"]["fencing_token"] = fencing
            opening["ownership"]["owner_revision"] = held["revision"] + 1
            records.write_json(records.root() / campaign_id / records.OPENING, opening)
        if checkpoint is not None:
            records.append(campaign_id, "checkpoints.jsonl", checkpoint)
        row = {
            "transition_id": edge,
            **moved,
            "timestamp": records.stamp(),
            "reason": reason,
            "owner_session_identity": holder,
            "owner_revision": held["revision"] + 1,
            "fencing_token": fencing,
            "guard_passed": True,
            "by": records.owner(caller),
        }
        records.append(campaign_id, records.TRANSITIONS, row)
        if to in records.ENDS:
            records.write_report(campaign_id)
    return {
        "ok": True,
        **moved,
        "transition_id": edge,
        "fencing_token": fencing,
        "guard": {"id": edge, "passed": True, "why": why},
    }


def _edge(campaign_id, held, to):
    state = held["state"]
    for edge, sources, target in EDGES:
        if state in sources and (target == to or (target is None and to in ACTIVE)):
            return edge
    reachable = [target or held["resume_target"] for _, sources, target in EDGES if state in sources]
    raise bad_input(f"campaign.transition: no transition from {state} to {to} for {campaign_id}; from {state} the machine goes to {_listed([name for name in reachable if name])}")


def _listed(names):
    return names[0] if len(names) == 1 else f"{', '.join(names[:-1])} or {names[-1]}"


def _guard(campaign_id, edge, held, to, reason):
    if edge == "T-stop":
        return True, STOPPED, None
    if edge == "T-resume":
        return _resume(campaign_id, held, to)
    if edge == "T-protocol-open":
        ok, why = _protocol_open(campaign_id)
        return ok, why, None
    if edge == "T-pivot":
        ok, why = _pivot(campaign_id, held)
        return ok, why, None
    if edge == "T-baseline-start":
        return _baseline_start(campaign_id)
    if edge == "T-baseline-freeze":
        return _baseline_freeze(campaign_id)
    if edge == "T-research-start":
        return _research_start(campaign_id)
    if edge == "T-exploratory-compare":
        return _exploratory_compare(campaign_id)
    if edge == "T-horizon-reached":
        return _horizon_reached(campaign_id)
    if edge == "T-complete":
        return _complete(campaign_id)
    if edge == "T-hold":
        return _hold(campaign_id, held, reason)
    if edge == "T-input-needed":
        return _input_needed(campaign_id, reason)
    if edge == "T-exhausted":
        return _exhausted(campaign_id, reason)
    return False, f"Unsupported transition {edge}", None


def _baseline_start(campaign_id):
    opened = records.opening(campaign_id)
    live = records.live_engine_snapshot()
    if live.get("availability") != "live":
        return False, f"Cannot start baseline: live engine snapshot is unavailable ({live.get('error')}).", None
    checkpoint = {
        "kind": "baseline_start",
        "timestamp": records.stamp(),
        "era": opened.get("era"),
        "config_hash": opened.get("config_hash"),
        "engine": live,
    }
    return True, f"Baseline started on live engine snapshot (threads={live['threads_total']}, completed={live['completed_evaluations']}).", checkpoint


def _baseline_freeze(campaign_id):
    opened = records.opening(campaign_id)
    live = records.live_engine_snapshot()
    if live.get("availability") != "live":
        return False, f"Cannot freeze baseline: live engine snapshot is unavailable ({live.get('error')}).", None
    subs = records.live_submissions()
    if subs.get("source") != "live":
        return False, f"Cannot freeze baseline: live submissions are unavailable ({subs.get('error')}).", None
    baseline = {
        "campaign_id": campaign_id,
        "frozen_at": records.stamp(),
        "era": opened.get("era"),
        "config_hash": opened.get("config_hash"),
        "observed_completed": live["completed_evaluations"],
        "threads_total": live["threads_total"],
        "submissions": subs,
    }
    records.write_json(records.root() / campaign_id / "baseline.json", baseline)
    checkpoint = {"kind": "baseline_freeze", "timestamp": baseline["frozen_at"], "baseline": baseline}
    return True, f"Baseline frozen with {live['completed_evaluations']} observed evaluations and live submission snapshot.", checkpoint


def _research_start(campaign_id):
    baseline_path = records.root() / campaign_id / "baseline.json"
    if baseline_path.is_file():
        return True, "Research started against compatible frozen baseline.", None
    checkpoint = {
        "kind": "pilot_research_start",
        "timestamp": records.stamp(),
        "mode": "pilot_unregistered",
    }
    return True, "Research started in pilot mode (tracked separately from preregistered allocations).", checkpoint


def _protocol_open(campaign_id):
    protocol = records.rows(campaign_id, records.PROTOCOL)
    if not protocol:
        return False, f"{campaign_id} has no preregistered protocol; campaign.preregister records one before any result."
    left = sorted(protocol[-1].get("unavailable_reasons") or {})
    if left:
        return False, f"{campaign_id}'s protocol v{protocol[-1].get('version')} leaves out {', '.join(left)}, each with its reason; a registered experiment needs a real value for every field."
    if not protocol[-1].get("recorded_before_results") or records.has_result(campaign_id):
        return False, f"{campaign_id}'s protocol v{protocol[-1].get('version')} was not recorded before every result, so an experiment under it could not be registered."
    return True, f"Protocol v{protocol[-1].get('version')} ({protocol[-1].get('hash')}) was recorded before any result."


def _exploratory_compare(campaign_id):
    comparisons = records.rows(campaign_id, "comparisons.jsonl")
    if not comparisons:
        return False, f"{campaign_id} has no recorded comparison yet; call campaign.compare before entering comparison.", None
    latest = comparisons[-1]
    return True, f"Exploratory comparison {latest.get('id')} recorded ({latest.get('label')}).", None


def _horizon_reached(campaign_id):
    trials = records.trials(campaign_id)
    comparisons = records.rows(campaign_id, "comparisons.jsonl")
    if not trials and not comparisons:
        return False, f"{campaign_id} has no recorded experiment trials or comparisons yet; run a trial before reaching horizon.", None
    return True, f"Horizon reached with {len(trials)} trial(s) and {len(comparisons)} comparison(s) recorded.", None


def _pivot(campaign_id, held):
    protocol = records.rows(campaign_id, records.PROTOCOL)
    newer = [row for row in protocol if held["since"] is not None and row.get("recorded_at", "") > held["since"]]
    if not newer:
        return False, f"A pivot needs a new protocol version recorded after {campaign_id} reached the comparison; campaign.preregister records it."
    return True, f"Protocol v{newer[-1].get('version')} was recorded after the comparison began."


def _complete(campaign_id):
    subs = records.live_submissions()
    if subs.get("source") != "live":
        return False, f"Cannot complete campaign: live submission ledger is unavailable ({subs.get('error')}).", None
    checkpoint = {
        "kind": "complete",
        "timestamp": records.stamp(),
        "submissions": subs,
    }
    return True, f"Completed with live submission ledger (submitted={subs['submitted']}, pending={subs['pending']}, accepted={subs['accepted']}, rejected={subs['rejected']}).", checkpoint


def _hold(campaign_id, held, reason):
    live = records.live_engine_snapshot()
    if live.get("availability") != "live":
        return False, f"Cannot pause campaign: live engine snapshot is unavailable ({live.get('error')}).", None
    checkpoint = {
        "kind": "hold",
        "timestamp": records.stamp(),
        "from_state": held["state"],
        "reason": reason,
        "engine": live,
    }
    return True, f"Paused cleanly with checkpoint recorded (threads={live['threads_total']}, running={live['threads_running']}).", checkpoint


def _resume(campaign_id, held, to):
    if to != held["resume_target"]:
        return False, f"{campaign_id} resumes only to its recorded resume target, {held['resume_target']}.", None
    live = records.live_engine_snapshot()
    if live.get("availability") != "live":
        return False, f"Cannot resume campaign: live engine snapshot is unavailable ({live.get('error')}).", None
    checkpoint = {
        "kind": "resume",
        "timestamp": records.stamp(),
        "resumed_to": to,
        "engine": live,
    }
    return True, f"Reconciled live engine snapshot and advanced fencing token to resume {to}.", checkpoint


def _input_needed(campaign_id, reason):
    if not str(reason or "").strip():
        return False, "needs-input requires a non-empty reason naming the missing input or bounded retry exhaustion.", None
    checkpoint = {"kind": "needs_input", "timestamp": records.stamp(), "reason": reason}
    return True, f"Recorded bounded wait for missing input: {reason}", checkpoint


def _exhausted(campaign_id, reason):
    if not str(reason or "").strip():
        return False, "exhausted requires a non-empty reason stating the budget or patience rule reached.", None
    live = records.live_engine_snapshot()
    if live.get("availability") != "live":
        return False, f"Cannot mark campaign exhausted: live engine snapshot is unavailable ({live.get('error')}).", None
    checkpoint = {"kind": "exhausted", "timestamp": records.stamp(), "reason": reason, "engine": live}
    return True, f"Recorded exhaustion checkpoint: {reason}", checkpoint
