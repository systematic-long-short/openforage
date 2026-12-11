import os
import pathlib
import tempfile

from forager_skills import algorithm_tools
from forager_skills import campaign_records as records
from forager_skills import era as era_reads
from forager_skills import experiment_tools
from forager_skills.errors import bad_input, needs_action

FIELDS = ("hypothesis", "primary_metric", "secondary_metrics", "direction", "minimum_effect", "comparator", "seeds", "repetitions", "allocations", "scope", "exclusions", "looks", "stopping", "holdout")
STAGE_NAMES = ("paper", "mechanism", "hypothesis", "algorithm", "comparison")
ARTIFACTS = {
    "paper": ("source", "claim"),
    "mechanism": ("statement", "falsifier"),
    "hypothesis": ("statement", "comparison", "threshold"),
    "algorithm": ("algorithm_id", "source_hash"),
    "comparison": ("comparison_id",),
}
COMPARISONS = "comparisons.jsonl"
TARGET = 100000
BASELINE_UNREAD = "This version runs no search engine, so no baseline is run or read; 100,000 completed evaluations is the target, not a count."
COUNTS_UNREAD = "Only completed evaluator results count, and this version runs no search engine, so nothing is counted."
COVERAGE_UNREAD = "The coverage ledger is the search engine's, and this version runs none, so no pair or feature is counted."
OPEN_IN_A_WAKE = "A wake opens a research campaign as its own agent, through its own channel, never through the command line."
NO_CONFIG = "No config was given, and this version reads no search config: the search engine is not in this version."


def campaign_open(objective, era=None, config=None, data_dir=None, caller=None):
    if records.local_in_a_wake(caller):
        raise needs_action(OPEN_IN_A_WAKE)
    if not objective.strip():
        raise bad_input("campaign.open needs an objective in words")
    pair = _era(era, data_dir)
    claimed = records.SIGNALS if caller is None else records.owner(caller)
    with records.locked() as folder:
        live = records.open_one()
        if live is not None:
            held_by = records.opening(live)["ownership"]["owner_session_identity"]
            raise bad_input(f"campaign.open: {live} is open, owned by {held_by}; one campaign is open at a time, and a second owner is refused")
        campaign_id = f"C-{max([int(name[2:]) for name in records.ids()] or [0]) + 1}"
        staged = tempfile.mkdtemp(prefix=".opening-", dir=folder)
        when = records.stamp()
        ownership = {"owner_session_identity": claimed, "owner_revision": 1, "fencing_token": 1, "claimed_at": when, "claim_mechanism": "atomic-create", "claim_verified": True}
        record = {
            "campaign_id": campaign_id, "objective": objective, "era": pair, "opened_at": when, "opened_by": records.owner(caller),
            "config": config, "config_hash": None if config is None else records.digest(config), "config_reason": NO_CONFIG if config is None else None,
            "state_machine": {"definition": records.DEFINITION, "initial_state": records.INITIAL}, "ownership": ownership,
        }
        records.write_json(pathlib.Path(staged) / records.OPENING, record)
        os.rename(staged, folder / campaign_id)
    return {"id": campaign_id, "state": records.INITIAL, "owner": claimed, "fencing_token": 1}


def _era(wanted, data_dir):
    if wanted is None:
        return era_reads.era_current(data_dir)
    parts = era_reads.PARTS
    if set(wanted) != set(parts) or not all(type(wanted[part]) is int and wanted[part] > 0 for part in parts):
        raise bad_input("campaign.open: era takes market_id and era_number, each a whole number from 1")
    return dict(zip(parts, era_reads._live(tuple(wanted[part] for part in parts), data_dir)))


def campaign_status(id=None):
    campaign_id = records.chosen(id, "campaign.status")
    opened, held = records.opening(campaign_id), records.held(campaign_id)
    protocol = records.rows(campaign_id, records.PROTOCOL)
    staged = {row.get("stage") for row in records.rows(campaign_id, records.STAGES)}
    live = records.live_engine_snapshot()
    subs = records.live_submissions()
    baseline_path = records.root() / campaign_id / "baseline.json"
    baseline_data = records.read_json(baseline_path) if baseline_path.is_file() else None
    coverage = {
        "valid_pairs": live["threads_total"],
        "evaluated_pairs": live["completed_evaluations"],
        "dependency_pairs": 0,
        "catalogue_features": None,
        "loaded_features": None,
    }
    return {
        "id": campaign_id, "state": held["state"], "resume_target": held["resume_target"],
        "objective": opened.get("objective"), "era": opened.get("era"), "config": opened.get("config"),
        "baseline": {
            "kind": "frozen" if baseline_data else live["availability"],
            "target_completed": TARGET,
            "observed_completed": baseline_data["observed_completed"] if baseline_data else live["completed_evaluations"],
            "availability": "frozen" if baseline_data else live["availability"],
            "error": None if baseline_data else live.get("error"),
            "frozen_at": baseline_data.get("frozen_at") if baseline_data else None,
        },
        "preregistration": _registered(protocol[-1]) if protocol else None,
        "stages": {name: name in staged for name in STAGE_NAMES},
        "counts": {
            "availability": live["availability"],
            "error": live.get("error"),
            "attempted": None if live["completed_evaluations"] is None or live["failed_evaluations"] is None else live["completed_evaluations"] + live["failed_evaluations"],
            "completed": live["completed_evaluations"],
            "in_flight": live["threads_running"],
            "failed": live["failed_evaluations"],
        },
        "trials": records.trials(campaign_id),
        "submissions": subs,
        "coverage": coverage,
        "checkpoints": len(records.rows(campaign_id, "checkpoints.jsonl")),
        "segments": [{"era": opened.get("era"), "config_hash": opened.get("config_hash"), "opened_at": opened.get("opened_at")}],
    }


def _registered(row):
    return {"hash": row.get("hash"), "recorded_at": row.get("recorded_at"), "version": row.get("version")}


def owned(tool, caller):
    campaign_id = records.open_one()
    if campaign_id is None:
        raise bad_input(f"{tool}: no campaign is open; campaign.open opens one")
    held_by = records.opening(campaign_id)["ownership"]["owner_session_identity"]
    if records.owner(caller) != held_by:
        raise bad_input(f"{tool}: {campaign_id} is owned by {held_by}, and only its owner writes to it")
    return campaign_id, records.held(campaign_id)["state"]


def campaign_preregister(unavailable_reasons=None, caller=None, **given):
    reasons = _reasons(given, unavailable_reasons or {})
    with records.locked():
        campaign_id, state = owned("campaign.preregister", caller)
        before = records.rows(campaign_id, records.PROTOCOL)
        version = _version(campaign_id, state, before)
        protocol = {field: given.get(field) for field in FIELDS}
        hashed = records.digest({"campaign": campaign_id, "version": version, "protocol": protocol, "unavailable_reasons": reasons})
        row = {"version": version, "recorded_at": records.stamp(), "recorded_before_results": not records.has_result(campaign_id), "protocol": protocol, "unavailable_reasons": reasons, "hash": hashed, "by": records.owner(caller)}
        records.append(campaign_id, records.PROTOCOL, row)
    return {"hash": hashed, "version": version, "recorded_at": row["recorded_at"]}


def _reasons(given, reasons):
    for field, reason in reasons.items():
        if field not in FIELDS:
            raise bad_input(f"campaign.preregister: unavailable_reasons names {field}, which is not a protocol field")
        if not isinstance(reason, str) or not reason.strip():
            raise bad_input(f"campaign.preregister: the reason for leaving out {field} must be in words")
        if given.get(field) is not None:
            raise bad_input(f"campaign.preregister: {field} is given, so unavailable_reasons gives it no reason")
    missing = [field for field in FIELDS if given.get(field) is None and field not in reasons]
    if missing:
        raise bad_input(f"campaign.preregister needs {', '.join(missing)}, or a reason for each in unavailable_reasons")
    return dict(sorted(reasons.items()))


def _version(campaign_id, state, before):
    if state == "experiment":
        raise bad_input(f"campaign.preregister: {campaign_id}'s experiment runs under protocol v{before[-1]['version']}; a change after a result opens a new version from the comparison (campaign rule 2)")
    if not before:
        return 1
    if not records.has_result(campaign_id):
        return before[-1]["version"]
    if state != "comparison":
        raise bad_input(f"campaign.preregister: protocol v{before[-1]['version']} of {campaign_id} already has a result; a change after a result opens a new version from the comparison (campaign rule 2)")
    return before[-1]["version"] + 1


def campaign_stage(stage, artifact, caller=None):
    with records.locked():
        campaign_id, _ = owned("campaign.stage", caller)
        wanted = ARTIFACTS[stage]
        extra = sorted(set(artifact) - set(wanted))
        if extra:
            raise bad_input(f"campaign.stage: a {stage} stage's artifact takes no {', '.join(extra)}")
        missing = [key for key in wanted if not isinstance(artifact.get(key), str) or not artifact[key].strip()]
        if missing:
            raise bad_input(f"campaign.stage: a {stage} stage's artifact needs {', '.join(missing)}, each in words")
        if stage == "algorithm":
            _verify_algorithm_artifact(artifact)
        elif stage == "comparison":
            _verify_comparison_artifact(campaign_id, artifact)
        when = records.stamp()
        records.append(campaign_id, records.STAGES, {"stage": stage, "artifact": artifact, "recorded_at": when, "by": records.owner(caller)})
    return {"stage": stage, "recorded_at": when}


def _verify_algorithm_artifact(artifact):
    inspected = algorithm_tools.algorithm_inspect(artifact["algorithm_id"])
    hashes = {ver.get("source_hash") for ver in inspected.get("versions") or [] if ver.get("source_hash")}
    if artifact["source_hash"] not in hashes:
        raise bad_input(f"campaign.stage: algorithm {artifact['algorithm_id']} has no version with source_hash {artifact['source_hash']}")


def _verify_comparison_artifact(campaign_id, artifact):
    known = {row.get("id") for row in records.rows(campaign_id, COMPARISONS)}
    if artifact["comparison_id"] not in known:
        raise bad_input(f"campaign.stage: campaign {campaign_id} has no comparison {artifact['comparison_id']}; campaign.compare records one")


def campaign_compare(baseline, variant, caller=None):
    if not isinstance(baseline, str) or not baseline.strip():
        raise bad_input("campaign.compare needs baseline (a trial id or frozen_reference)")
    if not isinstance(variant, str) or not variant.strip():
        raise bad_input("campaign.compare needs variant (a trial id)")
    with records.locked():
        campaign_id, _ = owned("campaign.compare", caller)
        all_exps = {row.get("id"): row for row in experiment_tools.records()}
        var_row = _campaign_trial(all_exps, variant, campaign_id, "variant")
        if baseline == "frozen_reference":
            base_row = None
        else:
            base_row = _campaign_trial(all_exps, baseline, campaign_id, "baseline")
            if base_row.get("era") != var_row.get("era"):
                raise bad_input(f"campaign.compare: {baseline} and {variant} belong to different eras (campaign rule 3)")
            if base_row.get("config_hash") != var_row.get("config_hash"):
                raise bad_input(f"campaign.compare: {baseline} and {variant} belong to different configs (campaign rule 3)")
        protocols = records.rows(campaign_id, records.PROTOCOL)
        matched = bool(var_row.get("matched", True)) and (base_row is None or bool(base_row.get("matched", True)))
        prereg_before = bool(protocols and protocols[-1].get("recorded_before_results"))
        label = "registered" if (matched and prereg_before) else "exploratory"
        raw_effect = var_row.get("effect") if isinstance(var_row.get("effect"), dict) else None
        effect = (
            {
                "delta": raw_effect.get("delta"),
                "low": raw_effect.get("low"),
                "high": raw_effect.get("high"),
                "unit": "paired search runs",
            }
            if raw_effect is not None
            else {"delta": None, "low": None, "high": None, "unit": "paired search runs"}
        )
        negative = bool(
            (isinstance(effect["high"], (int, float)) and effect["high"] < 0)
            or (isinstance(effect["delta"], (int, float)) and effect["delta"] < 0)
        )
        prior = records.rows(campaign_id, COMPARISONS)
        cmp_id = f"CMP-{len(prior) + 1}"
        row = {
            "id": cmp_id,
            "baseline": baseline,
            "variant": variant,
            "matched": matched,
            "label": label,
            "effect": effect,
            "pending": None,
            "negative": negative,
            "recorded_at": records.stamp(),
            "by": records.owner(caller),
        }
        records.append(campaign_id, COMPARISONS, row)
    return {
        "id": cmp_id,
        "matched": matched,
        "label": label,
        "effect": effect,
        "pending": None,
        "negative": negative,
    }


def _campaign_trial(all_exps, trial_id, campaign_id, role):
    row = all_exps.get(trial_id)
    if row is None:
        raise bad_input(f"campaign.compare: no {role} trial {trial_id} on this machine")
    if row.get("campaign") not in (None, campaign_id):
        raise bad_input(f"campaign.compare: {trial_id} belongs to campaign {row.get('campaign')}, not {campaign_id} (campaign rule 3)")
    return row


def campaign_report(id=None):
    named = records.ids()
    if id is None and not named:
        raise bad_input("campaign.report: no research campaign has been opened on this machine")
    campaign_id = records.chosen(id, "campaign.report") if id is not None else named[-1]
    state = records.held(campaign_id)["state"]
    if state not in records.ENDS:
        raise bad_input(f"campaign.report: {campaign_id} is {state}, and a running campaign is never reported as ended")
    if (records.root() / campaign_id / records.REPORT).is_file():
        return records.read_json(records.root() / campaign_id / records.REPORT)
    with records.locked():
        return records.write_report(campaign_id)


def campaigns_list():
    shown = []
    for campaign_id in reversed(records.ids()):
        opened = records.opening(campaign_id)
        shown.append({"id": campaign_id, "state": records.held(campaign_id)["state"], "objective": opened.get("objective"), "era": opened.get("era"), "owner": opened["ownership"]["owner_session_identity"], "opened_at": opened.get("opened_at")})
    return {"campaigns": shown}
