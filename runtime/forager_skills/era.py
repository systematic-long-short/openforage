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


def _local_era_rules(live, rows, data_dir):
    import json
    from pathlib import Path
    from forager_skills import set_up
    folder = set_up.folder(data_dir)
    config_doc = None
    try:
        from openforage.simulation.worker_sync_state import content_directory
        cfg_path = Path(content_directory(folder)) / "era_config.json"
        if cfg_path.is_file():
            config_doc = json.loads(cfg_path.read_text(encoding="utf-8"))
    except Exception:
        config_doc = None
    if config_doc is None:
        candidates = sorted(Path(folder).glob("c/*/era_config.json"))
        if candidates:
            try:
                config_doc = json.loads(candidates[0].read_text(encoding="utf-8"))
            except Exception:
                config_doc = None
    if not isinstance(config_doc, dict):
        return None
    limits = {name: config_doc.get(name) for name in LIMITS if isinstance(config_doc.get(name), int)}
    if len(limits) != len(LIMITS):
        return None
    pools = []
    for row in rows:
        if row.get("market_id") == live["market_id"] and row.get("era_number") == live["era_number"]:
            if isinstance(row.get(POOLS), list):
                pools = row[POOLS]
                break
    return {"limits": limits, POOLS: pools}


def era_rules(market_id=None, era_number=None, data_dir=None):
    rows = _rows(server.public_read(ERAS, data_dir))
    live = dict(zip(PARTS, _live_from_rows(rows, (market_id, era_number))))
    reader = getattr(openforage, "era_rules", None)
    if reader is not None:
        rules = _call(lambda: reader(**live))
    else:
        rules = _local_era_rules(live, rows, data_dir)
        if rules is None:
            raise needs_action(NO_ERA_RULES)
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
    return _live_from_rows(_rows(server.public_read(ERAS, data_dir)), wanted)


def _live_from_rows(rows, wanted):
    pairs = sorted(pair for pair in map(_pair, rows) if pair is not None and _named(pair, wanted))
    if not pairs:
        pairs = sorted(pair for pair in map(_active_pair, rows) if pair is not None and _named(pair, wanted))
    if pairs:
        return pairs[0]
    if wanted == (None, None):
        raise server_unavailable("The server lists no active era right now.")
    raise bad_input(f"The server lists no active era for {_asked(wanted)}.")


def _active_pair(row):
    if row.get("state") != "active":
        return None
    pair = tuple(row.get(part) for part in PARTS)
    return pair if all(type(value) is int and value > 0 for value in pair) else None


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
