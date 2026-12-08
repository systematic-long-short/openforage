from forager_skills import file_lock as fcntl
import json
from datetime import datetime, timezone

from forager_runtime import supervisor
from forager_skills import era as era_reads
from forager_skills import playbook, proposal_tools, set_up, stack_tools
from forager_skills.errors import ToolFailure, bad_input, needs_action

RECORDS = "experiments.jsonl"
LOCK = "experiments.lock"
LIVE = ("smoke", "running")
MAX_LIVE_PER_MINER = 4
DEFAULT_SHARE = {"signals": 0.5, "views": "shadow"}
DEFAULT_SAMPLE = {
    "signals": {"passing_per_arm": 100, "min_pairs": 24, "max_days": 7},
    "views": {"window_days": 30, "min_ended_per_arm": 10},
}
LISTED = ("id", "miner", "b", "share", "sample", "effect", "state", "decision", "label")
REPORTED = (
    "id", "miner", "hypothesis", "arms", "design", "share", "sample", "effect", "guards", "state", "decision",
    "decided_by", "reason", "label", "campaign", "plan_recorded_at", "long_run",
)
NO_EXPERIMENT = "No experiment has started on this machine yet; experiment.start opens one."
NO_JUDGE = "The judge is the supervisor's, and no supervisor runs on this machine, so nothing is decided; forager start starts it."
NOT_YET = "no gain is read before pair {first}: the judge neither keeps nor stops an experiment before it"
UNWRITABLE = "The experiments store cannot be written from here, so nothing was started"


def records():
    path = playbook._root() / RECORDS
    if not path.is_file():
        return []
    try:
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    except ValueError as error:
        raise needs_action(f"{path} has a line that cannot be read ({error})") from error
    return merged(row for row in rows if isinstance(row, dict))


def merged(rows):
    latest = {}
    for row in rows:
        latest[row.get("id")] = {**latest.get(row.get("id"), {}), **row}
    return list(latest.values())


def experiment_list(miner=None, state=None, limit=None):
    rows = [row for row in reversed(records()) if miner in (None, row.get("miner")) and state in (None, row.get("state"))]
    judged = supervisor.running()
    return {"experiments": [_listed(progressed(row, judged)) for row in rows[:limit]], "queue": proposal_tools.queues(miner)}


def progressed(row, judged):
    if row.get("state") not in LIVE or not judged:
        return _first_pair(row)
    try:
        read = supervisor.call("experiment.progress", {"id": row.get("id")})
    except supervisor.SupervisorFailure as failure:
        return {**row, "unmeasured": str(failure)}
    sample = row.get("sample") if isinstance(row.get("sample"), dict) else {}
    return _first_pair({**row, "effect": read.get("effect"), "guards": read.get("guards"), "sample": {**sample, "done": read.get("pairs")}})


def _first_pair(row):
    effect = row.get("effect")
    if not isinstance(effect, dict) or not isinstance(effect.get("first_pair"), int) or not isinstance(effect.get("pairs"), int):
        return row
    if effect["pairs"] >= effect["first_pair"]:
        return row
    unread = {"delta": None, "low": None, "high": None, "absolute": None, "reason": NOT_YET.format(first=effect["first_pair"])}
    return {**row, "effect": {**effect, **unread}}


def _listed(row):
    shown = {key: row.get(key) for key in LISTED}
    return {**shown, "unmeasured": row["unmeasured"]} if "unmeasured" in row else shown


def experiment_status(id=None, miner=None):
    rows = records()
    if not rows:
        raise needs_action(NO_EXPERIMENT)
    found = progressed(_named(rows, id, miner) if id is not None else _live(rows, miner), supervisor.running())
    shown = {key: found.get(key) for key in REPORTED}
    return {**shown, "unmeasured": found["unmeasured"]} if "unmeasured" in found else shown


def experiment_start(
    b,
    hypothesis,
    share=None,
    sample=None,
    reason=None,
    campaign=None,
    new_evidence=None,
    caller=None,
    data_dir=None,
    arms=None,
):
    if not isinstance(hypothesis, str) or not hypothesis.strip():
        raise bad_input("experiment.start needs hypothesis in words")
    miner, target_key = _validate_arm_b(b, caller, data_dir)
    chosen_share, chosen_sample = _validate_design(miner, share, sample, reason)
    era_pair = _current_era()
    label, campaign_id, config_hash = _campaign_check(campaign)
    return _locked(
        lambda: _create_experiment(
            miner,
            b,
            target_key,
            hypothesis.strip(),
            chosen_share,
            chosen_sample,
            reason,
            campaign_id,
            config_hash,
            label,
            era_pair,
            new_evidence,
            caller,
            arms,
        )
    )


def _validate_arm_b(b, caller, data_dir):
    if not isinstance(b, dict) or not b:
        raise bad_input("experiment.start: b must name one change (proposal, settings, algorithm, model, pipeline or rung)")
    keys = set(b)
    if keys == {"proposal"}:
        pid = b["proposal"]
        found = next((row for row in proposal_tools.proposals() if row.get("id") == pid), None)
        if found is None:
            raise bad_input(f"experiment.start: no proposal {pid} in the queue")
        miner = found.get("owner_miner")
        if caller in ("signals", "views") and miner != caller:
            raise bad_input(f"experiment.start: proposal {pid} belongs to the {miner} miner, not {caller}")
        target = f"playbook:{miner}:{found.get('kind')}:{found.get('target_id') or pid}"
        return miner, target
    if keys == {"settings"}:
        cfg = b["settings"]
        if not isinstance(cfg, dict) or not cfg:
            raise bad_input("experiment.start: settings must be a non-empty object")
        _check_settings_limits(cfg, data_dir)
        return "signals", "settings:signals"
    if keys == {"algorithm"}:
        aid = b["algorithm"]
        folder = playbook._root() / "algorithms" / str(aid)
        if not (folder / "algorithm.json").is_file():
            raise bad_input(f"experiment.start: no registered algorithm {aid}")
        stored = json.loads((folder / "algorithm.json").read_text(encoding="utf-8"))
        if stored.get("state") == "retired":
            raise bad_input(f"experiment.start: algorithm {aid} is retired")
        return "signals", f"algorithm:{aid}"
    if keys == {"model", "version"}:
        stack_tools._part("models", b["model"], "experiment.start")
        return "views", f"model:{b['model']}"
    if keys == {"pipeline", "version"}:
        stack_tools._part("pipelines", b["pipeline"], "experiment.start")
        return "views", f"pipeline:{b['pipeline']}"
    if keys == {"rung"}:
        if type(b["rung"]) is not int or b["rung"] < 1:
            raise bad_input("experiment.start: rung must be a whole number from 1")
        return "views", "ladder:views"
    raise bad_input("experiment.start: b must hold proposal, settings, algorithm, model+version, pipeline+version or rung")


def _check_settings_limits(cfg, data_dir):
    depth = cfg.get("max_depth")
    if depth is None:
        return
    if type(depth) is not int or depth < 0:
        raise bad_input("experiment.start: settings.max_depth must be a whole number of 0 or more")
    try:
        rules = era_reads.era_rules(data_dir=data_dir)
    except ToolFailure:
        return
    limit = (rules.get("limits") or {}).get("max_depth")
    if type(limit) is int and depth > limit:
        raise bad_input(f"experiment.start: max_depth {depth} exceeds the era's limit of {limit} (rule 3)")


def _validate_design(miner, share, sample, reason):
    default_share = DEFAULT_SHARE[miner]
    default_sample = dict(DEFAULT_SAMPLE[miner])
    chosen_share = default_share if share is None else share
    if miner == "signals":
        if isinstance(chosen_share, bool) or not isinstance(chosen_share, (int, float)) or not 0.2 <= chosen_share <= 0.5:
            raise bad_input("experiment.start: share for Signals must be a number from 0.2 to 0.5")
    elif chosen_share != "shadow":
        raise bad_input("experiment.start: Views experiments run arm B in shadow (share omitted or 'shadow')")
    chosen_sample = default_sample if sample is None else sample
    if not isinstance(chosen_sample, dict) or not chosen_sample:
        raise bad_input("experiment.start: sample must be a non-empty object")
    differs = (chosen_share != default_share) or (chosen_sample != default_sample)
    if differs and (not isinstance(reason, str) or not reason.strip()):
        raise bad_input("experiment.start needs reason when share or sample differs from the default")
    return chosen_share, chosen_sample


def _current_era():
    pair = set_up.chosen()
    return None if pair is None else {"market_id": pair[0], "era_number": pair[1]}


def _campaign_check(campaign):
    if campaign is None:
        return "registered", None, None
    from forager_skills import campaign_records

    if campaign not in campaign_records.ids():
        raise bad_input(f"experiment.start: no campaign {campaign} on this machine")
    state = campaign_records.held(campaign)["state"]
    if state in campaign_records.ENDS:
        raise bad_input(f"experiment.start: campaign {campaign} is already {state}")
    protocol = campaign_records.rows(campaign, campaign_records.PROTOCOL)
    label = "registered" if protocol else "exploratory"
    cfg_hash = campaign_records.opening(campaign).get("config_hash")
    return label, campaign, cfg_hash


def _locked(fn):
    root = playbook._root()
    try:
        root.mkdir(parents=True, exist_ok=True)
        with (root / LOCK).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return fn()
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def _create_experiment(
    miner, b, target_key, hypothesis, share, sample, reason, campaign_id, config_hash, label, era_pair, new_evidence, caller, arms
):
    rows = records()
    _refuse_lost_repeat(rows, miner, b, era_pair, new_evidence)
    live = [row for row in rows if row.get("miner") == miner and row.get("state") in LIVE]
    queued = [row for row in rows if row.get("miner") == miner and row.get("state") == "queued"]
    clash = any(row.get("target_key") == target_key for row in live)
    state = "queued" if (len(live) >= MAX_LIVE_PER_MINER or clash) else "smoke"
    nums = [int(row["id"][2:]) for row in rows if isinstance(row.get("id"), str) and row["id"].startswith("E-") and row["id"][2:].isdigit()]
    eid = f"E-{max(nums or [0]) + 1}"
    when = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    design = (
        {"kind": "blocks", "block_minutes": 15, "pairs": 0}
        if miner == "signals"
        else {"kind": "shadow", "window_days": sample.get("window_days", 30)}
    )
    entry = {
        "id": eid,
        "miner": miner,
        "b": b,
        "target_key": target_key,
        "hypothesis": hypothesis,
        "arms": arms or {"a": "current", "b": b},
        "design": design,
        "share": share,
        "sample": sample,
        "reason": reason,
        "campaign": campaign_id,
        "config_hash": config_hash,
        "era": era_pair,
        "label": label,
        "matched": True,
        "state": state,
        "decision": None,
        "decided_by": None,
        "effect": None,
        "guards": [],
        "plan_recorded_at": when,
        "long_run": None,
        "started_by": caller or "local",
        "new_evidence": new_evidence,
    }
    path = playbook._root() / RECORDS
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry, sort_keys=True) + "\n")
    exp_dir = playbook._root() / "experiments" / eid
    exp_dir.mkdir(parents=True, exist_ok=True)
    (exp_dir / "pairs.jsonl").touch(exist_ok=True)
    if state == "queued":
        return {"id": eid, "state": "queued", "queue_position": len(queued) + 1, "plan_recorded_at": when}
    return {"id": eid, "state": "smoke", "plan_recorded_at": when}


def _refuse_lost_repeat(rows, miner, b, era_pair, new_evidence):
    if isinstance(new_evidence, str) and new_evidence.strip():
        return
    for row in reversed(rows):
        if row.get("miner") == miner and row.get("b") == b and row.get("state") in ("reverted", "stopped"):
            if era_pair is None or row.get("era") in (None, era_pair):
                raise bad_input(
                    f"experiment.start: this change already lost in {row.get('id')} in this era; pass new_evidence saying what is new (D-75)"
                )


def _named(rows, wanted, miner):
    matches = [row for row in rows if row.get("id") == wanted]
    if not matches:
        raise bad_input(f"experiment.status: no experiment {wanted} on this machine")
    if miner not in (None, matches[-1].get("miner")):
        raise bad_input(f"experiment.status: {wanted} is the {matches[-1].get('miner')} miner's, not the {miner} miner's")
    return matches[-1]


def _live(rows, miner):
    live = [row for row in rows if row.get("state") in LIVE and miner in (None, row.get("miner"))]
    if not live:
        whose = "" if miner is None else f" for the {miner} miner"
        raise needs_action(f"No experiment is live{whose}; name one by its id (experiment.list lists them).")
    return live[-1]


def experiment_decide(id, decision, reason, sample=None):
    if not supervisor.running():
        raise needs_action(NO_JUDGE)
    return supervisor.call("experiment.decide", {"id": id, "decision": decision, "reason": reason, "sample": sample})
