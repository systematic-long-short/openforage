import ast
import hashlib
import json
import math
import os
import subprocess
import sys

from forager_skills import market_tools, settings, stack_tools
from forager_skills.errors import bad_input, needs_action

KINDS = ("pairs", "custom")
DEFAULT_PAIRS_PARAMS = {"window_days": 30, "entry_z": 2.0, "exit_z": 0.5, "refit": "daily"}
MIN_POINTS = 10
CUSTOM_TIMEOUT_SECONDS = 30


def model_create(kind, data, params=None, source=None):
    if kind not in KINDS:
        raise bad_input("model.create: kind must be pairs or custom")
    if not isinstance(data, list) or not data or not all(isinstance(item, str) for item in data):
        raise bad_input("model.create: data must be a non-empty list of data pipeline ids")
    if params is not None and not isinstance(params, dict):
        raise bad_input("model.create: params must be a JSON object")
    if kind == "custom":
        if not isinstance(source, str) or not source.strip():
            raise bad_input("model.create: custom models require Python source")
        try:
            ast.parse(source)
        except SyntaxError as error:
            raise bad_input(f"model.create: Python source syntax error on line {error.lineno}: {error.msg}") from error
    return stack_tools._changed(lambda: _create(kind, data, params or {}, source))


def model_fit(id):
    folder = stack_tools._part("models", id, "model.fit")
    entry = stack_tools._live(folder / "model.json", "model.fit", id)
    if entry.get("kind") == "custom":
        fitted = _fit_custom(folder, id, entry)
    else:
        fitted = _fit_pairs(id, entry)
    now = settings.now()
    fit_doc = {"id": id, "fitted_at": now, "at": now, "pairs": fitted}
    return stack_tools._changed(lambda: _save_fit(folder, id, fit_doc))


def model_backtest(id, **kwargs):
    folder = stack_tools._part("models", id, "model.backtest")
    entry = stack_tools._live(folder / "model.json", "model.backtest", id)
    start_at, end_at = market_tools._window("model.backtest", kwargs)
    candidate_pairs = kwargs.get("pairs")
    if candidate_pairs is not None and (not isinstance(candidate_pairs, list) or not candidate_pairs):
        raise bad_input("model.backtest: pairs must be a non-empty list when supplied")
    result = _run_backtest(entry, start_at, end_at, candidate_pairs)
    return stack_tools._changed(lambda: _save_backtest(folder, result))


def _create(kind, data, params, source):
    for dp_id in data:
        folder = stack_tools._part("pipelines", dp_id, "model.create")
        dp = stack_tools._live(folder / "pipeline.json", "model.create", dp_id)
        if dp.get("kind") != "data":
            raise bad_input(f"model.create: {dp_id} is not a data pipeline")
    merged_params = {**DEFAULT_PAIRS_PARAMS, **params} if kind == "pairs" else dict(params)
    model_id = _next_model_id()
    folder = stack_tools._root() / "models" / model_id
    folder.mkdir(parents=True, exist_ok=True)
    now = settings.now()
    body = source if source is not None else json.dumps(merged_params, sort_keys=True)
    digest = "sha256:" + hashlib.sha256(body.encode("utf-8")).hexdigest()[:16]
    record = {"id": model_id, "kind": kind, "data": list(data), "params": merged_params, "state": "draft", "created_at": now}
    stack_tools._write(folder / "model.json", record)
    vdir = folder / "v1"
    vdir.mkdir(parents=True, exist_ok=True)
    if source is not None:
        (vdir / "source.py").write_text(source, encoding="utf-8")
    stack_tools._write(vdir / "version.json", {"version": 1, "source_hash": digest, "created_at": now, "reason": "initial version", "params": merged_params})
    return {"id": model_id, "version": 1, "state": "draft"}


def _next_model_id():
    root = stack_tools._root() / "models"
    root.mkdir(parents=True, exist_ok=True)
    taken = [int(p.name[2:]) for p in root.iterdir() if p.is_dir() and p.name.startswith("M-") and p.name[2:].isdigit()]
    return f"M-{max(taken, default=0) + 1}"


def _save_fit(folder, id, fit_doc):
    entry = stack_tools._live(folder / "model.json", "model.fit", id)
    entry["state"] = "fitted"
    stack_tools._write(folder / "model.json", entry)
    stack_tools._write(folder / "fit.json", fit_doc)
    return {"id": id, "fitted_at": fit_doc["fitted_at"], "pairs": fit_doc["pairs"]}


def _save_backtest(folder, result):
    stack_tools._write(folder / "backtest.json", result)
    return result


def _load_pipeline_series(data_ids):
    prices = {}
    funding = {}
    for dp_id in data_ids:
        data_file = stack_tools._root() / "pipelines" / dp_id / "data.jsonl"
        if not data_file.is_file():
            continue
        for row in stack_tools._lines(data_file):
            if not isinstance(row, dict):
                continue
            inst = row.get("instrument_id") or row.get("instrument")
            ts = row.get("t")
            if not isinstance(inst, str) or not isinstance(ts, str):
                continue
            if "price" in row and isinstance(row["price"], (int, float)) and not isinstance(row["price"], bool):
                prices.setdefault(inst, []).append((ts, float(row["price"])))
            if "rate" in row and isinstance(row["rate"], (int, float)) and not isinstance(row["rate"], bool):
                funding.setdefault(inst, {})[ts] = float(row["rate"])
    return prices, funding


def _series_for(inst, dp_prices):
    if inst in dp_prices and dp_prices[inst]:
        return sorted(dp_prices[inst], key=lambda item: item[0])
    loaded = market_tools.market_prices(inst)["series"]
    return [(row["t"], float(row["price"])) for row in loaded]


def _funding_for(inst, dp_funding):
    if inst in dp_funding:
        return dp_funding[inst]
    try:
        events = market_tools.market_funding(inst)["events"]
        return {row["t"]: float(row["rate"]) for row in events}
    except Exception:
        return {}


def _pair_spec(pair):
    if isinstance(pair, (list, tuple)) and len(pair) == 2:
        return str(pair[0]), str(pair[1]), f"{pair[0]}/{pair[1]}"
    if isinstance(pair, str) and "/" in pair:
        left, right = pair.split("/", 1)
        return left.strip(), right.strip(), pair.strip()
    raise bad_input(f"invalid pair specification: {pair!r}")


def _resolve_pairs(entry, override_pairs, dp_prices):
    raw = override_pairs if override_pairs is not None else (entry.get("params") or {}).get("pairs")
    if isinstance(raw, list) and raw:
        return [_pair_spec(item) for item in raw]
    names = sorted(dp_prices)
    if len(names) >= 2:
        return [(names[0], names[1], f"{names[0]}/{names[1]}")]
    raise needs_action("model has no pairs configured and its data pipelines hold fewer than two instruments")


def _aligned(left_series, right_series, start_at=None, end_at=None):
    right_map = dict(right_series)
    joined = []
    for ts, left_val in left_series:
        if ts not in right_map:
            continue
        if start_at is not None or end_at is not None:
            moment = market_tools._parse_ts("model.backtest", "t", ts)
            if start_at is not None and moment < start_at:
                continue
            if end_at is not None and moment > end_at:
                continue
        joined.append((ts, left_val, right_map[ts]))
    return joined


def _ols_and_stats(xs, ys):
    n = len(xs)
    mean_x = math.fsum(xs) / n
    mean_y = math.fsum(ys) / n
    var_x = math.fsum((x - mean_x) ** 2 for x in xs)
    beta = (math.fsum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys)) / var_x) if var_x > 1e-12 else 1.0
    spread = [y - beta * x for x, y in zip(xs, ys)]
    mean_s = math.fsum(spread) / n
    var_s = math.fsum((s - mean_s) ** 2 for s in spread) / max(n - 1, 1)
    std_s = math.sqrt(var_s) if var_s > 0 else 0.0
    z_now = ((spread[-1] - mean_s) / std_s) if std_s > 1e-12 else 0.0
    prev_s = [s - mean_s for s in spread[:-1]]
    next_s = [s - mean_s for s in spread[1:]]
    denom = math.fsum(v * v for v in prev_s)
    phi = (math.fsum(a * b for a, b in zip(prev_s, next_s)) / denom) if denom > 1e-12 else 0.5
    if 0.0 < phi < 1.0:
        half_life = -math.log(2.0) / math.log(phi)
    else:
        half_life = float(n)
    return round(beta, 6), round(max(0.01, min(half_life, 365.0)), 4), round(z_now, 6), spread


def _fit_pairs(id, entry):
    dp_prices, _ = _load_pipeline_series(entry.get("data") or [])
    pairs = _resolve_pairs(entry, None, dp_prices)
    window_days = int((entry.get("params") or {}).get("window_days", 30))
    fitted = {}
    for left, right, label in pairs:
        joined = _aligned(_series_for(left, dp_prices), _series_for(right, dp_prices))
        if len(joined) < MIN_POINTS:
            raise needs_action(f"model.fit: {id} pair {label} has {len(joined)} aligned points, needs at least {MIN_POINTS}")
        tail = joined[-max(window_days, MIN_POINTS):]
        xs = [row[2] for row in tail]
        ys = [row[1] for row in tail]
        beta, half_life, z_now, _ = _ols_and_stats(xs, ys)
        fitted[label] = {"hedge_ratio": beta, "half_life_days": half_life, "z": z_now}
    return fitted


def _fit_custom(folder, id, entry):
    versions = stack_tools._versions(folder)
    ver = int(versions[-1].get("version", 1)) if versions else 1
    source_path = folder / f"v{ver}" / "source.py"
    if not source_path.is_file():
        raise needs_action(f"model.fit: {id} v{ver} source.py is missing")
    env = {**os.environ, "FORAGER_HOME": str(settings.home()), "FORAGER_MODEL_ID": id, "FORAGER_MODEL_MODE": "fit"}
    try:
        done = subprocess.run([sys.executable, str(source_path)], cwd=folder, env=env, capture_output=True, text=True, timeout=CUSTOM_TIMEOUT_SECONDS, check=False)
    except (subprocess.TimeoutExpired, OSError) as error:
        raise needs_action(f"model.fit: {id} custom fit failed ({error})") from error
    if done.returncode != 0:
        raise needs_action(f"model.fit: {id} custom fit exited {done.returncode}")
    try:
        parsed = json.loads((done.stdout or "").strip())
    except ValueError as error:
        raise needs_action(f"model.fit: {id} custom fit stdout is not JSON ({error})") from error
    if not isinstance(parsed, dict):
        raise needs_action(f"model.fit: {id} custom fit must output a JSON object")
    return parsed


def _run_backtest(entry, start_at, end_at, override_pairs):
    dp_prices, dp_funding = _load_pipeline_series(entry.get("data") or [])
    pairs = _resolve_pairs(entry, override_pairs, dp_prices)
    params = entry.get("params") or {}
    entry_z = float(params.get("entry_z", 2.0))
    exit_z = float(params.get("exit_z", 0.5))
    window = max(int(params.get("window_days", 30)), 5)
    view_scores = []
    durations = []
    for left, right, label in pairs:
        joined = _aligned(_series_for(left, dp_prices), _series_for(right, dp_prices), start_at, end_at)
        if len(joined) < MIN_POINTS:
            raise needs_action(f"model.backtest: pair {label} has {len(joined)} aligned points, needs at least {MIN_POINTS}")
        f_left = _funding_for(left, dp_funding)
        f_right = _funding_for(right, dp_funding)
        _simulate_pair(joined, f_left, f_right, window, entry_z, exit_z, view_scores, durations)
    count = len(view_scores)
    mean_score = (math.fsum(view_scores) / count) if count else 0.0
    se = (math.sqrt(math.fsum((s - mean_score) ** 2 for s in view_scores) / (count * (count - 1)))) if count > 1 else 0.0
    hit_rate = (sum(1 for s in view_scores if s > 0) / count) if count else 0.0
    mean_dur = (math.fsum(durations) / count) if count else 0.0
    dur_bonus = min(1.0, mean_dur / 10.0) if count else 0.0
    return {
        "view_score": round(mean_score, 6),
        "low": round(mean_score - 1.96 * se, 6),
        "high": round(mean_score + 1.96 * se, 6),
        "views": count,
        "hit_rate": round(hit_rate, 4),
        "parts": {
            "neutrality": 1.0 if count else 0.0,
            "duration_bonus": round(dur_bonus, 4),
            "max_own_correlation": 0.0,
            "calibration_H": round(min(1.0, hit_rate), 4),
        },
        "shadow": True,
    }


def _simulate_pair(joined, f_left, f_right, window, entry_z, exit_z, view_scores, durations):
    pos = 0
    open_idx = 0
    open_l = 0.0
    open_r = 0.0
    funding_acc = 0.0
    lookback = min(window, max(5, len(joined) // 3))
    for i in range(lookback, len(joined)):
        ts, p_l, p_r = joined[i]
        xs = [row[2] for row in joined[i - lookback:i]]
        ys = [row[1] for row in joined[i - lookback:i]]
        beta, _, _, _ = _ols_and_stats(xs, ys)
        spreads = [y - beta * x for x, y in zip(xs, ys)]
        mean_s = math.fsum(spreads) / len(spreads)
        var_s = math.fsum((s - mean_s) ** 2 for s in spreads) / max(len(spreads) - 1, 1)
        std_s = math.sqrt(var_s) if var_s > 0 else 0.0
        z = ((p_l - beta * p_r - mean_s) / std_s) if std_s > 1e-12 else 0.0
        if pos != 0:
            funding_acc += -pos * 0.5 * f_left.get(ts, 0.0) + pos * 0.5 * f_right.get(ts, 0.0)
            if abs(z) <= exit_z or i == len(joined) - 1:
                ret_l = (p_l - open_l) / open_l if open_l > 0 else 0.0
                ret_r = (p_r - open_r) / open_r if open_r > 0 else 0.0
                pnl = pos * 0.5 * (ret_l - ret_r) + funding_acc
                view_scores.append(pnl)
                durations.append(i - open_idx)
                pos = 0
                funding_acc = 0.0
        elif abs(z) >= entry_z:
            pos = -1 if z > 0 else 1
            open_idx = i
            open_l = p_l
            open_r = p_r
            funding_acc = 0.0
