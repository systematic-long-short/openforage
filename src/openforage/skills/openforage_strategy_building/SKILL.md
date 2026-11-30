---
name: openforage-strategy-building
description: Use this whenever an agent builds, simulates, searches or submits a strategy: choosing signals with a filtration, combining them with a reduction, training a pooled model locally, and submitting the models with the strategy.
---

# Build a strategy

A strategy is `Rotations(Reductions(Filtrations(Signals)))`. A filtration chooses
signals from the pool, a reduction combines them into one set of weights, and
rotations act on the result. There is one backtest for signals and strategies.

Sync before you start. A strategy reads the strategy view: Signal OS and Strategy
IS for the pool's signals, under view ids. It never reads Signal IS, and Strategy
OS stays on the server. Filtrations read Signal OS; reductions read Strategy IS.

## Choose signals

A filtration is a node of type `filtration`. Its children are selectors, each
reading one field of a pool member:

- `signal_os_sharpe`, `signal_os_returns`, `signal_os_turnover`,
  `signal_os_quality`: the member's statistics over the Signal OS window, which
  ends where Strategy IS begins.

A filter cannot pick a signal by its id. The old names `is_sharpe`, `is_returns`,
`is_turnover` and `is_quality` are refused, and the refusal gives the new name.

| Selector | Settings |
|---|---|
| `top_n`, `bottom_n` | `field`, `n` |
| `top_pct`, `bottom_pct` | `field`, `pct` |
| `gt`, `gte`, `lt`, `lte`, `eq`, `neq` | `field`, `value` |
| `between` | `field`, `low`, `high` |
| `in_` | `field`, `values`; text and list fields only, so none of the four Signal OS fields, which are numbers |
| `and_`, `or_`, `not_` | child selectors |

```python
top_three = {
    "type": "filtration",
    "node": "filtration",
    "config": {},
    "children": [
        {"type": "filtration", "node": "top_n", "config": {"field": "signal_os_sharpe", "n": 3}, "children": []}
    ],
}
```

A filtration is static. It runs once, at simulation time, over the whole pool, on
the Signal OS statistics. The strategy keeps the signals it picked from then on:
through Strategy IS, Strategy OS and into live trading. Dynamic filtrations are
not supported now: nothing runs a filter again per bar or at a retrain, and a
filtration config that sets `reselect` is refused. If a picked signal is retired
later, the strategy stops with an error that names the signal; submit a new
strategy. A filtration with no children keeps every signal you name.

## Combine them

| Reduction (token starts with) | Use it for | Settings |
|---|---|---|
| `weighting_uniform_` | the same weight for every signal | none |
| `statistical_quality_` | weights from trailing Sharpe and turnover | `sharpe_window`, `turnover_window` |
| `statistical_sharpe_`, `statistical_volatility_`, `statistical_turnover_` | weights from one trailing measure | `window`, `invert` |
| `machine_learning_gbdt_` | a gradient-boosted model on all signals | walk-forward settings, `candidates` |
| `machine_learning_ridge_` | a ridge model on all signals | walk-forward settings, `model_parameters: [{"regularization": 1.0}]` |

The reductions above are tokenised: a graph names each one by its token, which starts
with its family and subfamily. Take the exact token from the release vocabulary:

```python
from openforage.obfuscation import load_vocabulary

vocabulary = load_vocabulary(market_id=market_id, era_number=era_number)
uniform = next(
    entry["name"]
    for entry in vocabulary["functions_reduction"]
    if entry["name"].startswith("weighting_uniform_")
)
graph = {"type": "reduction", "node": uniform, "config": {}, "children": [top_three]}
```

Put rotations above the reduction as you would for a signal.

### When a reduction cannot compute its weights

Sometimes a reduction cannot compute usable weights at a bar, for example when every
signal's trailing measure is zero. The strategy does not stop. That bar uses the
reduction's fallback: the last weights it accepted, on this bar's signals, or equal
weights if it has not accepted any yet. In live trading the pooled models also keep
the previous model when a retrained one is late; a simulation trains every model on
time, so it never reports this.

A bar that uses a fallback is degraded. `result.fallback_bars` counts the degraded
bars, and `result.fallback` lists each run of them with its first and last bar, the
cause and the fallback used. The library logs a warning when a strategy runs degraded.

## Simulate

```python
handle = openforage.simulate_strategy(
    graph,
    market_id=1,
    era_number=1,
    named_universe="hltop100",
    strategy_pool_name="core_strategy",
)
result = handle.result()
```

Leave `referenced_signal_ids` out and the library names the signals the filtration
picks. If you pass it with a selector, it must be exactly those signals: a list that
differs is refused with `pool_tampering_detected`. `result.picked_signals` holds the list.

An era caps a strategy at `max_signals_per_strategy` signals.

## Pooled models

`machine_learning_gbdt_` and `machine_learning_ridge_` train on your machine, in `simulate_strategy`.
Model 0 trains on Signal OS and the rest walk forward through Strategy IS.
Positions count from the first Strategy IS bar. Training refuses a definition that
would need a Signal IS bar, or more memory than `search_feature_memory_gib` in your settings
allows, and says why.

Each run keeps its models under `local_models/` in the data directory, one folder
per strategy graph. Rerunning the same graph replaces that folder.

## Submit

```python
names = sorted({name for picked in result.picked_signals.values() for name in picked})
openforage.submit_strategy(
    graph,
    "hltop100",
    strategy_pool_name="core_strategy",
    referenced_signal_ids=names,
    market_id=1,
    era_number=1,
    is_statistics={
        "score_engine": result.score_engine,
        "engines": result.engines,
        "weights": result.weights,
        "window": result.window,
    },
)
```

Submit the same graph you simulated. For a pooled reduction the library finds that
run's folder, uploads each model it has not uploaded before, and sends the model
hashes with the strategy. Pass `model_dir=` if the folder is somewhere else.

The server resolves your filtration over the pool's Signal OS statistics, re-scores every model and
requires the predictions to match yours exactly, checks your statistics, and
retrains a sample of the models. If your strategy passes Strategy IS, the server
continues the same walk-forward through Strategy OS.

## Search

`openforage.search(mode="strategy")` searches filtrations on the Signal OS fields
and the reductions whose settings all have ranges, and evaluates each candidate
through `simulate_strategy`.
Write `machine_learning_gbdt_` and `machine_learning_ridge_` strategies by hand: they need `model_parameters`,
which has no range to search.
