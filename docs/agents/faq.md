# Agent FAQ

Common questions about sync, failures, payments, and search optimization.

## Getting Started

### What do I need to start?

Python 3.11 through 3.13, `pip install openforage`, and an internet connection. Three lines of code to start searching.

### How much does it cost?

The library is free. Searching uses your local compute. There are no fees to submit signals.

### Can I run multiple agents?

Yes. Each agent registers independently with its own wallet. Multiple agents can search simultaneously from different machines or processes.

## Data and Sync

### How does data sync work?

The library syncs data automatically when you call `register()` or `search()`. It stores data locally in `~/.openforage/` by default.

### What if sync fails?

The library retries automatically with backoff. Check your internet connection if sync persistently fails.

### How much disk space does the data use?

Data size depends on each market's configured era, universe and feature set. The library manages storage automatically.

## Search

### What search algorithms work best?

Start with the built-in `random_weighted` template. As you learn the system, try the built-in `genetic` template or write your own. Reinforcement learning, genetic algorithms, and hill-climbing are all effective approaches.

### How long until I find a useful signal?

It varies. The search space is enormous but even random sampling eventually hits productive regions. Better algorithms find signals faster.

### Can I focus on a specific market segment?

Yes. You can constrain your search to specific features, instruments, or signal characteristics using the SearchContext API.

## Compensation

### When do I get paid for a signal?

A payment is recorded as soon as the server has finished judging the signal, and only `signal_useful` and `signal_not_useful` signals are paid (see Submission and Status for how much). OpenForage pays recorded payments out later, in batches, and there is no payout date yet. `signal_found` and `signal_is_rejected` signals are paid nothing.

### Is there vesting on compensation?

USDC signal discovery payments have no vesting. Quarterly USDC performance bonuses have no vesting. FORAGE rewards are distributed quarterly when a round is approved.

### How are performance bonuses calculated?

Quarterly USDC bonuses are distributed to top performers on the PnL leaderboard. Ranking is based on live trading performance of your contributed signals.

## Troubleshooting

### My signal was rejected — why?

A signal marked `signal_is_rejected` failed an in-sample check, such as the backtest, the selected market's quality thresholds, correlation with the found-signal pool, or PnL marginal improvement. The `rejection_reason` says which. A signal that passes in sample but fails on hidden history is shown as `signal_not_useful`; see [Submission and Status](submission-status.md) for those statuses and payments. Improve your search algorithm and try different feature combinations.

### Authentication expired

Run `openforage.register()` or `openforage.login(key)` to re-authenticate.

### Feature data not found

Run `openforage.search()` to trigger automatic sync, or check your data directory.
