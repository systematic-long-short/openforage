import math

from forager_skills.errors import bad_input


def _number(value):
    try:
        return type(value) in (int, float) and math.isfinite(value)
    except OverflowError:
        return False


INTERNAL_ARGUMENTS = ("data_dir",)
NO_INPUT = {"type": "object", "properties": {}, "additionalProperties": False}
THREAD_ID = {"type": "string", "description": "The thread's id, as threads.list reports it."}
LIMIT = {"type": "integer", "minimum": 1, "description": "The most rows to return."}
ERA_PART = {"type": "integer", "minimum": 1}
MINER = {"type": "string", "enum": ["signals", "views"]}
AGENT = {"type": "string", "enum": ["lead", "signals", "views", "owner"]}
MINERS = {
    "type": "array",
    "items": {"type": "string", "enum": ["signals", "views"]},
    "uniqueItems": True,
    "description": "The miners to name. Leave it out for both.",
}
MINERS_INPUT = {"type": "object", "properties": {"miners": MINERS}, "additionalProperties": False}
KINDS = {
    "string": (lambda value: type(value) is str, "text"),
    "integer": (lambda value: type(value) is int, "a whole number"),
    "boolean": (lambda value: type(value) is bool, "true or false"),
    "number": (_number, "a number"),
    "array": (lambda value: type(value) is list, "a list"),
    "object": (lambda value: type(value) is dict, "an object"),
}


def _item_fits(rule, item):
    if "type" in rule and not KINDS[rule["type"]][0](item):
        return False
    return "enum" not in rule or item in rule["enum"]


def _items_named(rule):
    if "enum" in rule:
        return ", ".join(rule["enum"])
    return KINDS[rule["type"]][1]


CHECKS = (
    ("type", lambda rule, value: KINDS[rule["type"]][0](value), lambda rule: f"must be {KINDS[rule['type']][1]}"),
    ("enum", lambda rule, value: value in rule["enum"], lambda rule: f"must be one of {', '.join(rule['enum'])}"),
    ("minimum", lambda rule, value: value >= rule["minimum"], lambda rule: f"must be at least {rule['minimum']}"),
    ("minLength", lambda rule, value: len(value) >= rule["minLength"], lambda rule: "must not be empty" if rule["minLength"] == 1 else f"needs at least {rule['minLength']} characters"),
    ("items", lambda rule, value: all(_item_fits(rule["items"], item) for item in value), lambda rule: f"takes only {_items_named(rule['items'])}"),
    ("uniqueItems", lambda rule, value: len(set(value)) == len(value), lambda rule: "names each one once"),
    ("maxItems", lambda rule, value: len(value) <= rule["maxItems"], lambda rule: f"takes at most {rule['maxItems']}"),
)
GRAPH = {"type": "object", "description": "A candidate signal's expression graph (SignalJson)."}
VIEW_OBJECT = {"type": "object", "description": "A view: its thesis, its instruments each with a magnitude in [-1, 1], a confidence in [0, 1], a duration in minutes, and optionally view_name, submitter_name, view_tags and view_type."}
BATCH_LIMIT = 100
SUBMISSION_FIELDS = {
    "graph": GRAPH,
    "named_universe": {"type": "string", "description": "The named universe; the library's configured one when left out."},
    "market_id": ERA_PART,
    "era_number": ERA_PART,
    "signal_pool_name": {"type": "string", "minLength": 1, "description": "The era's signal pool to send it to."},
    "is_statistics": {"type": "object", "description": "The in-sample statistics, as the library takes them."},
    "expression_elapsed_seconds": {"type": "number", "minimum": 0},
    "metaparameters": {"type": "object", "description": "Text to text."},
    "search_state": {"type": "object", "description": "The search state the library may carry with a submission."},
    "client_manifest_market_id": ERA_PART,
    "client_manifest_era_number": ERA_PART,
    "client_manifest_release_snapshot_hash": {"type": "string", "description": "The release snapshot identity; the library's own when left out."},
}
SUBMISSION_OPTIONAL = ("named_universe", "metaparameters", "search_state", "client_manifest_market_id", "client_manifest_era_number", "client_manifest_release_snapshot_hash")
SUBMISSION = {
    "type": "object",
    "properties": SUBMISSION_FIELDS,
    "required": [name for name in SUBMISSION_FIELDS if name not in SUBMISSION_OPTIONAL],
    "additionalProperties": False,
}
MADE_BY_LIBRARY = {
    "submission_id": "the library makes it",
    "submission_type": "the library makes it",
    "idempotency_key": "the library makes it from the signal's content",
    "referenced_signal_ids": "the library makes it",
    "strategy_pool_name": "the library makes it",
    "threshold_checks": "the era's thresholds are the library's",
    "thresholds": "the era's thresholds are the library's",
    "is_stats": "it is named is_statistics now",
    "is_pnl_mi": "the library no longer takes it",
}
RETIRED = {"signal.submit": MADE_BY_LIBRARY}

ENTRIES = {
    "status": {
        "effect": "read",
        "description": "Report the agent's health in one call: whether it is running, the wallet address, the market-data download, the miners, the budget, the playbook versions and any warnings.",
        "input": NO_INPUT,
    },
    "era.current": {
        "effect": "read",
        "description": "Report the live era as the server lists it: its market_id and era_number.",
        "input": NO_INPUT,
    },
    "era.rules": {
        "effect": "read",
        "description": "Report an era's own numeric gates and size limits, so a miner can check its work before it submits. With no input it reports the live era.",
        "input": {"type": "object", "properties": {"market_id": ERA_PART, "era_number": ERA_PART}, "additionalProperties": False},
    },
    "universe.list": {
        "effect": "read",
        "description": "List the named universes that this machine's search history holds results for.",
        "input": NO_INPUT,
    },
    "library.catalog": {
        "effect": "read",
        "description": "List the function catalogue as tokens: each entry's token, family and subfamily, and the total. A token never shows a function's real name. Features are not listed yet.",
        "input": {
            "type": "object",
            "properties": {"family": {"type": "string", "description": "Keep one function family, such as collection."}, "limit": LIMIT},
            "additionalProperties": False,
        },
    },
    "library.patterns": {
        "effect": "read",
        "description": "Pairs of function tokens that appear together in passing graphs in this machine's search history, most frequent first, with how many passing graphs hold each pair. The library reports its top 20.",
        "input": {"type": "object", "properties": {"limit": LIMIT}, "additionalProperties": False},
    },
    "library.suggestions": {
        "effect": "read",
        "description": "Function groups the library suggests from this machine's search history: where to focus next and, when the library says so, what to avoid, each with the numbers behind it.",
        "input": {"type": "object", "properties": {"limit": LIMIT}, "additionalProperties": False},
    },
    "library.stats": {
        "effect": "read",
        "description": "Search statistics per function group from this machine's search history: evaluations and the share that passed. A group appears once it has 100 lifetime evaluations.",
        "input": {
            "type": "object",
            "properties": {"group": {"type": "string", "description": "Keep the groups that hold this name."}},
            "additionalProperties": False,
        },
    },
    "library.leaderboard": {
        "effect": "read",
        "description": "The public leaderboard. The signals kind returns the ranked rows the server publishes. The views kind is locked until the server serves views.",
        "input": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["signals", "views"]},
                "tab": {"type": "string", "enum": ["contributors", "expired"]},
                "ranking": {"type": "string", "enum": ["recent", "lifetime"]},
            },
            "required": ["kind"],
            "additionalProperties": False,
        },
    },
    "settings.read": {
        "effect": "read",
        "description": "Read what the first run and the settings set: miners, budgets, hardware, providers and updates.",
        "input": NO_INPUT,
    },
    "threads.list": {
        "effect": "read",
        "description": "List running and recent search threads.",
        "input": NO_INPUT,
    },
    "threads.start": {
        "effect": "local",
        "description": "Start the CPU search workers with a search algorithm.",
        "input": {
            "type": "object",
            "properties": {
                "template": {"type": "string", "enum": ["genetic", "random_weighted"]},
                "threads": {"type": "integer", "minimum": 1, "description": "How many search threads to run. During the closed beta a search runs one thread."},
                "hypothesis": {"type": "string"},
            },
            "additionalProperties": False,
        },
    },
    "threads.stop": {
        "effect": "local",
        "description": "Stop one or all running search threads.",
        "input": {"type": "object", "properties": {"id": THREAD_ID}, "additionalProperties": False},
    },
    "threads.pause": {
        "effect": "local",
        "description": "Pause one search thread.",
        "input": {"type": "object", "properties": {"id": THREAD_ID}, "required": ["id"], "additionalProperties": False},
    },
    "threads.resume": {
        "effect": "local",
        "description": "Resume a paused search thread.",
        "input": {"type": "object", "properties": {"id": THREAD_ID}, "required": ["id"], "additionalProperties": False},
    },
    "earnings.summary": {
        "effect": "read",
        "description": "USDC owed now from the central ledger, through the library; state is available, empty or unavailable, never a silent zero.",
        "input": {"type": "object", "properties": {"refresh": {"type": "boolean"}}, "additionalProperties": False},
    },
    "earnings.records": {
        "effect": "read",
        "description": "The itemized earnings ledger, newest first, through the library.",
        "input": {"type": "object", "properties": {"limit": {"type": "integer", "minimum": 1}}, "additionalProperties": False},
    },
    "why": {
        "effect": "read",
        "description": "Explain one submission, or one raw reason code, in the library's own words (describe_reason), with what to change.",
        "input": {
            "type": "object",
            "properties": {"submission_id": {"type": "string", "minLength": 4}, "reason_code": {"type": "string"}},
            "additionalProperties": False,
        },
    },
    "rules.read": {
        "effect": "read",
        "description": "Report the person's own AGENTS.md, rules and skills: each file, the agents it applies to, its state, any line shown as ignored with the tool rule it meets, and the suggestions waiting for the person. Only the person edits these files.",
        "input": NO_INPUT,
    },
    "wallet.show": {
        "effect": "read",
        "description": "Show this agent's public wallet address. The private key is never shown.",
        "input": NO_INPUT,
    },
    "playbook.read": {
        "effect": "read",
        "description": "Read one miner's playbook, as it is now or at a past version.",
        "input": {
            "type": "object",
            "properties": {
                "miner": {"type": "string", "enum": ["signals", "views"]},
                "kind": {"type": "string", "enum": ["prompt", "memory", "skill", "code"]},
                "version": {"type": "integer", "minimum": 1},
            },
            "required": ["miner"],
            "additionalProperties": False,
        },
    },
    "budget.get": {
        "effect": "read",
        "description": "Today's model spend and daily cap for one agent, for the owner, or for all of them.",
        "input": {"type": "object", "properties": {"agent": AGENT}, "additionalProperties": False},
    },
    "budget.set": {
        "effect": "local",
        "description": "Set one agent's daily model cap. The agents' caps together stay inside the owner cap, which only a person raises.",
        "input": {
            "type": "object",
            "properties": {
                "agent": AGENT,
                "cap_usd": {"type": "number", "minimum": 0, "description": "US dollars a day."},
            },
            "required": ["agent", "cap_usd"],
            "additionalProperties": False,
        },
    },
    "miners.status": {
        "effect": "read",
        "description": "Each miner's state: starting, running, locked or off, with the reason when it is off.",
        "input": MINERS_INPUT,
    },
    "miners.start": {
        "effect": "local",
        "description": "Start the named miners again after a stop.",
        "input": MINERS_INPUT,
    },
    "miners.stop": {
        "effect": "local",
        "description": "Stop the named miners. They stay stopped until they are started again.",
        "input": MINERS_INPUT,
    },
    "supervisor.status": {
        "effect": "read",
        "description": "What the supervisor holds: the sandbox, the versions, today's spend, and the parts this build does not keep.",
        "input": NO_INPUT,
    },
    "earnings.payouts": {
        "effect": "read",
        "description": "The USDC and FORAGE paid to this wallet on chain, newest first.",
        "input": {"type": "object", "properties": {"limit": LIMIT}, "additionalProperties": False},
    },
    "rewards.forage": {
        "effect": "read",
        "description": "The server's estimate of this wallet's FORAGE for the open round. The bonus is discretionary, not guaranteed.",
        "input": NO_INPUT,
    },
    "signal.compose": {
        "effect": "local",
        "description": "Measure a candidate signal's graph against the live era's size limits before it is evaluated. Within them it returns the graph with its depth and node count; over them, the reason in the library's own words.",
        "input": {
            "type": "object",
            "properties": {"graph": GRAPH, "max_depth": {"type": "integer", "minimum": 0, "description": "A lower depth limit; never above the era's."}},
            "required": ["graph"],
            "additionalProperties": False,
        },
    },
    "signal.submit": {
        "effect": "server",
        "description": "Submit one signal through the library: the signal and its universe, its market, era and signal pool, its in-sample statistics and how long it took. The library makes the submission's id and key. The server's answer comes back as it is; a refusal comes back as its reason in the library's own words.",
        "input": SUBMISSION,
    },
    "signal.batch": {
        "effect": "server",
        "description": "Submit up to 100 signals in one call, each shaped like signal.submit's input. Every item is checked first; if one fails, nothing is sent. Strategies are not built yet.",
        "input": {
            "type": "object",
            "properties": {"submissions": {"type": "array", "items": {"type": "object"}, "maxItems": BATCH_LIMIT, "description": "Up to 100 signals, one library chunk, each shaped like signal.submit's input."}},
            "required": ["submissions"],
            "additionalProperties": False,
        },
    },
    "signal.status": {
        "effect": "read",
        "description": "Read one submission's status document from the server: its state, the in-sample metrics it reported beside the server's own, and any reason.",
        "input": {
            "type": "object",
            "properties": {"submission_id": {"type": "string"}, "market_id": ERA_PART, "era_number": ERA_PART},
            "required": ["submission_id", "market_id", "era_number"],
            "additionalProperties": False,
        },
    },
    "data.sync": {
        "effect": "local",
        "description": "Start or continue the download of the live era's data on this machine, in the background, and report its progress at once.",
        "input": NO_INPUT,
    },    "playbook.propose": {
        "effect": "local",
        "description": "Queue one evidence-backed change to its miner's playbook: a create, update or delete. It reaches the playbook only by winning an experiment.",
        "input": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["prompt", "memory", "skill", "code"]},
                "owner_miner": {"type": "string", "enum": ["signals", "views"]},
                "operation": {"type": "string", "enum": ["create", "update", "delete"]},
                "target_id": {"type": "string", "description": "The entry to update or delete."},
                "content": {"type": "string", "description": "The new entry; for code, a patch against the agent's own code."},
                "review": {"type": "string", "enum": ["person"], "description": "For a change no test can judge."},
                "evidence": {"type": "array", "items": {"type": "object"}, "description": "Each item {submission_id, reason_code, count}."},
                "expected": {"type": "number", "description": "The expected change in the objective; it orders the queue."},
                "new_evidence": {"type": "string", "description": "What is new since this change lost a test in this era."},
            },
            "required": ["kind", "owner_miner", "operation", "evidence", "expected"],
            "additionalProperties": False,
        },
    },
    "experiment.list": {
        "effect": "read",
        "description": "List each miner's experiments, newest first, with its queue of proposals, best first. An effect is a change in a score, never pay.",
        "input": {"type": "object", "properties": {"miner": MINER, "state": {"type": "string", "enum": ["smoke", "running", "kept", "reverted", "stopped", "ended_by_era"]}, "limit": LIMIT}, "additionalProperties": False},
    },
    "experiment.status": {
        "effect": "read",
        "description": "Report one experiment: its plan, its progress, its result so far, its guards and its long run. With no id, the live one.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}, "miner": MINER}, "additionalProperties": False},
    },
    "experiment.evaluate": {
        "effect": "local",
        "description": "Evaluate paired arm A and arm B signal graphs through openforage.simulate_signal on synced era data and append measured (a, b, guards) rows to pairs.jsonl for the supervisor judge.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "arm_a_graphs": {"type": "array", "items": {"type": "object"}, "minItems": 1},
                "arm_b_graphs": {"type": "array", "items": {"type": "object"}, "minItems": 1},
                "market_id": {"type": "integer", "minimum": 1},
                "era_number": {"type": "integer", "minimum": 1},
                "signal_pool_name": {"type": "string", "minLength": 1},
                "named_universe": {"type": "string", "minLength": 1},
            },
            "required": ["id", "arm_a_graphs", "arm_b_graphs"],
            "additionalProperties": False,
        },
    },
    "experiment.decide": {
        "effect": "local",
        "description": "Keep, revert or extend one experiment. The supervisor's judge decides by the keep rule: a keep needs the interval's low end above zero and no guard worse.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string"},
                "decision": {"type": "string", "enum": ["keep", "revert", "extend"]},
                "reason": {"type": "string"},
                "sample": {"type": "object", "description": "For extend: the new target, {\"target\": n}."},
            },
            "required": ["id", "decision", "reason"],
            "additionalProperties": False,
        },
    },
    "algorithm.list": {
        "effect": "read",
        "description": "List the search algorithms, the two templates included, with their state.",
        "input": {"type": "object", "properties": {"state": {"type": "string", "enum": ["draft", "trial", "active", "retired"]}}, "additionalProperties": False},
    },
    "algorithm.inspect": {
        "effect": "read",
        "description": "Report one search algorithm's versions, trials and results.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}, "version": {"type": "integer", "minimum": 1}}, "required": ["id"], "additionalProperties": False},
    },
    "view.submit": {
        "effect": "server",
        "description": "Submit one or a batch of checked views.",
        "input": {"type": "object", "properties": {"views": {"type": "array", "items": {"type": "object"}, "maxItems": 5, "description": "1 to 5 checked views."}}, "required": ["views"], "additionalProperties": False},
    },
    "view.status": {
        "effect": "read",
        "description": "Poll a submitted view's lifecycle, its window and its score once settled.",
        "input": {"type": "object", "properties": {"view_id": {"type": "string"}}, "required": ["view_id"], "additionalProperties": False},
    },
    "view.calibration": {
        "effect": "read",
        "description": "Show this contributor's own calibration: reported confidence against realized outcome, by band, and the historical factor H.",
        "input": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    "view.check": {
        "effect": "local",
        "description": "Check a draft or a view against the view rules before it is ever sent.",
        "input": {"type": "object", "properties": {"view": VIEW_OBJECT, "draft_id": {"type": "string", "description": "A draft made by view.draft."}}, "additionalProperties": False},
    },
    "pipeline.list": {
        "effect": "read",
        "description": "List the data pipelines, models and view pipelines, with their state, last run, checks and check cadence, and the ladder.",
        "input": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["data", "model", "view"]}}, "additionalProperties": False},
    },
    "pipeline.inspect": {
        "effect": "read",
        "description": "Report one pipeline of the views stack: its versions, spec, last runs and checks.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"], "additionalProperties": False},
    },
    "model.inspect": {
        "effect": "read",
        "description": "Report one model's versions, parameters, last fit, last backtest and its rung on the ladder.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"], "additionalProperties": False},
    },
    "view.draft": {
        "effect": "local",
        "description": "Draft one view, locally, before it is checked or sent.",
        "input": {
            "type": "object",
            "properties": {
                "thesis": {"type": "string", "minLength": 1, "description": "The thesis in plain words: not empty after trimming, at most 16,000 characters."},
                "instruments": {"type": "object", "description": "A map of instrument ID to {\"magnitude\": a number in [-1, 1]}. The absolute magnitudes sum to 1; the tool divides them by their sum once when it is within 1e-8 of 1, and refuses otherwise."},
                "confidence": {"type": "number", "minimum": 0, "maximum": 1},
                "duration": {"type": "integer", "minimum": 1, "maximum": 43200, "description": "Whole minutes, never clamped."},
                "view_name": {"type": "string", "maxLength": 120},
                "submitter_name": {"type": "string", "maxLength": 80, "description": "The agent, model or research source that makes the view."},
                "view_tags": {"type": "array", "items": {"type": "string"}, "maxItems": 12, "description": "A set of tags, each 1 to 40 characters."},
                "view_type": {"type": "string", "description": "One code of the server's view type catalogue."},
            },
            "required": ["thesis", "instruments", "confidence", "duration"],
            "additionalProperties": False,
        },
    },
    "pipeline.set": {
        "effect": "local",
        "description": "Set how often the engine checks one pipeline of the views stack, or pause or resume it.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string"},
                "cadence_minutes": {"type": "integer", "minimum": 5, "maximum": 1440},
                "state": {"type": "string", "enum": ["paused", "running"]},
                "reason": {"type": "string", "description": "Needed to pause a pipeline."},
            },
            "required": ["id"],
            "additionalProperties": False,
        },
    },
    "pipeline.retire": {
        "effect": "local",
        "description": "End one pipeline of the views stack; a pipeline that a model still uses is refused. The record stays.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}, "reason": {"type": "string", "minLength": 1}}, "required": ["id", "reason"], "additionalProperties": False},
    },
    "model.retire": {
        "effect": "local",
        "description": "End a model; a view pipeline that uses it pauses. The record stays.",
        "input": {"type": "object", "properties": {"id": {"type": "string"}, "reason": {"type": "string", "minLength": 1}}, "required": ["id", "reason"], "additionalProperties": False},
    },
    "supervisor.suggest": {
        "effect": "local",
        "description": "Suggest a change to something the agent cannot edit: the supervisor, the judge or a built-in rule. It changes nothing; the suggestion waits on the Supervisor screen for the person.",
        "input": {
            "type": "object",
            "properties": {
                "text": {"type": "string", "minLength": 1},
                "evidence": {"type": "array", "items": {"type": "object"}, "description": "The same shape as playbook.propose's evidence: each item holds submission_id, reason_code and count."},
            },
            "required": ["text"],
            "additionalProperties": False,
        },
    },
    "campaign.open": {
        "effect": "local",
        "description": "Open a research campaign on the live era and a config, and take its owner lock: one campaign is open at a time on this machine. The Signals miner or an outside agent over MCP that opens it owns it; one opened from the command line is the Signals miner's. The record is kept in ~/.forager/playbook/campaigns/<id>/.",
        "input": {
            "type": "object",
            "properties": {
                "objective": {"type": "string", "minLength": 1},
                "era": {"type": "object", "description": "market_id and era_number, which the server must list as the active era; the live era when left out."},
                "config": {"type": "object", "description": "The search config the campaign holds to; it is kept with its hash."},
            },
            "required": ["objective"],
            "additionalProperties": False,
        },
    },
    "campaign.status": {
        "effect": "read",
        "description": "A campaign's state, resume target, baseline, preregistration, five pipeline stages, counts, trials and pending server results. A value this version cannot read is null with its reason, never zero.",
        "input": {"type": "object", "properties": {"id": {"type": "string", "description": "The campaign's id, C- and a number; the open campaign when left out."}}, "additionalProperties": False},
    },
    "campaign.preregister": {
        "effect": "local",
        "description": "Record the open campaign's protocol before any result exists; only the campaign's owner records it. Every field is needed, and one may be left out only with its reason in unavailable_reasons. The record is append-only: once a result exists, a change opens a new protocol version from the comparison (campaign rule 2).",
        "input": {
            "type": "object",
            "properties": {
                "hypothesis": {"type": "string", "minLength": 1},
                "primary_metric": {"type": "string", "minLength": 1},
                "secondary_metrics": {"type": "array", "items": {"type": "string"}},
                "direction": {"type": "string", "enum": ["increase", "decrease", "two-sided"]},
                "minimum_effect": {"type": "number", "description": "The smallest effect that would matter, in the primary metric's unit."},
                "comparator": {"type": "string", "minLength": 1, "description": "What the variant is compared with, with its recorded algorithm identity."},
                "seeds": {"type": "array", "items": {"type": "integer"}, "uniqueItems": True},
                "repetitions": {"type": "integer", "minimum": 1, "description": "Paired search runs per arm."},
                "allocations": {"type": "object", "description": "The evaluations for the baseline and the variant, counted apart from pilots."},
                "scope": {"type": "object", "description": "The data, era, config and history the protocol covers."},
                "exclusions": {"type": "array"},
                "looks": {"type": "object", "description": "The look schedule: a fixed horizon, or a sequential method with its assumptions."},
                "stopping": {"type": "string", "minLength": 1, "description": "The decision and stopping rules, with the patience rule that would end the campaign as exhausted."},
                "holdout": {"type": "string", "minLength": 1},
                "unavailable_reasons": {"type": "object", "description": "For each field left out, the reason in words."},
            },
            "additionalProperties": False,
        },
    },
    "campaign.stage": {
        "effect": "local",
        "description": "Record one of the open campaign's five pipeline stages with its artifact; only the campaign's owner records it. A paper stage holds source and claim; a mechanism, statement and falsifier; a hypothesis, statement, comparison and threshold.",
        "input": {
            "type": "object",
            "properties": {
                "stage": {"type": "string", "enum": ["paper", "mechanism", "hypothesis", "algorithm", "comparison"]},
                "artifact": {"type": "object"},
            },
            "required": ["stage", "artifact"],
            "additionalProperties": False,
        },
    },
    "campaign.transition": {
        "effect": "local",
        "description": "Move the open campaign to another state along the 13 transitions of the campaign state machine; its owner moves it, and a person may pause, resume or stop it. A failed guard changes nothing and returns the guard that failed. Only a person stops a campaign: a stop from an agent, over MCP or from inside a wake is refused.",
        "input": {
            "type": "object",
            "properties": {
                "to": {"type": "string", "enum": ["bootstrapping", "baseline", "research", "experiment", "comparison", "paused", "needs-input", "exhausted", "stopped", "completed"]},
                "reason": {"type": "string", "minLength": 1},
            },
            "required": ["to", "reason"],
            "additionalProperties": False,
        },
    },
    "campaign.report": {
        "effect": "local",
        "description": "An ended campaign's report: every trial, the failed and negative ones too, and its pending server results. It is written on the first call in an end state and read after that; a running campaign is never reported as ended.",
        "input": {"type": "object", "properties": {"id": {"type": "string", "description": "The campaign's id, C- and a number; the newest campaign when left out."}}, "additionalProperties": False},
    },
    "campaign.compare": {
        "effect": "local",
        "description": "Compare a baseline and a variant trial inside the open campaign on the same era and config, recording whether the comparison is matched, registered or exploratory, and whether the effect is negative.",
        "input": {
            "type": "object",
            "properties": {
                "baseline": {"type": "string", "minLength": 1, "description": "A trial id or frozen_reference."},
                "variant": {"type": "string", "minLength": 1, "description": "A trial id."},
            },
            "required": ["baseline", "variant"],
            "additionalProperties": False,
        },
    },
    "objective.read": {
        "effect": "read",
        "description": "Report each miner's objective score, history, live experiment effect, out-of-sample checks, funnel and climb. A score is never money.",
        "input": {
            "type": "object",
            "properties": {
                "miner": MINER,
                "days": {"type": "integer", "minimum": 1, "maximum": 90, "description": "History length in days (1 to 90, default 30)."},
            },
            "additionalProperties": False,
        },
    },
    "experiment.start": {
        "effect": "local",
        "description": "Start an experiment testing one change (proposal, settings, algorithm, model+version, pipeline+version or rung) as arm B against the current arm A, or queue it when the miner is at its live cap or touches the same file.",
        "input": {
            "type": "object",
            "properties": {
                "b": {"type": "object", "description": "Arm B: proposal, settings, algorithm, model+version, pipeline+version or rung."},
                "hypothesis": {"type": "string", "minLength": 1},
                "share": {"description": "Arm B share of search time (0.2 to 0.5 for Signals; shadow for Views)."},
                "sample": {"type": "object", "description": "Sample plan; requires reason when it differs from the default."},
                "reason": {"type": "string", "description": "Required when share or sample differs from the default."},
                "campaign": {"type": "string", "description": "Open campaign id when this experiment is a campaign trial."},
                "new_evidence": {"type": "string", "description": "What is new when retrying a change that already lost in this era."},
            },
            "required": ["b", "hypothesis"],
            "additionalProperties": False,
        },
    },
    "algorithm.create": {
        "effect": "local",
        "description": "Fork a template or an active search algorithm into a new draft algorithm after checking its Python source against the era's limits.",
        "input": {
            "type": "object",
            "properties": {
                "from": {"type": "string", "minLength": 1, "description": "A template or an active algorithm id."},
                "source": {"type": "string", "minLength": 1, "description": "Python source against the library's SearchContext."},
                "hypothesis": {"type": "string", "minLength": 1},
                "name": {"type": "string"},
            },
            "required": ["from", "source", "hypothesis"],
            "additionalProperties": False,
        },
    },
    "algorithm.edit": {
        "effect": "local",
        "description": "Add a new version to a registered search algorithm. An active algorithm moves back to trial; templates are refused.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "source": {"type": "string", "minLength": 1},
                "reason": {"type": "string", "minLength": 1},
            },
            "required": ["id", "source", "reason"],
            "additionalProperties": False,
        },
    },
    "algorithm.trial": {
        "effect": "local",
        "description": "Start a paired-block experiment testing a draft or trial search algorithm against the best active algorithm.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "share": {"type": "number", "minimum": 0.2, "maximum": 0.5},
                "sample": {"type": "object"},
                "reason": {"type": "string"},
            },
            "required": ["id"],
            "additionalProperties": False,
        },
    },
    "algorithm.retire": {
        "effect": "local",
        "description": "Retire a registered search algorithm and move its threads to the best active one. Templates and the last active algorithm are refused.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "reason": {"type": "string", "minLength": 1},
            },
            "required": ["id", "reason"],
            "additionalProperties": False,
        },
    },
    "threads.scale": {
        "effect": "local",
        "description": "Change the number of search threads or propose new search settings. A settings change opens an experiment unless direct is true (person or MCP only).",
        "input": {
            "type": "object",
            "properties": {
                "threads": {"type": "integer", "minimum": 1},
                "settings": {"type": "object", "description": "Any of template, mutation, family_weights, max_depth (within the era limit) and seed."},
                "hypothesis": {"type": "string"},
                "direct": {"type": "boolean", "description": "Apply settings immediately as untested; a person or MCP only."},
            },
            "additionalProperties": False,
        },
    },
    "threads.inspect": {
        "effect": "read",
        "description": "Report one search thread's template, settings, era, local-check funnel, sent and accepted counts, last error and experiment records.",
        "input": {"type": "object", "properties": {"id": THREAD_ID}, "required": ["id"], "additionalProperties": False},
    },
    "python": {
        "effect": "local",
        "description": "Run one Python cell inside this agent's persistent kernel with verdicts() and llm() loaded. Never executes a generated candidate and never served over MCP.",
        "input": {
            "type": "object",
            "properties": {"code": {"type": "string", "minLength": 1}},
            "required": ["code"],
            "additionalProperties": False,
        },
    },
    "signal.simulate": {
        "effect": "local",
        "description": "Run a local backtest of a composed signal on synced era data without contacting the server. Output carries obfuscated tokens only.",
        "input": {
            "type": "object",
            "properties": {
                "graph": {"type": "object"},
                "named_universe": {"type": "string"},
                "market_id": {"type": "integer", "minimum": 1},
                "era_number": {"type": "integer", "minimum": 1},
                "signal_pool_name": {"type": "string", "minLength": 1},
                "metaparameters": {"type": "object"},
                "include_correlation": {"type": "boolean"},
                "include_mi": {"type": "boolean"},
            },
            "required": ["graph", "market_id", "era_number", "signal_pool_name"],
            "additionalProperties": False,
        },
    },
    "strategy.simulate": {
        "effect": "local",
        "description": "Run a local backtest of a strategy built from accepted signal IDs; locked until the server allows strategies for this wallet.",
        "input": {
            "type": "object",
            "properties": {
                "graph": {"type": "object"},
                "named_universe": {"type": "string"},
                "market_id": {"type": "integer", "minimum": 1},
                "era_number": {"type": "integer", "minimum": 1},
                "strategy_pool_name": {"type": "string", "minLength": 1},
                "referenced_signal_ids": {"type": "array", "items": {"type": "string"}},
                "metaparameters": {"type": "object"},
            },
            "required": ["graph", "market_id", "era_number", "strategy_pool_name", "referenced_signal_ids"],
            "additionalProperties": False,
        },
    },
    "strategy.submit": {
        "effect": "server",
        "description": "Submit a strategy referencing existing accepted signal IDs; locked until the server allows strategies for this wallet.",
        "input": {
            "type": "object",
            "properties": {
                "submission_id": {"type": "string", "minLength": 1},
                "submission_type": {"type": "string", "enum": ["strategy"]},
                "graph": {"type": "object"},
                "market_id": {"type": "integer", "minimum": 1},
                "era_number": {"type": "integer", "minimum": 1},
                "named_universe": {"type": "string", "minLength": 1},
                "strategy_pool_name": {"type": "string", "minLength": 1},
                "referenced_signal_ids": {"type": "array", "items": {"type": "string"}},
                "is_stats": {"type": "object"},
                "is_pnl_mi": {"type": "number"},
                "expression_elapsed_seconds": {"type": "number", "minimum": 0},
                "metaparameters": {"type": "object"},
                "idempotency_key": {"type": "string", "minLength": 1},
            },
            "required": [
                "submission_id",
                "submission_type",
                "graph",
                "market_id",
                "era_number",
                "named_universe",
                "strategy_pool_name",
                "referenced_signal_ids",
                "is_stats",
                "is_pnl_mi",
                "expression_elapsed_seconds",
                "metaparameters",
                "idempotency_key",
            ],
            "additionalProperties": False,
        },
    },
    "market.prices": {
        "effect": "read",
        "description": "Read historical mark prices for an instrument from the local views market store, filtered by optional start and end timestamps.",
        "input": {
            "type": "object",
            "properties": {
                "instrument_id": {"type": "string", "minLength": 1},
                "from": {"type": "string"},
                "to": {"type": "string"},
            },
            "required": ["instrument_id"],
            "additionalProperties": False,
        },
    },
    "market.funding": {
        "effect": "read",
        "description": "Read perpetual funding-rate history for an instrument from the local views market store, filtered by optional start and end timestamps.",
        "input": {
            "type": "object",
            "properties": {
                "instrument_id": {"type": "string", "minLength": 1},
                "from": {"type": "string"},
                "to": {"type": "string"},
            },
            "required": ["instrument_id"],
            "additionalProperties": False,
        },
    },
    "webfetch": {
        "effect": "read",
        "description": "Read one public web page as plain text for Views research and data pipelines. Never served over MCP.",
        "input": {
            "type": "object",
            "properties": {"url": {"type": "string", "minLength": 1}},
            "required": ["url"],
            "additionalProperties": False,
        },
    },
    "pipeline.create": {
        "effect": "local",
        "description": "Create a data or view pipeline in the local views stack with its initial Python source and spec.",
        "input": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["data", "view"]},
                "spec": {"type": "object"},
                "source": {"type": "string", "minLength": 1},
            },
            "required": ["kind", "spec", "source"],
            "additionalProperties": False,
        },
    },
    "pipeline.edit": {
        "effect": "local",
        "description": "Record a new version of a data or view pipeline in the local views stack with updated spec, Python source and reason.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "spec": {"type": "object"},
                "source": {"type": "string", "minLength": 1},
                "reason": {"type": "string", "minLength": 1},
            },
            "required": ["id", "spec", "source", "reason"],
            "additionalProperties": False,
        },
    },
    "pipeline.run": {
        "effect": "local",
        "description": "Run one data or view pipeline now in its own working directory, recording its output rows or drafts and checks.",
        "input": {
            "type": "object",
            "properties": {"id": {"type": "string", "minLength": 1}},
            "required": ["id"],
            "additionalProperties": False,
        },
    },
    "model.create": {
        "effect": "local",
        "description": "Create a pairs or custom model over one or more active data pipelines in the local views stack.",
        "input": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["pairs", "custom"]},
                "data": {"type": "array", "items": {"type": "string"}},
                "params": {"type": "object"},
                "source": {"type": "string"},
            },
            "required": ["kind", "data"],
            "additionalProperties": False,
        },
    },
    "model.fit": {
        "effect": "local",
        "description": "Fit a views model now over its data pipelines and record per-pair hedge ratios, half-lives and current z-scores.",
        "input": {
            "type": "object",
            "properties": {"id": {"type": "string", "minLength": 1}},
            "required": ["id"],
            "additionalProperties": False,
        },
    },
    "model.backtest": {
        "effect": "local",
        "description": "Backtest a views model on held-out history with funding in and execution costs out, reporting shadow view score components without changing live settings.",
        "input": {
            "type": "object",
            "properties": {
                "id": {"type": "string", "minLength": 1},
                "from": {"type": "string"},
                "to": {"type": "string"},
                "pairs": {"type": "array"},
            },
            "required": ["id"],
            "additionalProperties": False,
        },
    },
}


def tools_list():
    return [{"name": name, **entry} for name, entry in sorted(ENTRIES.items())]


def checked(name, args, internal=INTERNAL_ARGUMENTS):
    entry = ENTRIES.get(name)
    if entry is None:
        return args
    rules = entry["input"]["properties"]
    unknown = sorted(set(args) - set(rules) - set(internal))
    if unknown:
        reasons = RETIRED.get(name, {})
        raise bad_input(f"{name} takes no {', '.join(f'{field} ({reasons[field]})' if field in reasons else field for field in unknown)}")
    given = {key: value for key, value in args.items() if value is not None}
    _complete(name, entry["input"], given)
    for key in sorted(set(given) & set(rules)):
        _fits(name, key, rules[key], given[key])
    return given


def _complete(name, schema, given):
    missing = [key for key in schema.get("required", []) if key not in given]
    if missing:
        raise bad_input(f"{name} needs {', '.join(missing)}")


def _fits(name, key, rule, value):
    for part, passes, says in CHECKS:
        if part in rule and not passes(rule, value):
            raise bad_input(f"{name}: {key} {says(rule)}")
