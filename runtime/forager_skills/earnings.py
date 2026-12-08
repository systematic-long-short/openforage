import decimal
import json
import os

from openforage.submissions import earnings as ledger

from forager_skills import daemon, server, settings, wallet
from forager_skills.errors import ToolFailure, server_unavailable

PAYOUTS_PATH = "/api/contributor/payouts"
NO_PAYOUT = "No payout yet. Payouts go out once a day."
NO_READ = "Could not read payouts from the chain. Try again."
NOT_PAYOUTS = f"The server's answer to {PAYOUTS_PATH} is not payouts in dollars and cents."
FORAGE = "FORAGE owed is not shown: this build does not read the open round."
NOT_FORAGE = f"The server's answer to {PAYOUTS_PATH} lists a FORAGE transfer that is not an amount in hundredths."
BLOCK = (
    "walletAddress",
    "owed",
    "records",
    "freshnessState",
    "sourceAsOfUtc",
    "stale",
    "fromCache",
    "ageSeconds",
    "source",
    "perSignalAvailable",
)
SHOWN = ("state", "error", "source", "freshnessState", "sourceAsOfUtc", "stale", "fromCache", "ageSeconds")


def _read(refresh, data_dir):
    try:
        return daemon._bounded(lambda: ledger.read_earnings(data_dir=data_dir, refresh=bool(refresh)))
    except ledger.CentralEarningsError as error:
        return {"owed": None, "error": str(error)}
    except ToolFailure as failure:
        if failure.kind != "server_unavailable":
            raise
        return {"owed": None, "error": str(failure)}


def _state(block):
    if not isinstance(block.get("owed"), dict) or not block["owed"].get("display"):
        return "unavailable"
    return "available" if block.get("records") else "empty"


def _kept_payouts():
    path = settings.home() / "run" / "payouts.json"
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"state": "unread", "reason": "Payouts are read when the ledger is asked again (r)."}


def _keep(payouts):
    if not os.environ.get("FORAGER_SUPERVISOR_SOCKET"):
        path = settings.home() / "run" / "payouts.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(payouts), encoding="utf-8")
    return payouts


def _read_payouts(data_dir):
    try:
        answer = server.signed_call(PAYOUTS_PATH, "GET", data_dir)
    except ToolFailure as failure:
        reason = NO_READ if failure.kind == "server_unavailable" else str(failure)
        return _keep({"state": "unavailable", "reason": reason, "detail": str(failure)})
    found = answer.get("payouts") or []
    forage = answer.get("forageTransfers") or []
    return _keep({
        "state": "available" if found or forage else "empty",
        "reason": None if found or forage else NO_PAYOUT,
        "paid_on_chain_usdc": answer.get("paidUsdc"),
        "transfers": len(found),
        "payouts": found,
        "forage_transfers": forage,
    })


def _set_up(data_dir):
    try:
        wallet._key(data_dir)
    except ToolFailure:
        return False
    return True


def earnings_summary(refresh=True, data_dir=None):
    block = _read(refresh, data_dir)
    state = _state(block)
    payouts = _read_payouts(data_dir) if refresh else _kept_payouts()
    return {
        "state": state,
        "set_up": _set_up(data_dir),
        "error": block.get("error"),
        **{key: block.get(key) for key in BLOCK},
        "payout_status": {"earned_usdc": payouts.get("paid_on_chain_usdc"), "transfers": payouts.get("transfers")},
        "payouts": payouts,
        "forage": _forage(payouts),
    }


def earnings_records(limit=None, data_dir=None):
    summary = earnings_summary(True, data_dir)
    records = summary["records"] or []
    shown = records if limit is None else records[: max(0, int(limit))]
    return {**{key: summary[key] for key in SHOWN}, "records": shown}


def earnings_payouts(limit=None, data_dir=None):
    wallet.wallet_show(data_dir)
    read = _read_payouts(data_dir)
    if read["state"] == "unavailable":
        return {**read, "paid_on_chain": None, "transfers": None, "as_of_utc": settings.now(), "payouts": []}
    usdc = [_payout(row) for row in _listed(read["payouts"])]
    rows = _newest_first(usdc + [_forage_row(row) for row in _forage_listed(read.get("forage_transfers"))])
    return {
        "state": read["state"],
        "reason": read["reason"],
        "paid_on_chain": _usdc(read["paid_on_chain_usdc"]),
        "transfers": len(rows),
        "as_of_utc": settings.now(),
        "payouts": rows[:limit],
    }


def _listed(found):
    if not isinstance(found, list):
        raise server_unavailable(NOT_PAYOUTS)
    return found


def _payout(row):
    if not isinstance(row, dict):
        raise server_unavailable(NOT_PAYOUTS)
    return {
        "occurredAtUtc": row.get("occurredAtUtc"),
        "asset": "USDC",
        "amount": _usdc(row.get("amountUsdc")),
        "txHash": row.get("txHash"),
        "chain": "arbitrum-one",
    }


def _usdc(text):
    return _hundredths(text, "USDC", NOT_PAYOUTS)


def _hundredths(text, currency, refusal):
    try:
        cents = decimal.Decimal(text).scaleb(2)
    except (decimal.InvalidOperation, TypeError, ValueError) as error:
        raise server_unavailable(refusal) from error
    if type(text) is not str or not cents.is_finite() or cents != cents.to_integral_value():
        raise server_unavailable(refusal)
    return {"atomic": str(int(cents)), "currency": currency, "decimals": 2}


def _forage_listed(found):
    if not isinstance(found, list):
        raise server_unavailable(NOT_FORAGE)
    return found


def _forage_row(row):
    if not isinstance(row, dict):
        raise server_unavailable(NOT_FORAGE)
    return {
        "occurredAtUtc": row.get("occurredAtUtc"),
        "asset": "FORAGE",
        "amount": _hundredths(row.get("amountForage"), "FORAGE", NOT_FORAGE),
        "txHash": row.get("txHash"),
        "chain": "arbitrum-one",
    }


def _newest_first(rows):
    return sorted(rows, key=lambda row: str(row["occurredAtUtc"] or ""), reverse=True)


def _forage(payouts):
    transfers = payouts.get("forage_transfers")
    if payouts.get("state") not in ("available", "empty") or transfers is None:
        return {"state": "unavailable", "earned": None, "owed": None, "reason": FORAGE}
    try:
        rows = [_forage_row(row) for row in _forage_listed(transfers)]
    except ToolFailure as failure:
        return {"state": "unavailable", "earned": None, "owed": None, "reason": str(failure)}
    hundredths = sum(int(row["amount"]["atomic"]) for row in rows)
    whole = f"{(hundredths + 50) // 100:,}"
    earned = {"atomic": str(hundredths), "currency": "FORAGE", "decimals": 2, "display": whole}
    return {"state": "available" if rows else "empty", "earned": earned, "owed": None, "reason": FORAGE}


def kept_payouts():
    return _kept_payouts()


def earnings_view(data_dir=None):
    return earnings_summary(False, data_dir)
