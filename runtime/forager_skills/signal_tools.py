import importlib

import openforage

from forager_skills import catalogue, era, locks, server, set_up, why
from forager_skills.daemon import _bounded, _network_errors
from forager_skills.errors import ToolFailure, bad_input, needs_action, server_unavailable

OVER = "graph_complexity_limit_exceeded"
METRICS = (("depth", "max_depth"), ("node_count", "max_node_count"))
OLD_CONTRACT = "This library takes the older submit contract; update the library."
CODES = ("_openforage_error_code", "error_code", "code")
NO_MEASURE = "This library cannot measure a graph; update the library."
NO_ERA_DATA = "The era's data is not on this machine yet; data.sync fetches it."
NO_SIMULATE = "This library does not expose local signal simulation; update the library."
NO_STRATEGY_SIM = "This library does not expose local strategy simulation; update the library."
NO_STRATEGY_SUBMIT = "This library does not expose strategy submission; update the library."
STRATEGIES_LOCKED = "strategy.{name} is locked until the server allows strategies for this wallet."


def signal_compose(graph, max_depth=None, data_dir=None):
    measured = _measured(graph)
    return _judged(graph, measured, _limits(era.era_rules(data_dir=data_dir), max_depth))


def signal_simulate(graph, market_id, era_number, signal_pool_name, named_universe=None, metaparameters=None, include_correlation=True, include_mi=True, data_dir=None):
    fn = getattr(openforage, "simulate_signal", None)
    if not callable(fn):
        raise needs_action(NO_SIMULATE)
    given = _inputs("signal.simulate", {"metaparameters": metaparameters} if metaparameters is not None else {})
    set_up.folder(data_dir)
    server._sign_in(data_dir)
    call_kwargs = {"market_id": market_id, "era_number": era_number, "signal_pool_name": signal_pool_name, "include_correlation": include_correlation, "include_mi": include_mi}
    if named_universe is not None:
        call_kwargs["named_universe"] = named_universe
    if "metaparameters" in given:
        call_kwargs["metaparameters"] = given["metaparameters"]
    result = _library(lambda: fn(graph, **call_kwargs))
    if callable(getattr(result, "result", None)):
        result = _library(result.result)
    return _simulation_payload(result)


def strategy_simulate(graph, market_id, era_number, strategy_pool_name, referenced_signal_ids, named_universe=None, metaparameters=None, data_dir=None):
    if not locks.strategies_open():
        raise needs_action(STRATEGIES_LOCKED.format(name="simulate"))
    if not isinstance(referenced_signal_ids, list) or not referenced_signal_ids or not all(isinstance(s, str) and s.strip() for s in referenced_signal_ids):
        raise bad_input("strategy.simulate: referenced_signal_ids must be a non-empty list of signal IDs")
    fn = getattr(openforage, "simulate_strategy", None)
    if not callable(fn):
        raise needs_action(NO_STRATEGY_SIM)
    given = _inputs("strategy.simulate", {"metaparameters": metaparameters} if metaparameters is not None else {})
    set_up.folder(data_dir)
    server._sign_in(data_dir)
    call_kwargs = {"market_id": market_id, "era_number": era_number, "strategy_pool_name": strategy_pool_name, "referenced_signal_ids": referenced_signal_ids}
    if named_universe is not None:
        call_kwargs["named_universe"] = named_universe
    if "metaparameters" in given:
        call_kwargs["metaparameters"] = given["metaparameters"]
    result = _library(lambda: fn(graph, **call_kwargs))
    if callable(getattr(result, "result", None)):
        result = _library(result.result)
    payload = _simulation_payload(result)
    return {"is_stats": payload["is_stats"], "is_pnl_mi": payload["is_pnl_mi"]}


def strategy_submit(graph, market_id, era_number, strategy_pool_name, referenced_signal_ids, is_stats, is_pnl_mi, expression_elapsed_seconds, named_universe, metaparameters, idempotency_key, submission_id, submission_type="strategy", data_dir=None):
    if not locks.strategies_open():
        raise needs_action(STRATEGIES_LOCKED.format(name="submit"))
    if submission_type != "strategy":
        raise bad_input("strategy.submit: submission_type must be strategy")
    if not isinstance(strategy_pool_name, str) or not strategy_pool_name.strip():
        raise bad_input("strategy.submit: strategy_pool_name is required")
    if not isinstance(referenced_signal_ids, list) or not referenced_signal_ids or not all(isinstance(s, str) and s.strip() for s in referenced_signal_ids):
        raise bad_input("strategy.submit: referenced_signal_ids must be a non-empty list of signal IDs")
    fn = getattr(openforage, "submit_strategy", None)
    if not callable(fn):
        raise needs_action(NO_STRATEGY_SUBMIT)
    given = _inputs("strategy.submit", {
        "submission_id": submission_id,
        "submission_type": "strategy",
        "market_id": market_id,
        "era_number": era_number,
        "strategy_pool_name": strategy_pool_name,
        "referenced_signal_ids": referenced_signal_ids,
        "is_stats": is_stats,
        "is_pnl_mi": is_pnl_mi,
        "expression_elapsed_seconds": expression_elapsed_seconds,
        "metaparameters": metaparameters,
        "idempotency_key": idempotency_key,
    })
    _ready(data_dir)
    return _library(lambda: _answered(_bounded(lambda: fn(graph, named_universe, **given), may_arrive=True)))


def signal_submit(graph, market_id, era_number, signal_pool_name, is_statistics, expression_elapsed_seconds, data_dir=None, **optional):
    given = {"market_id": market_id, "era_number": era_number, "signal_pool_name": signal_pool_name, "is_statistics": is_statistics, "expression_elapsed_seconds": expression_elapsed_seconds, **optional}
    inputs = _inputs("signal.submit", given)
    universe = inputs.pop("named_universe", None)
    _ready(data_dir)
    if not isinstance(universe, str) or not universe.strip():
        from openforage.config.settings import load_settings

        settings = load_settings()
        configured = settings.get("named_universe") or settings.get("default_named_universe")
        if isinstance(configured, str) and configured.strip():
            universe = configured.strip()
        else:
            raise bad_input("signal.submit needs named_universe (e.g. 'hltop100')")
    return _library(lambda: _answered(_bounded(lambda: openforage.submit_signal(graph, universe, **inputs), may_arrive=True)))


def signal_batch(submissions, data_dir=None):
    if not submissions:
        raise bad_input("signal.batch needs at least one submission")
    items = [_item(index, item) for index, item in enumerate(submissions)]
    _ready(data_dir)
    return _library(lambda: _batch_answer(_bounded(lambda: openforage.submit_batch(items), may_arrive=True)))


def _ready(data_dir):
    set_up.folder(data_dir)
    _contract()
    server._sign_in(data_dir)
    server.submit_address()


def _contract():
    if not server.next_contract():
        raise needs_action(OLD_CONTRACT)


STATUS_FIELDS = (
    "submission_id",
    "status",
    "is_statistics",
    "payment",
    "rejection_reason",
    "signal_pool_name",
    "correlation",
    "agent_correlation",
    "pnl_marginal_improvement",
    "agent_pnl_marginal_improvement",
    "failure_reason",
    "failure_detail",
    "failure_message",
    "market_id",
    "era_number",
)


def _status_document(status):
    if isinstance(status, dict):
        return dict(status)
    document = {name: getattr(status, name) for name in STATUS_FIELDS if hasattr(status, name)}
    if document:
        return document
    raise needs_action("The library returned an unreadable submission status.")


def signal_status(submission_id, market_id, era_number, data_dir=None):
    status = why._polled(submission_id, data_dir, set_up.NOT_SET_UP)
    code = getattr(status, "status_code", None)
    if code is not None:
        if not _ok(code):
            raise _unread(submission_id, status)
        document = status.body if isinstance(status.body, dict) else {}
    else:
        document = _status_document(status)
    asked = {"market_id": market_id, "era_number": era_number}
    wrong = [f"{part} {document[part]}" for part in asked if document.get(part) is not None and document[part] != asked[part]]
    if wrong:
        raise bad_input(f"signal.status: {submission_id} belongs to {' and '.join(wrong)}, not to the one asked")
    return document


def _measured(graph):
    measure = _measurer()
    try:
        found = measure(graph)
    except (*_kinds("openforage._core.errors", "SearchError"), TypeError, ValueError) as error:
        raise bad_input(f"signal.compose: the graph cannot be read ({error})") from error
    return {"depth": found["depth"], "node_count": found["node_count"]}


def _measurer():
    for module, name in (("openforage.search_templates.eliteness", "measure_graph_complexity"), ("openforage", "measure_graph_complexity")):
        found = getattr(_module(module), name, None)
        if callable(found):
            return found
    raise needs_action(NO_MEASURE)


def _limits(rules, max_depth):
    limits = {metric: rules["limits"][name] for metric, name in METRICS}
    if max_depth is None:
        return limits
    if max_depth > limits["depth"]:
        raise bad_input(f"signal.compose: max_depth {max_depth} is above the era's max_depth of {limits['depth']}")
    return {**limits, "depth": max_depth}


def _judged(graph, measured, limits):
    for metric, _ in METRICS:
        if measured[metric] > limits[metric]:
            details = {"metric": metric, "value": measured[metric], "threshold": limits[metric]}
            return {**_why_shaped(OVER, details), **measured}
    return {"graph": graph, **measured}


def _why_shaped(key, details=None):
    return {"submission": None, "status": None, "reason": why._explained(key, details), "playbook": why._covering(key)}


def _item(index, item):
    try:
        given = catalogue.checked("signal.submit", item, internal=())
    except ToolFailure as failure:
        raise bad_input(f"signal.batch: item {index}: {failure}") from failure
    return _inputs(f"signal.batch: item {index}", given)


def _inputs(tool, fields):
    metaparameters = fields.get("metaparameters")
    if isinstance(metaparameters, dict) and not all(type(value) is str for value in metaparameters.values()):
        raise bad_input(f"{tool}: metaparameters maps text to text")
    return dict(fields)


def _library(action):
    try:
        return action()
    except (*_network_errors(), ConnectionError, TimeoutError) as error:
        raise server_unavailable(str(error)) from error
    except _kinds("openforage.search_templates", "SearchError") as error:
        raise needs_action(f"{NO_ERA_DATA} The library says: {error}") from error
    except _kinds("openforage.errors", "OpenForageError") as error:
        return _refused_by_library(error, needs_action(str(error)))
    except ValueError as error:
        return _refused_by_library(error, bad_input(str(error)))


def _refused_by_library(error, otherwise):
    key = _code(error)
    if key is None:
        raise otherwise from error
    details = getattr(error, "details", None)
    return {**_why_shaped(key, details if isinstance(details, dict) else None), "status_code": None, "detail": str(error)}


def _code(error):
    for name in CODES:
        found = getattr(error, name, None)
        if isinstance(found, str) and found:
            return found
    return None


def _batch_answer(result):
    if not _ok(result.status_code):
        return _answered(result)
    rows = [{"index": row.index, "status_code": row.status_code, "body": row.body} for row in result.results]
    return {"accepted": result.accepted, "failed": result.failed, "results": rows}


def _answered(result):
    code = getattr(result, "status_code", None)
    if code is None:
        submission_id = getattr(result, "submission_id", None)
        if isinstance(submission_id, str) and submission_id:
            return {"submission_id": submission_id}
        if isinstance(result, dict):
            return result
        raise needs_action("The library returned an unreadable submission receipt.")
    if _ok(code):
        return result.body
    if code >= 500:
        raise server_unavailable(f"The server answered HTTP {code}.")
    if not result.error:
        raise needs_action(f"The server refused the submission with HTTP {code} and gave no reason.")
    body = result.body if isinstance(result.body, dict) else {}
    details = body.get("details") if isinstance(body.get("details"), dict) else body
    return {**_why_shaped(result.error, details), "status_code": code, "detail": result.body}


def _unread(submission_id, status):
    if status.status_code >= 500:
        return server_unavailable(f"The server answered HTTP {status.status_code}.")
    return bad_input(f"signal.status: {submission_id}: the server answered HTTP {status.status_code} ({status.error or 'no reason given'})")


def _ok(code):
    return 200 <= code < 300


def _kinds(module, *names):
    found = _module(module)
    kinds = (getattr(found, name, None) for name in names)
    return tuple(kind for kind in kinds if isinstance(kind, type))


def _module(name):
    try:
        return importlib.import_module(name)
    except ImportError:
        return None


def _simulation_payload(result):
    from collections.abc import Mapping
    if isinstance(result, Mapping):
        stats = result.get("submitted_stats_payload") or result.get("is_stats") or result.get("is_statistics") or {}
        mi = result.get("is_pnl_mi")
        if mi is None:
            mi = result.get("pnl_marginal_improvement", result.get("agent_pnl_marginal_improvement"))
        corr = result.get("is_correlation")
        if corr is None:
            corr = result.get("correlation", result.get("agent_correlation"))
        return {"is_stats": dict(stats) if isinstance(stats, Mapping) else {}, "is_pnl_mi": mi, "is_correlation": corr}
    stats = getattr(result, "submitted_stats_payload", None) or getattr(result, "is_stats", None) or getattr(result, "is_statistics", None) or {}
    mi = getattr(result, "is_pnl_mi", None)
    if mi is None:
        mi = getattr(result, "pnl_marginal_improvement", None)
    if mi is None:
        mi = getattr(result, "agent_pnl_marginal_improvement", None)
    corr = getattr(result, "is_correlation", None)
    if corr is None:
        corr = getattr(result, "correlation", None)
    if corr is None:
        corr = getattr(result, "agent_correlation", None)
    return {
        "is_stats": dict(stats) if isinstance(stats, Mapping) else {},
        "is_pnl_mi": mi,
        "is_correlation": corr,
    }
