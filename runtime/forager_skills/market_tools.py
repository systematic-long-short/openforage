import datetime
import json
import math
import re

from forager_skills import settings
from forager_skills.errors import bad_input, needs_action

SAFE_ID = re.compile(r"[A-Za-z0-9._:/-]{1,120}")
NO_PRICES = "market.prices: no local price series for {instrument_id}; sync era data or run a data pipeline first"
NO_FUNDING = "market.funding: no local funding history for {instrument_id}; sync era data or run a data pipeline first"


def market_prices(instrument_id, **kwargs):
    start_at, end_at = _window("market.prices", kwargs)
    rows = _load_rows("prices", instrument_id, NO_PRICES, _price_row)
    return {"series": _filtered(rows, start_at, end_at)}


def market_funding(instrument_id, **kwargs):
    start_at, end_at = _window("market.funding", kwargs)
    rows = _load_rows("funding", instrument_id, NO_FUNDING, _funding_row)
    return {"events": _filtered(rows, start_at, end_at)}


def _window(tool, kwargs):
    start_raw = kwargs.get("from")
    end_raw = kwargs.get("to")
    start_at = _parse_ts(tool, "from", start_raw) if start_raw is not None else None
    end_at = _parse_ts(tool, "to", end_raw) if end_raw is not None else None
    if start_at is not None and end_at is not None and start_at > end_at:
        raise bad_input(f"{tool}: from must not be after to")
    return start_at, end_at


def _parse_ts(tool, field, value):
    if not isinstance(value, str) or not value.strip():
        raise bad_input(f"{tool}: {field} must be an ISO timestamp")
    try:
        moment = datetime.datetime.fromisoformat(value.strip().replace("Z", "+00:00"))
    except ValueError as error:
        raise bad_input(f"{tool}: {field} is not a valid ISO timestamp ({value})") from error
    return moment if moment.tzinfo else moment.replace(tzinfo=datetime.UTC)


def _safe_name(instrument_id, tool):
    if not isinstance(instrument_id, str) or not instrument_id.strip() or not SAFE_ID.fullmatch(instrument_id.strip()):
        raise bad_input(f"{tool}: invalid instrument_id")
    cleaned = instrument_id.strip()
    if ".." in cleaned:
        raise bad_input(f"{tool}: invalid instrument_id")
    return cleaned, cleaned.replace("/", "_").replace(":", "_")


def _load_rows(folder_name, instrument_id, missing_msg, parser):
    tool = f"market.{folder_name}"
    cleaned, safe = _safe_name(instrument_id, tool)
    base = settings.home() / "market" / folder_name
    candidates = [base / f"{safe}.jsonl", base / f"{safe}.json"]
    path = next((item for item in candidates if item.is_file()), None)
    if path is None:
        raise needs_action(missing_msg.format(instrument_id=cleaned))
    raw_rows = _read_file(path)
    parsed = [parser(tool, item) for item in raw_rows]
    parsed.sort(key=lambda pair: pair[0])
    return parsed


def _read_file(path):
    try:
        text = path.read_text(encoding="utf-8")
        if path.suffix == ".jsonl":
            return [json.loads(line) for line in text.splitlines() if line.strip()]
        loaded = json.loads(text)
    except (OSError, ValueError) as error:
        raise needs_action(f"{path} cannot be read ({error})") from error
    if isinstance(loaded, dict):
        for key in ("series", "events", "rows"):
            if isinstance(loaded.get(key), list):
                return loaded[key]
    if isinstance(loaded, list):
        return loaded
    raise needs_action(f"{path} does not hold a list of market rows")


def _finite(tool, field, value):
    if not isinstance(value, (int, float)) or isinstance(value, bool) or not math.isfinite(value):
        raise needs_action(f"{tool}: row {field} must be a finite number")
    return float(value)


def _price_row(tool, item):
    if not isinstance(item, dict) or "t" not in item or "price" not in item:
        raise needs_action(f"{tool}: each row must hold t and price")
    moment = _parse_ts(tool, "t", item["t"])
    price = _finite(tool, "price", item["price"])
    return moment, {"t": item["t"], "price": price}


def _funding_row(tool, item):
    if not isinstance(item, dict) or "t" not in item or "rate" not in item or "notional" not in item:
        raise needs_action(f"{tool}: each row must hold t, rate and notional")
    moment = _parse_ts(tool, "t", item["t"])
    rate = _finite(tool, "rate", item["rate"])
    notional = _finite(tool, "notional", item["notional"])
    return moment, {"t": item["t"], "rate": rate, "notional": notional}


def _filtered(rows, start_at, end_at):
    kept = []
    for moment, row in rows:
        if start_at is not None and moment < start_at:
            continue
        if end_at is not None and moment > end_at:
            continue
        kept.append(row)
    return kept
