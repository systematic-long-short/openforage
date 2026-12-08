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
UNREAD = {
    "T-baseline-start": "A baseline is a real run of the search engine on this era and config, and this version runs no search engine, so none can start.",
    "T-research-start": "Research starts against a compatible frozen baseline, or as pilot work counted apart from registered allocations. This version runs no baseline and keeps no separate pilot count, so neither can be shown.",
    "T-baseline-freeze": "The baseline's budget, frozen configuration and evidence hashes come from its run, which this version does not make.",
    "T-exploratory-compare": "An exploratory comparison is the result of a comparison, and campaign.compare, which records one, is not in this version.",
    "T-horizon-reached": "The horizon is reached when the preregistered search runs are complete, and this version runs and counts none.",
    "T-complete": "A completed campaign's report states its pending server results, and this version does not read the library's submission records.",
    "T-hold": "A pause needs a checkpoint of the campaign's search work with its workers stopped and triggers drained. The search engine keeps both, and this version runs none.",
    "T-resume": "A resume hands the campaign to a new session under an advanced fencing token after the engine's registry, status, events and checkpoints are reconciled, and this version runs no engine to reconcile.",
    "T-input-needed": "Needs-input follows the declared bounded retries of a missing input or service. The search engine keeps those retries, and this version runs none.",
    "T-exhausted": "Exhaustion is a hard resource breach or the preregistered patience rule, both read from the search engine's counts and resources, which this version does not keep.",
}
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
        passed, why = _guard(campaign_id, edge, held, to)
        moved = {"from": held["state"], "to": to}
        if not passed:
            return {"ok": False, **moved, "transition_id": None, "guard": {"id": edge, "passed": False, "why": why}}
        holder = records.opening(campaign_id)["ownership"]["owner_session_identity"]
        row = {"transition_id": edge, **moved, "timestamp": records.stamp(), "reason": reason, "owner_session_identity": holder, "owner_revision": held["revision"] + 1, "guard_passed": True, "by": records.owner(caller)}
        records.append(campaign_id, records.TRANSITIONS, row)
        if to in records.ENDS:
            records.write_report(campaign_id)
    return {"ok": True, **moved, "transition_id": edge, "guard": {"id": edge, "passed": True, "why": why}}


def _edge(campaign_id, held, to):
    state = held["state"]
    for edge, sources, target in EDGES:
        if state in sources and (target == to or (target is None and to in ACTIVE)):
            return edge
    reachable = [target or held["resume_target"] for _, sources, target in EDGES if state in sources]
    raise bad_input(f"campaign.transition: no transition from {state} to {to} for {campaign_id}; from {state} the machine goes to {_listed([name for name in reachable if name])}")


def _listed(names):
    return names[0] if len(names) == 1 else f"{', '.join(names[:-1])} or {names[-1]}"


def _guard(campaign_id, edge, held, to):
    if edge == "T-stop":
        return True, STOPPED
    if edge == "T-resume" and to != held["resume_target"]:
        return False, f"{campaign_id} resumes only to its recorded resume target, {held['resume_target']}."
    if edge == "T-protocol-open":
        return _protocol_open(campaign_id)
    if edge == "T-pivot":
        return _pivot(campaign_id, held)
    return False, UNREAD[edge]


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


def _pivot(campaign_id, held):
    protocol = records.rows(campaign_id, records.PROTOCOL)
    newer = [row for row in protocol if held["since"] is not None and row.get("recorded_at", "") > held["since"]]
    if not newer:
        return False, f"A pivot needs a new protocol version recorded after {campaign_id} reached the comparison; campaign.preregister records it."
    return True, f"Protocol v{newer[-1].get('version')} was recorded after the comparison began."
