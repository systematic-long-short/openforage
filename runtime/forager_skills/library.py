import openforage
from openforage import search_templates
from openforage.catalog import function_store

from forager_skills import locks, server, set_up
from forager_skills.daemon import _call
from forager_skills.errors import bad_input, needs_action, server_unavailable

LEADERBOARD = "/api/public/leaderboard"
LIFETIME = "lifetime"
ADVICE = ("focus", "avoid")
NO_HISTORY = "This machine has no search history to read yet; forager start begins one."
NO_CATALOGUE = "This library carries no function catalogue, so there is nothing to list; install a released library."
VIEWS_LOCKED = "The views leaderboard is locked until the server serves views."
VIEWS_NOT_READ = "The server serves views, but this version does not read the views leaderboard yet."


def universe_list(data_dir=None):
    return {"universes": sorted(_history("get_available_named_universes", data_dir, market=False))}


def library_catalog(family=None, limit=None):
    entries = function_store.default_store().list_all()
    if not entries:
        raise needs_action(NO_CATALOGUE)
    families = sorted({entry.family for entry in entries})
    if family is not None and family not in families:
        raise bad_input(f"no function family is named {family}; the families are {', '.join(families)}")
    chosen = [entry for entry in entries if family in (None, entry.family)]
    return {"entries": [_entry(entry) for entry in chosen[:limit]], "total": len(chosen)}


def library_patterns(limit=None, data_dir=None):
    pairs = _field(_history("get_correlation_patterns", data_dir), "pairs")
    patterns = [_pattern(pair) for pair in pairs if _field(pair, "passed_cooccurrences") > 0]
    return {"patterns": patterns[:limit]}


def library_suggestions(limit=None, data_dir=None):
    advised = _advised(_history("get_suggestions", data_dir))
    return {"suggestions": [_suggestion(advice, row) for advice, row in advised][:limit]}


def library_stats(group=None, data_dir=None):
    rows = _field(_history("get_search_stats", data_dir), "rows")
    return {"groups": [_group(row) for row in rows if group is None or group in _names(row)]}


def library_leaderboard(kind, tab=None, ranking=None, data_dir=None):
    if kind == "views":
        raise _views(tab)
    if (tab, ranking) != (None, None):
        raise bad_input("tab and ranking belong to the views leaderboard")
    board = server.public_read(LEADERBOARD, data_dir)
    rows = board.get("entries") if isinstance(board, dict) else None
    if not isinstance(rows, list):
        raise server_unavailable("The server's leaderboard holds no list of entries.")
    return {"kind": kind, "market_id": board.get("market_id"), "era_number": board.get("era_number"), "rows": rows}


def _views(tab):
    if tab is None:
        return bad_input("library.leaderboard needs tab when kind is views")
    return needs_action(VIEWS_NOT_READ if locks.views_open() else VIEWS_LOCKED)


def _history(name, data_dir, market=True):
    set_up.folder(data_dir)
    if market and set_up.chosen() is None:
        raise needs_action(NO_HISTORY)
    answer = _call(lambda: _searched(name))
    if isinstance(answer, dict) and answer.get("status") == "unavailable":
        raise needs_action(f"{NO_HISTORY} The library says: {answer.get('reason')}")
    return answer


def _searched(name):
    try:
        return getattr(openforage, name)()
    except search_templates.SearchError as error:
        raise needs_action(f"{NO_HISTORY} The library says: {error}") from error


def _field(row, name):
    return row[name] if isinstance(row, dict) else getattr(row, name)


def _entry(entry):
    return {"token": entry.token, "family": entry.family, "subfamily": entry.subfamily}


def _pattern(pair):
    return {"tokens": [_field(pair, "function_a"), _field(pair, "function_b")], "count": _field(pair, "passed_cooccurrences")}


def _advised(answer):
    if isinstance(answer, list):
        return [(ADVICE[0], row) for row in answer]
    return [(advice, row) for advice in ADVICE for row in _field(answer, advice)]


def _suggestion(advice, row):
    rate = _pass_rate(row)
    passed = "" if rate is None else f", {rate:.1%} passed"
    return {"token": ", ".join(_names(row)), "reason": f"{advice}: {_field(row, 'evaluation_count')} evaluations on this machine{passed}"}


def _group(row):
    return {"token": ", ".join(_names(row)), "evaluations": _field(row, "evaluation_count"), "pass_rate": _pass_rate(row)}


def _names(row):
    functions, features = _field(row, "group_key")
    return [*sorted(functions), *sorted(features)]


def _pass_rate(row):
    rates = [_field(window, "yield_rate") for window in _field(row, "windows") if str(_field(window, "window")).lower() == LIFETIME]
    return rates[0] if rates else None
