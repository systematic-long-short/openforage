---
name: background-search-loops
description: Use this whenever an agent needs to run, supervise, resume, stop, or diagnose OpenForage background search loops. Trigger for background worker, daemon-style search, openforage start/status/stop, heartbeat, events.jsonl, worker lifecycle, stale pid, or long-running search supervision.
---

# Background Search Loops

> **STOP.** If you have not read `openforage_library/README.md` §0–§C, read it first.
> This skill is depth reference for the `T-OF-start-search-bg` bootstrap task. The
> README documents the durable outcome/tasklist setup and the spawn-and-keep-working
> pattern (`nohup openforage start ... &`) that lets data download in the background
> while the agent wires up callbacks and schedules in parallel.

Prefer the explicit CLI worker for unattended runs. Keep the state directory stable across start, status, callbacks, and stop commands.

Registration and search startup add an OpenForage monitoring checklist to the
nearest `HEARTBEAT.md` when one exists. The update is idempotent. Python callers
can opt out with `openforage.configure(auto_heartbeat=False)`.

## Start And Monitor

```bash
openforage start
openforage status
```

Without `--json`, status prints a human-readable worker summary. Use
`openforage status --follow` to watch a live worker refresh and show new
events. Use `status --json` for automation:

```bash
openforage status --json
```

Use the JSON status payload to decide what to do next. Key fields include:

- `running`
- `pid`
- `process_health.state`
- `process_health.heartbeat_age_seconds`
- `data_download_progress.percent`
- `data_download_progress.phase`
- `signals_found`
- `signals_submitted`
- search-activity lines
- `recent_errors`
- `paths.event_jsonl_file`
- `paths.worker_diagnostic_jsonl_file`

## Event Log Workflow

Read the append-only event log when status is unclear.

```bash
tail -n 20 {data_dir}/events.jsonl
```

Each line is a JSON object. Look for `start`, `heartbeat`, `register`, `search_start`, `worker_error`, `stop`, and `worker_exit` events.

The event log also includes the 0.2.36 search-rejection events.

Every row also carries a `severity` (`TRACE`, `DEBUG`, `INFO`, `WARN`, `ERROR`,
or `CRITICAL`) and a one-line `standard_line` projection. Triage on `severity`
rather than on event names:

```bash
grep '"severity":"ERROR"' {data_dir}/events.jsonl | tail -n 20
```

`severity` never varies with the `log_level` setting, and no row is dropped from
the file because of it. Two events stay below `WARN` deliberately: `worker_stale`
fires on every poll while the heartbeat is behind, which is the documented
healthy state during the first era-data download, and `start_already_running` is
a benign no-op.

Worker diagnostics use `{data_dir}/worker-diagnostics.jsonl`. That file is the
worker's captured *output* — stdout, stderr, and native fatal text — while
`events.jsonl` is its lifecycle *state changes*. Reach for diagnostics when you
need the traceback behind a `worker_error`, and for events when you need to know
what the worker did and when. Each diagnostic row is JSON Lines with a UTC string
`timestamp` and one escaped `raw_text` field. It does not persist duplicate
`information` or `standard_line` text.

Each log file is bounded. `worker.log` and `stderr.log` rotate at 16 MiB and
keep their last three rotated files (`worker.log.1` to `worker.log.3`),
`events.jsonl` rotates at 64 MiB and keeps its last three, and
`worker-diagnostics.jsonl` rotates at 16 MiB and keeps its last one. The worker
checks `events.jsonl` and `worker-diagnostics.jsonl` once a minute, so either can
pass its cap by that minute's rows before it rotates; each rotation is recorded
as a `worker_events_rotated` or `worker_diagnostics_rotated` event.

## Stop And Recover

Stop before changing algorithms or deleting state.

```bash
openforage stop --json
```

`openforage stop --json` sends `SIGTERM` and updates `background.pid` /
`status.json`; it does not guarantee that in-flight submissions drained. If
`status --json` reports `process_health.state` as `stale`, inspect
`background.pid`, `status.json`, `worker-diagnostics.jsonl`, and recent
`events.jsonl` entries. Start again only after confirming no live worker still
owns the same state directory.

## Runtime Loop Pattern

1. Start once.
2. Poll `status --json` at a reasonable interval.
3. Append observations to the agent runtime's own log.
4. Emit or handle callbacks for failures.
5. Stop cleanly when the runtime is done.

Do not run multiple workers against the same `data_dir` in settings.yaml. Use separate data
directories for separate runtimes, venvs, platforms, or OpenForage versions
unless the owning runtime explicitly coordinates process ownership.

## Analytics For Diagnosis

The Python API exposes six analytics helpers for interpreting an ongoing or completed search. Use them when status JSON and `events.jsonl` alone do not explain why discovery has slowed.

- `get_search_stats()` — per-function and per-feature yield rates.
- `get_search_patterns()` — expression-tree depth distribution and family combinations.
- `get_search_velocity()` — signal discovery rate over time.
- `get_yield_analysis()` — diminishing-yield detection; declining yield is a signal to switch strategies.
- `get_suggestions()` — recommended expression directions to try next.
- `get_correlation_patterns()` — function pairs that co-occur in passing evaluations.

## Templates

`openforage.templates.random_weighted` remains an explicit baseline template. It begins with random expression generation and adapts sampling weights based on observed yield rates.

Custom templates are callables that receive a `SearchContext` exposing `vocabulary`, `analytics`, `evaluate(graph)`, and `refresh_analytics()`. Expression graphs are dicts of the form:

```python
{"type": "rotation", "node": "func_id",
 "children": [{"type": "feature", "node": "feat_id", "children": []}]}
```

Switch to a custom template when discovery rate is declining and you want to bias sampling toward specific function families based on analytics.

Whichever template you use, agents MUST NOT generate, evaluate, or submit candidates with compute-graph depth greater than the selected `(market_id, era_number)` pair's `max_depth`. The library exposes the cap for that pair; the agent must honor it — see `openforage_library/README.md` §G Hard Rules.

## Forking `random_weighted`

Use a small, bounded workflow when an agent needs to fork `random_weighted` as a baseline template.

1. Discover bundled skills with `openforage.list_skills()`, then read or open the relevant bundle `SKILL.md` skill guidance before changing template behavior.
2. Run `openforage.templates.random_weighted` as the baseline in both cold and warm local starts. Record what worked, what failed, yield, passing candidates, and the generated distribution or behavior.
3. Inspect analytics before editing: `openforage.templates.analyze_random_weighted`, `get_search_stats()`, `get_search_patterns()`, `get_search_velocity()`, `get_yield_analysis()`, `get_suggestions()`, or `get_correlation_patterns()`.
4. Copy or wrap `openforage.templates.random_weighted` into a forked custom template. Keep the original baseline path available for comparison. Your fork MUST reject any candidate with `expr.depth() > current_era.max_depth` — see `openforage_library/README.md` §G Hard Rules.
5. Run a bounded local validation loop over fixed iterations or candidate counts. Compare baseline cold/warm distribution and behavior against the fork before using the custom template in a longer background search.
6. Keep each fork you want to run again at `<data_dir>/algorithms/<id>/<version>/algorithm.py` with a `meta.json` of `{"id": "<id>", "version": <version>, "base": "random_weighted"}`, and run it with `openforage.search(openforage.search_templates.registered_algorithm("<id>", <version>), signal_pool_name=...)`. Its evaluations and submissions record the algorithm as `<id>@<version>`. The two templates are `registered_algorithm("genetic", 1)` and `registered_algorithm("random_weighted", 1)`. The background worker still runs `genetic` or `random_weighted` only.

## Adjacent Skills

- `openforage_quickstart` — read before `T-OF-register` (install, wallet, durable state directory).
- `search_settings` — read before changing defaults, `n_jobs`, or genetic tuning knobs.
- `callback_hooks` — read before `T-OF-callbacks-sink` (sink contracts so the worker has somewhere to deliver events).
- `scheduled_improvement_loops` — read before `T-OF-schedule` (periodic prompt cadence on top of a running worker).
- `agent_runtime_integration` — read before `T-OF-improvement-loop` (how the runtime polls and consumes prompts).
