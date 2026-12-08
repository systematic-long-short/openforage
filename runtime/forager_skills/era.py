import openforage

from forager_skills import server
from forager_skills.daemon import _call
from forager_skills.errors import bad_input, needs_action, server_unavailable

ERAS = "/eras"
PARTS = ("market_id", "era_number")
LIMITS = ("max_depth", "max_node_count")
POOLS = "signal_pools"
NO_ERA_RULES = "This library does not serve an era's rules yet. Update the library; forager library status shows what it lacks."


def era_current(data_dir=None):
    return dict(zip(PARTS, _live((None, None), data_dir)))


def era_rules(market_id=None, era_number=None, data_dir=None):
    reader = getattr(openforage, "era_rules", None)
    if reader is None:
        raise needs_action(NO_ERA_RULES)
    live = dict(zip(PARTS, _live((market_id, era_number), data_dir)))
    rules = _call(lambda: reader(**live))
    missing = _lacking(rules)
    if missing:
        raise needs_action(f"This library's era rules lack {', '.join(missing)}. Update the library.")
    return {**rules, **live}


def _lacking(rules):
    found = rules if isinstance(rules, dict) else {}
    limits = found.get("limits") if isinstance(found.get("limits"), dict) else {}
    missing = [f"limits.{name}" for name in LIMITS if name not in limits]
    return missing + ([] if isinstance(found.get(POOLS), list) else [POOLS])


def _live(wanted, data_dir):
    rows = _rows(server.public_read(ERAS, data_dir))
    pairs = sorted(pair for pair in map(_pair, rows) if pair is not None and _named(pair, wanted))
    if pairs:
        return pairs[0]
    if wanted == (None, None):
        raise server_unavailable("The server lists no active era right now.")
    raise bad_input(f"The server lists no active era for {_asked(wanted)}.")


def _rows(document):
    if isinstance(document, dict) and isinstance(document.get("eras_by_market"), dict):
        rows = [row for items in document["eras_by_market"].values() if isinstance(items, list) for row in items]
    else:
        rows = document.get("eras") if isinstance(document, dict) else document
    if not isinstance(rows, list):
        raise server_unavailable("The server's era list is not a list of eras.")
    return [row for row in rows if isinstance(row, dict)]


def _pair(row):
    if row.get("state") != "active" or row.get("is_current_historical") is not True:
        return None
    pair = tuple(row.get(part) for part in PARTS)
    return pair if all(type(value) is int and value > 0 for value in pair) else None


def _named(pair, wanted):
    return all(asked is None or asked == found for asked, found in zip(wanted, pair))


def _asked(wanted):
    return " and ".join(f"{part} {value}" for part, value in zip(PARTS, wanted) if value is not None)
