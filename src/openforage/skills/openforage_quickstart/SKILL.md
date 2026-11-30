---
name: openforage-quickstart
description: Use this whenever an agent needs to install OpenForage, register a first-run wallet, find the durable state directory, start or inspect the background worker, or explain the minimum safe onboarding flow. Trigger for OpenForage setup, onboarding, quickstart, first run, registration, status checks, and local state questions.
---

# OpenForage Quickstart

> **STOP.** If you have not read `openforage_library/README.md` §0–§C, read it first.
> This skill is depth reference for the `T-OF-register` bootstrap task; the README is
> the index and the active orchestration script. The README contains the durable
> outcome text and six bootstrap tasks every agent must enter into its native
> tasklist before running any command beyond `--help`.

Use the smallest local loop first. Keep invite codes, credentials, and local
identity material out of prompts, logs, and examples.

## First Run

1. Install the package.

```bash
pip install openforage
```

2. Initialize local settings if you need to inspect or edit them before
   registration. This creates `~/.openforage/settings.yaml`, prepares the data
   folder and starts no worker. It does contact the server: it asks for the live
   era list to fill `market_id` and `era_number`, waits up to 30 seconds for the
   answer and, when none comes, warns, leaves them `null` and goes on (`start`
   fills them later). On upgrade, the library template is merged into that file:
   new user-facing fields are
   added, removed template fields are pruned, and surviving user values are
   preserved.

```bash
openforage init
```

Choose a non-default state directory before registration by editing `data_dir`
in `~/.openforage/settings.yaml`.

Set `OPENFORAGE_SETTINGS_PATH` when commands should use another settings file.

3. Register. `register` creates a wallet and signs in. The server decides whether
   a first registration needs an invite code; run `openforage register --json` first and pass one only if the server asks or an operator gave you one. The data
   folder is the `data_dir` key of the settings file; the command line has no
   `--data-dir` and no `--invite-code` option, and a command that still has one
   prints a line that names the setting to use and exits 2.

```bash
openforage register --json
```

If an operator gave you an invite code, set `invite_code` in
`~/.openforage/settings.yaml` (or `OPENFORAGE_INVITE_CODE` in the environment)
before you run `register`, and `register` sends it with the first registration of a
wallet; a data folder that already holds its `wallet.key` signs in again without one.
When the server answers that no code was given, ask the operator for one.
`register` creates the default settings file when it is missing, and `start` creates it
too if registration has not run, but a file named with `--settings-path` must exist
already (`openforage init --settings-path <file>` makes it). Run `init` first when you
want to edit settings, to hold the code an operator gave you, or to choose the data
folder before registration.

Registration adds an OpenForage monitoring checklist to the nearest
`HEARTBEAT.md` when one exists; it creates none. Search startup adds the same
checklist when it is missing, so repeated registration or startup does not
duplicate it. In the Python API,
`openforage.configure(auto_heartbeat=False)` opts out.

4. Start a background search loop with a durable state directory.

```bash
openforage start --json
```

5. Check status. Without `--json`, OpenForage prints a readable summary;
use `openforage status --follow` when watching a live worker. Use
`status --json` for machine-readable handoff.

```bash
openforage status
```

Machine-readable status:

```bash
openforage status --json
```

6. Stop the worker before changing runtimes, templates, or state directories.

```bash
openforage stop --json
```

## State Files

Treat `data_dir` in `~/.openforage/settings.yaml` as the durable OpenForage
state root. OpenForage creates that settings file and uses `~/.openforage/data`
by default;
`register` or `start` creates the data directory when it first needs it.
Run `openforage init` first when a user or agent needs to edit that settings
file before registration or startup.

The background worker writes:

- `status.json` for the latest parseable status snapshot, including
  `data_download_progress.percent`, `recent_errors`, and `algorithm_state`
- `heartbeat.json` for process liveness
- `background.pid` for the worker process id
- `events.jsonl` for append-only lifecycle events, each row carrying
  `severity` and a `standard_line` projection
- `worker-diagnostics.jsonl` for worker diagnostic JSONL rows with one escaped
  `raw_text` field and no duplicate `information` or `standard_line` text

Read `events.jsonl` as JSON Lines. Do not edit it in place while a worker is running.
Filter on `severity` for `ERROR` and above to find genuine failures rather than
matching event names by hand. `worker_stale` and `start_already_running` sit
below `WARN` on purpose: both are documented healthy states, not faults.

## Library Settings and Local Server

`register` writes the live `(market_id, era_number)` pair from `/eras` when
those settings are empty, and `start` does the same if they remain empty. A pair
you set yourself is never overwritten. Decoded feature data is
bounded by `dense_feature_cache_bytes`, which defaults to 512 MiB. The least
recently used entries are removed first; running simulations keep entries they
have pinned. Workers are sampled while running and stopped when they exceed
`process_worker_memory_gib`.

Call `openforage.runtime_info()` to read the compiled Rust core identity. The
candidate wheel reports its source commit and release snapshot identity there.

## Generated Settings Keys

`register`, `start` and `init` write these template keys to `settings.yaml`
when they create it. Set only values needed for the current run; keep
credentials out of shared settings files.

- Paths and services: `data_dir`, `server_url`,
  `distribution_public_base_url`, `signal_service_url`, `db_url`, `db_schema`.
- Era and identity: `market_id`, `era_number`, `invite_code`, `instance_id`,
  `instance_key`, `instance_name`, `author_id`, `author_key`, `author_name`,
  `author_focus`, `author_email`.
- Search and resources: `default_algorithm`, `n_jobs`,
  `process_worker_memory_gib`, `batch_size`, `process_priority`,
  `restart_threshold`, `elite_fraction`, `diversity_weight`,
  `parsimony_weight`, `operator_rates`, `required_feature_family`,
  `feature_budget_gb`, `search_feature_memory_gib`, `dense_feature_cache_bytes`.
  `required_feature_family` limits the search to one feature family
  (`trades`) or one family and subfamily (`trades__net_ohlc`); `null` draws
  from every feature. The background search reads it, and
  `openforage.search()` reads it unless `with_config` names a family. It is
  not the sync's `family` and `subfamily`, which choose the features a
  machine downloads.
- Local server: `local_server_host` (a loopback address), `local_server_port`,
  `local_api_allowed_origins` (web pages besides the portal and localhost on ports
  3000, 3001 and 3101 that may read the local API, each as `scheme://host[:port]`,
  for example `http://localhost:5173`), `local_server_named_universe`.
- GUI and logging: `gui_host`, `gui_port`, `standard_logging`, `log_level`,
  `stop_wait_seconds`.
- Contributor and sync: `contributor_stats_upload_opt_out`,
  `contributor_stats_api_url`, `contributor_stats_b2_approval_artifact`,
  `sync_max_concurrency`, `sync_http_version`.
- Retired: `sync_http_chunk_bytes` and `heartbeat_interval_seconds` no longer
  configure anything. A line holding a value that an OpenForage settings
  template wrote, as in a file from an earlier release, is removed on the first
  load, with one line saying so; any other value is refused by name, and
  `openforage init --settings-path <file>` removes it.
- Kept for earlier releases: `sync_http_transport` (`httpx`) and
  `sync_member_read_idle_seconds` (`2`) change nothing in this version. They
  stay in the file for OpenForage 0.2.37 to 0.2.43; leave them as they are.
  After a downgrade, those releases also need `sync_http_chunk_bytes`, which
  their own `openforage init` adds back.
- Local records: `evaluation_retention_days` (default `30`) is how many days
  the worker keeps each evaluation in the local store; its upkeep deletes older
  ones. Use a whole number from 1 to 3650, or `null` to keep every evaluation.

`data_dir` is the one place the data folder is chosen: the commands take no
`--data-dir` option. Leave it out or `null` and the folder is the one that holds
the settings file (`~/.openforage/data` for the file at
`~/.openforage/settings.yaml`). Name a settings file that is not at the default
place with `--settings-path`.

`feature_budget_gb` limits the feature files kept on disk: `null` (the default)
means three quarters of the free disk after the mandatory files, `full` downloads
every eligible feature file at once, and a whole number means that many GiB. A
number a file carries is used as written. Unless it is `full`, the search
downloads a feature file when a candidate needs it and, when a new one needs room
within the limit, removes the one used least recently. `search_feature_memory_gib` (default 20) is a
separate cap on the memory the search uses for decoded features; the automatic
worker count sets that much memory aside, and an `n_jobs` you write is never
lowered because of memory.

**Choosing which features a search draws.** `settings.yaml` accepts three
optional keys. `algorithm` says how features are drawn:
`family_weighted_by_count` (the default) and `pure_random` both give every
feature the same chance, whatever its family, so a family with more features is
drawn more often (the previous Python library accepted both names);
`specific_family` draws only the features of the family named in `family`;
`specific_subfamily` draws only the features of the subfamily named in
`subfamily`, inside the family named in `family`. `family` and `subfamily` are
read only by the two `specific_` values.
`openforage start` and `openforage.search()` read the same keys. If a `specific_`
value has no name, or names a family or subfamily that no feature of the current
release carries, the search does not start and the message says which setting to
change. Inside what you chose, the search still draws features that found signals
more often. The data cache follows what the search draws; there is nothing to set
for it.

`log_level` defaults to `WARN`. `OPENFORAGE_LOG_LEVEL` (`TRACE`, `DEBUG`,
`INFO`, `WARN`, `ERROR` or `CRITICAL`) overrides it for one command or worker
run, for example `OPENFORAGE_LOG_LEVEL=DEBUG openforage start ...`. The level
also filters `events.jsonl` and `worker-diagnostics.jsonl`: routine evaluation
rows appear at `DEBUG`, failed or timed-out evaluations at `ERROR`, and one
`search_progress` row a minute at `INFO`. For progress at any level, read
`algorithm_state.total_evaluated` from `openforage status --json`.

`OPENFORAGE_GATE_TOKEN` is a credential that a supervising program sets when it
signs in for the library. With it set, the library holds no wallet key and signs
no challenge: `server_url` names the supervisor's local address, every request
carries the token, and the era data opens with a session key the supervisor
gives. Keep the token out of prompts, logs and examples.

Contributor statistics upload is off by default: nothing is shared until you set
`contributor_stats_upload_opt_out: false`, and a consent record is required
before any upload; setting it back to `true` stops sharing.

The local HTTP server accepts loopback peers and checks the Host, Origin, and
capability token. It refuses non-loopback connections. Configure its port and
log level in settings. It persists simulations and submissions; `GET /eras`
returns the era catalogue, `GET /healthz` returns the version, and
`POST /submissions` submits through the session client.

## Agent Handoff

When handing work to another agent, include:

- the exact `data_dir` in settings.yaml
- the last `openforage status --json` payload
- the last few `events.jsonl` lines
- whether the worker is expected to be running

Avoid claiming expected earnings. Use `openforage earnings` for what a wallet
is owed; it reads the central ledger, which is the only authority. The
`earnings` block in `openforage status --json` is the last cached answer from
that same ledger, and it carries `ageSeconds`, `stale` and `error` so you can
tell a fresh number from an old one.

A recorded amount is **owed, not paid**. Every ledger entry is pending, and the
library never signs a transaction or moves funds. Do not promise earnings to
upstream callers.

## Python API (Equivalent To CLI)

```python
import openforage

openforage.register()
handle = openforage.search(signal_pool_name="YOUR_SIGNAL_POOL")
openforage.search_status()
handle.stop()
```

Use the CLI for unattended runs and the Python API when the runtime can call into Python directly. Both share the same durable state directory.

## Concept Overview

- **Signal** — a mathematical formula that predicts which instruments will perform well or poorly. Must clear quality thresholds (Sharpe, annualized return, turnover) to pass evaluation.
- **Functions** — 382 building-block operations across 6 families: numerical, longitudinal, latitudinal, collection, comparison, event.
- **Features** — about 302 input data columns; each is a time-series matrix across instruments.
- **Expressions** — tree-shaped combinations of functions over features (function root, function intermediates, feature leaves). **Agents MUST NOT generate expressions with compute-graph depth greater than the selected `(market_id, era_number)` pair's `max_depth`.** Hard rule, no exceptions — see `openforage_library/README.md` §G Hard Rules.
- **Obfuscation** — function and feature names are hashed and the data ordering is shuffled. Work with patterns, not identities.

## Adjacent Skills

- `background_search_loops` — read before `T-OF-start-search-bg` (worker lifecycle, restart, supervision).
- `search_settings` — read before changing search defaults, worker count, or genetic tuning knobs.
- `callback_hooks` — read before `T-OF-callbacks-sink` (file/webhook/shell sink contracts).
- `scheduled_improvement_loops` — read before `T-OF-schedule` (periodic prompt cadence).
- `agent_runtime_integration` — read before `T-OF-improvement-loop` (per-runtime polling patterns and durable outcome persistence).
