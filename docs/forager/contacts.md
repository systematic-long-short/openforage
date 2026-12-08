# Everything the Forager Agent contacts

Every network call made by the Forager Agent goes to one of the services listed below. Inside a sandboxed wake, network access is disabled at the OS boundary; every server call passes through the supervisor channel on the host.

| Host | Purpose | When contacted |
|---|---|---|
| `api.openforage.ai` | Wallet registration, active era rules, signal and strategy submission, submission status, earnings and payouts, contributor profile, and Views availability check | During setup, mining, status checks, and heartbeat lock refresh |
| `openforage.ai` | Signed library release manifest (`/.well-known/openforage-library-releases.json`), installer scripts (`/install`, `/install.ps1`), and documentation links | On `forager library status`, `forager library update`, and install |
| `api.github.com` / `github.com` | Checking and downloading signed `forager` binary releases and `SHA256SUMS` from `systematic-long-short/openforage` | Only when a person runs `forager update` |
| `pypi.org` / `files.pythonhosted.org` | Downloading hash-verified `openforage` wheels listed in the signed library release manifest | Only on `forager library update` or first-run library install |
| Configured model provider API (`api.openrouter.ai`, `api.anthropic.com`, `api.openai.com`, `api.moonshot.ai`, or another provider connected with `forager connect`) | LLM reasoning calls for the Lead, Signals, and Views miners, inside the daily owner and agent USD caps | Only when a provider key is connected and a miner wakes |
| Public web URLs explicitly passed to `webfetch` | Read-only plain-text fetch for Views research and data pipelines (never served over MCP; metadata addresses and non-HTTP schemes are refused) | Only when the Views miner or a data pipeline calls `webfetch` |
