from forager_skills import catalogue, locks
from forager_skills.errors import bad_input, needs_action

AGENTS = ("lead", "signals", "views")
LIBRARY_READERS = ("lead", "signals")
ONLY = {
    "library.catalog": LIBRARY_READERS,
    "library.patterns": LIBRARY_READERS,
    "library.suggestions": LIBRARY_READERS,
    "library.stats": LIBRARY_READERS,
    "threads.list": LIBRARY_READERS,
    "threads.start": ("signals",),
    "threads.stop": ("signals",),
    "threads.pause": ("signals",),
    "threads.resume": ("signals",),
    "threads.scale": ("signals",),
    "threads.inspect": LIBRARY_READERS,
    "budget.set": ("lead",),
    "miners.start": ("lead",),
    "miners.stop": ("lead",),
    "miners.status": ("lead",),
    "signal.compose": ("signals",),
    "signal.simulate": ("signals",),
    "signal.submit": ("signals",),
    "signal.batch": ("signals",),
    "signal.status": LIBRARY_READERS,
    "strategy.simulate": ("signals",),
    "strategy.submit": ("signals",),
    "market.prices": ("views",),
    "market.funding": ("views",),
    "webfetch": ("views",),
    "playbook.propose": ("signals", "views"),
    "experiment.start": ("signals", "views"),
    "experiment.decide": ("signals", "views"),
    "experiment.evaluate": ("signals", "views"),
    "algorithm.list": LIBRARY_READERS,
    "algorithm.inspect": LIBRARY_READERS,
    "algorithm.create": ("signals",),
    "algorithm.edit": ("signals",),
    "algorithm.trial": ("signals",),
    "algorithm.retire": ("signals",),
    "view.submit": ("views",),
    "view.status": ("views", "lead"),
    "view.calibration": ("views",),
    "view.check": ("views",),
    "pipeline.list": ("views", "lead"),
    "pipeline.inspect": ("views",),
    "pipeline.create": ("views",),
    "pipeline.edit": ("views",),
    "pipeline.run": ("views",),
    "model.create": ("views",),
    "model.fit": ("views",),
    "model.backtest": ("views",),
    "model.inspect": ("views", "lead"),
    "view.draft": ("views",),
    "pipeline.set": ("views",),
    "pipeline.retire": ("views",),
    "model.retire": ("views",),
    "campaign.open": ("signals",),
    "campaign.preregister": ("signals",),
    "campaign.stage": ("signals",),
    "campaign.compare": ("signals",),
    "campaign.transition": ("signals",),
    "campaign.report": ("signals", "lead"),
}
STAMPED = (
    "campaign.open",
    "campaign.preregister",
    "campaign.stage",
    "campaign.compare",
    "campaign.transition",
    "experiment.start",
    "algorithm.trial",
    "threads.scale",
    "python",
)
LOCKED_UNTIL_VIEWS = ("view.submit", "view.status", "view.calibration")
LOCKED_UNTIL_STRATEGIES = ("strategy.simulate", "strategy.submit")
NOT_ON_MCP = ("budget.set", "miners.start", "miners.stop", "playbook.propose", "supervisor.suggest", "python", "webfetch")
OWNER_CAP = "the owner cap is a person's to change: run `forager settings set budget.owner_cap_usd <amount>`"
STOP_IS_A_PERSONS = "only a person at the terminal stops a research campaign: run `forager campaign stop`"


def tools_list(caller=None):
    locked = set()
    if not locks.views_open():
        locked.update(LOCKED_UNTIL_VIEWS)
    if not locks.strategies_open():
        locked.update(LOCKED_UNTIL_STRATEGIES)
    return [{**entry, "locked": True} if entry["name"] in locked else entry for entry in catalogue.tools_list() if _open(entry["name"], caller)]


def admit(tool, args, caller):
    if caller is None:
        return
    if not _open(tool, caller):
        raise bad_input(_closed(tool, caller))
    if tool == "budget.set" and args.get("agent") == "owner":
        raise needs_action(OWNER_CAP)
    if tool == "campaign.transition" and args.get("to") == "stopped":
        raise needs_action(STOP_IS_A_PERSONS)
    if tool == "experiment.start" and caller == "mcp":
        arm_b = args.get("b")
        if not isinstance(arm_b, dict) or set(arm_b) not in ({"settings"}, {"algorithm"}):
            raise bad_input("experiment.start over MCP takes only settings and algorithm arms")
    if tool == "experiment.decide" and caller == "mcp":
        from forager_skills import experiment_tools

        target_id = args.get("id")
        match = next((row for row in experiment_tools.records() if row.get("id") == target_id), None)
        if match is None or match.get("started_by") != "mcp":
            raise bad_input("experiment.decide over MCP decides only experiments started over MCP")
    if tool == "playbook.propose" and args.get("owner_miner") not in (None, caller):
        raise bad_input(f"playbook.propose: the {caller} agent proposes changes to its own playbook only")


def _open(tool, caller):
    if caller is None:
        return True
    if caller == "mcp":
        return tool not in NOT_ON_MCP
    return caller in ONLY.get(tool, AGENTS)


def _closed(tool, caller):
    if caller == "mcp":
        return f"{tool} is not served over MCP"
    return f"{tool} is not one of the {caller} agent's tools"


def defaults(tool, args, caller):
    if tool == "experiment.status" and caller in ("signals", "views") and args.get("id") is None and args.get("miner") is None:
        return {**args, "miner": caller}
    return args
