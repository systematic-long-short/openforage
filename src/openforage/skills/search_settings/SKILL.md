---
name: search-settings
description: Use this whenever an agent needs to read, change, or explain the OpenForage settings that shape a search - settings.yaml, default_algorithm, n_jobs, process_worker_memory_gib, process_priority, the genetic knobs, feature_budget_gb and search_feature_memory_gib - or to run a reproducible search, or to read search history with get_search_stats, get_suggestions and get_yield_analysis.
---

# Search settings

One settings file holds every setting: `~/.openforage/settings.yaml`, or the
file named with `--settings-path` or `OPENFORAGE_SETTINGS_PATH`. `register`,
`start` and `init` create it from the ordered template when it is missing. An
existing file keeps your values; new template fields are added and removed ones
are pruned. `data_dir` is the one place the data folder is chosen; the commands
have no `--data-dir` and no `--invite-code`.

## Defaults

| Key | Default | What it does |
|---|---|---|
| `default_algorithm` | `genetic` | `genetic`, `random_weighted`, or the path of a readable `.py` file. A custom file runs only inside your own script with `openforage.search()`; `openforage start` refuses it. |
| `n_jobs` | `null` | Evaluation processes. `null` picks as many as memory and CPU cores allow (at least 1). A number you set is never lowered by memory, only capped at the core count; if not even one process fits, the search is refused with `OUT_OF_MEMORY`. |
| `batch_size` | 100 | Candidates in one batch. |
| `process_worker_memory_gib` | 4.0 | Memory one evaluation process may use. A candidate that outgrows it is recorded as a failed evaluation and the search goes on. |
| `process_priority` | `normal` (`0` in the template) | `normal`, `below_normal` or `idle` (or 0, 1, 2). It lowers the evaluation processes only. |
| `restart_threshold` | 5 | Generations in a row without a better score before the genetic search restarts its population. |
| `elite_fraction` | 0.2 | Share of the best candidates that may become parents; above 0, at most 1. |
| `diversity_weight` | 1.5 | How much a score drops for correlation with the found-signal pool; 0 turns it off. |
| `parsimony_weight` | 0.05 | How much a score drops for each node of the formula. |
| `operator_rates` | crossover 0.45, point_mutation 0.25, subtree_mutation 0.2, hoist_mutation 0.1 | Relative chances of the four ways to breed a child. |
| `algorithm` | `family_weighted_by_count` | Which features a search draws: `family_weighted_by_count` and `pure_random` (both give every feature the same chance, so a family with more features is drawn more often), `specific_family` (only the family named in `family`) or `specific_subfamily` (only the subfamily named in `subfamily`, inside `family`). Read by `openforage start` and `openforage.search()` alike. |
| `family` | none | The family that `specific_family` and `specific_subfamily` draw from. A `specific_` value with no name, or with a name no feature of the release carries, stops the search before it starts and says which setting to change. |
| `subfamily` | none | The subfamily that `specific_subfamily` draws from. |
| `feature_budget_gb` | `null` | Disk budget for feature files: `null` is three quarters of the free disk after the mandatory files, `full` is every eligible feature, a whole number is that many GiB. |
| `search_feature_memory_gib` | 20 | Memory a search may use for decoded features. It is not the disk budget. |
| `contributor_stats_upload_opt_out` | `true` | Contributor statistics are not shared; set `false` to opt in, and they are shared once the signed approval verifies. |
| `local_server_sync_backtest` | `false` | `true` makes the local API (`python -m openforage.local_server`) answer `POST /sims` only when the simulation has finished; `false` answers at once with its `sim_id`. |
| `gui_demo_mode` | `false` | Accepted so that a settings file from an earlier version loads unchanged; nothing reads it in this version. |
| `local_server_full_validation` | `false` | Accepted so that a settings file from an earlier version loads unchanged; nothing reads it in this version. |
| `local_server_postgres_max_pool_size` | 10 | Accepted so that a settings file from an earlier version loads unchanged; nothing reads it in this version. |

`feature_budget_gb` limits the feature files kept on disk. The first sync
downloads the mandatory files only; the search fetches a feature when a
candidate first needs it and, when a new one needs room within the budget,
removes the one used longest ago (not in the last 15 minutes). A budget the disk
cannot hold is refused before the first byte. `rotation_frequency` does nothing:
`init`, `start` and `sync` tell you once that the line can go.

## Settings file

Create the file with `openforage init`, then edit `~/.openforage/settings.yaml`,
or give another file to a command with `--settings-path` or to the Python API:

```python
import openforage

openforage.register()
handle = openforage.search(settings_path="~/.openforage/settings.yaml")
```

Example:

```yaml
default_algorithm: genetic
n_jobs: 2
batch_size: 100
process_priority: normal
process_worker_memory_gib: 4.0
restart_threshold: 5
elite_fraction: 0.20
diversity_weight: 1.50
parsimony_weight: 0.05
operator_rates:
  crossover: 0.45
  point_mutation: 0.25
  subtree_mutation: 0.20
  hoist_mutation: 0.10
```

## Safety rules

- The worker reads the genetic and worker settings when it starts. After a
  change run `openforage stop`, then `openforage start`. `search_feature_memory_gib`
  is read when a search prepares its data, so it applies at the next search.
- A value outside its limits is refused with a message such as
  `invalid elite_fraction: expected a fraction in (0, 1]`; the file is not
  rewritten by the refusal. `configure()` saves every option it accepts, or
  refuses it by name and leaves the file as it was.
- Change one setting at a time, by a small step, so the history shows what that
  one change did. When the search cannot evaluate (paused, waiting or stopped),
  change nothing: nothing could be measured.
- A reproducible run is the same file: keep `data_dir`, `market_id`,
  `era_number`, `n_jobs`, `default_algorithm`, `process_worker_memory_gib` and the
  genetic knobs together. `seed` makes the search repeat itself: the same seed,
  release and settings give the same candidates, and `seed: null` draws a new
  seed each run. `rotation_seed` and `rotation_frequency` belong to the feature
  rotation and stay as they are.
- Do not call `delete_evaluations`, `delete_failed_evaluations` or `get_db_info`
  while `openforage.search()` runs in the same process: they refuse with
  `Cannot delete evaluations while a search is running. Call handle.stop() first.`
- Do not open the library's SQLite store, `tracking.db` in the data folder, with a
  second SQLite library such as Python's `sqlite3` in the same process as the
  library. When that library closes the file it drops the locks the library holds,
  so later writes can be lost and a `tracking.db-wal` file can be left behind.
  Read the history with the analytics calls, or open the file from a separate
  process.

## Reading the history

`get_search_stats` defaults to `min_sample_size=100`, so a group needs at
least 100 lifetime evaluations to appear in the returned table: a
`composite_score` comparison below that count returns zero rows for the group.
Pass a lower `min_sample_size` to inspect a smaller group.

`get_search_stats` and `get_suggestions` group rows by `aggregate_by`. The
default is the paired key `FUNCTION_SUBFAMILY_FEATURE_SUBFAMILY`: a group is
the exact combination of a function subfamily and a feature subfamily an
expression uses, so a group needs many more evaluations to reach
`min_sample_size` and the default table can be empty early in a run. In the
first hour pass `aggregate_by="FUNCTION_FAMILY"`: each evaluation counts toward
every function family its expression uses, so the groups fill quickly.
`FUNCTION_SUBFAMILY`, `FUNCTION`, `FEATURE_FAMILY`, `FEATURE_SUBFAMILY` and
`FEATURE` work the same way on their own level; the other paired keys, such as
`FUNCTION_FAMILY_FEATURE_FAMILY`, group by the exact combination of their two
levels. `openforage.get_available_groupings()` lists all sixteen keys (`NONE`
does not group), and each works as the `AggregateBy` member or as its name in
text.

`get_yield_analysis` compares the yield of the last `recent_window_minutes`
of evaluations with the yield of the evaluations before them. The default is
360 minutes; `recent_window_minutes=None` takes a quarter of the run so far (at
least 10 and at most 360 minutes). `yield_trend` reads `insufficient_data`
until both parts hold at least 10 evaluations, then `improving`, `stable` or
`declining` (`trend` is a copy of it for this release only).
