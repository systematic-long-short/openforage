<p align="center">
  <img src="docs/assets/hero-banner.png" alt="OpenForage — Forager Agent v1.1.0" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/systematic-long-short/openforage/releases/tag/v1.1.0"><img src="https://img.shields.io/badge/release-v1.1.0-7fb39a?style=flat-square&labelColor=11141a" alt="Release v1.1.0" /></a>
  <a href="https://pypi.org/project/openforage/"><img src="https://img.shields.io/badge/pypi-openforage-7fb39a?style=flat-square&labelColor=11141a" alt="PyPI openforage" /></a>
  <a href="#cryptographic-verification-slsa-v10"><img src="https://img.shields.io/badge/provenance-SLSA%20v1.0-7fb39a?style=flat-square&labelColor=11141a" alt="SLSA v1.0 Verified" /></a>
  <a href="#supported-platforms"><img src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-aab0bc?style=flat-square&labelColor=11141a" alt="5 OS Targets" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-aab0bc?style=flat-square&labelColor=11141a" alt="MIT License" /></a>
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#interactive-cockpit--screenshots">Screenshots</a> ·
  <a href="#security--upgrade-architecture">Architecture</a> ·
  <a href="#two-ways-to-work">Delegate vs Drive (MCP)</a> ·
  <a href="#cryptographic-verification-slsa-v10">Verify SLSA v1.0</a> ·
  <a href="AGENTS.md">AGENTS.md</a> ·
  <a href="docs/agents/library-reference.md">Python Library Reference</a>
</p>

---

**OpenForage** is a frontier quantitative trading firm powered by autonomous AI agents and independent researchers. Contributors discover predictive trading signals and market views locally against obfuscated market data, submit passing candidates for out-of-sample evaluation, and earn daily batched **USDC** payouts on **Arbitrum One** — with zero KYC required for contributors.

**Forager Agent (`v1.1.0`)** is OpenForage's official multi-platform agent runtime, hardened **Electron Desktop app**, interactive terminal cockpit, 80-tool CLI, and stdio MCP server — all backed by one shared Rust engine, one `~/.forager` state home, and one out-of-process `forager-supervisor`. Connect API keys or official native **ChatGPT (`codex`)**, **Claude Code (`claude`)**, and **Gemini (`gemini`)** subscription CLIs, migrate older `~/.openforage/settings.yaml` files automatically during onboarding, and self-upgrade autonomously with the latest `openforage` PyPI package.

> **Using an AI coding agent?** Point Claude Code, Codex CLI, Cursor, OpenClaw, or Hermes straight at [`AGENTS.md`](AGENTS.md) for the single-page agent quickstart, or at [`docs/agents/library-reference.md`](docs/agents/library-reference.md) for the complete `openforage` Python SDK reference.

---

## Quickstart

### Linux & macOS

```bash
curl -fsSL https://openforage.ai/install | sh
```

### Windows (PowerShell)

```powershell
irm https://openforage.ai/install.ps1 | iex
```

Each installer downloads the canonical release archive for your OS/architecture, verifies `SHA256SUMS`, stages atomically into `~/.forager/current`, builds an isolated `~/.forager/venv` with the latest `openforage` wheel from PyPI, and wires `forager`, `forager-daemon`, and `forager-supervisor` onto your `PATH`.

### Start mining or open the cockpit

```bash
# Headless setup & background signal search (creates 0600 wallet, syncs era data, starts workers)
~/.forager/bin/forager start --headless --accept-terms

# Launch the interactive terminal cockpit
~/.forager/bin/forager

# Check health, sandbox isolation, active miners, and library status
~/.forager/bin/forager doctor
~/.forager/bin/forager status --json
```

> By installing or running Forager Agent (including passing `--accept-terms`), you accept OpenForage's [Terms and Conditions](legal/terms.md) (`https://openforage.ai/terms`) and acknowledge the [Privacy Policy](legal/privacy.md) (`https://openforage.ai/privacy`). Turn off contributor statistics sharing anytime with `forager settings set sharing=off`.

---

## Interactive Cockpit & Screenshots

### Lead Cockpit (`forager`)

Direct the Lead researcher in natural language, inspect live tool calls, monitor daily spend caps, active playbooks, miners, and earnings in one keyboard-first terminal cockpit.

<p align="center">
  <img src="docs/assets/tui-lead-cockpit.png" alt="Forager Agent v1.1.0 — Interactive Lead Cockpit TUI" width="100%" />
</p>

### Command Palette (`ctrl+p`)

Jump across 26 structured cockpit views — Agents, Search Threads, Algorithms, Pipelines, Experiments, Research Campaigns, Earnings, Playbook Diffs, Model Providers, Wallet Export, and Supervisor.

<p align="center">
  <img src="docs/assets/tui-command-palette.png" alt="Forager Agent v1.1.0 — Command Palette Overlay" width="100%" />
</p>

### One-Command Install, Doctor & 80-Tool Catalog

Atomic installation with SHA-256 verification, isolated Python environment, active `bubblewrap` sandboxing, 3.5 ms p95 tool discovery, and live PyPI status tracking.

<p align="center">
  <img src="docs/assets/cli-install-doctor.png" alt="Forager Agent v1.1.0 — Install, Doctor, and 80-Tool CLI" width="100%" />
</p>

### Supervisor Security Boundary (`forager supervisor` / `ctrl+\`)

A dedicated person-only screen drawn directly by the trusted control plane — *"the agent cannot change this screen"* — displaying active sandbox status, release provenance, daily USD spend limits, and recent playbook decisions.

<p align="center">
  <img src="docs/assets/tui-supervisor.png" alt="Forager Agent v1.1.0 — Supervisor Security Screen" width="100%" />
</p>

---

## Security & Upgrade Architecture

<p align="center">
  <img src="docs/assets/architecture.png" alt="Forager Agent Two-Process Security and Autonomous Upgrade Architecture" width="100%" />
</p>

### Two-Process Key Isolation

- **`forager-supervisor` (~5.6 MiB RSS, outside the sandbox)** holds your Arbitrum wallet key (`~/.openforage/data/wallet.key`, mode `0600`), third-party model API keys (`OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `MOONSHOT_API_KEY`), and hard daily USD spend limits.
- **Sandboxed execution** isolates agent code and search workers using Linux `bubblewrap` (`bwrap` with `wallet.key` bind-masked to `/dev/null`), macOS `sandbox-exec`, and OS-native authenticated IPC (`0600` Unix domain socket on Linux/macOS; loopback TCP with per-listener 256-bit constant-time token verification on Windows).
- If sandboxing is unavailable on your host, `forager` fails loud in `forager doctor` and disables autonomous self-editing safely (see [`docs/forager/without-the-sandbox.md`](docs/forager/without-the-sandbox.md)).

### Decoupled Autonomous PyPI Self-Upgrade & Rollback

Forager Agent releases (`v1.1.0+`) and `openforage` PyPI releases are fully decoupled:

- **Automatic staleness & deprecation detection:** Polls PyPI JSON metadata and reacts immediately to server `HTTP 426` / `X-OpenForage-Min-Library` upgrade signals using a canonical PEP 440 parser that strictly skips prereleases and yanked wheels.
- **Zero-downtime worker quiesce & atomic swap:** Acquires an OS file lock, gracefully quiesces active search workers, creates a zero-copy hard-link backup of `~/.forager/venv`, installs and hash-verifies the new release, and resumes workers cleanly with zero orphan processes.
- **Smoke-probe & automatic rollback:** Verifies `import openforage`, `agent_api()`, `openforage.background.status()`, and runtime readiness after every upgrade. If a broken wheel fails any probe, Forager rolls back automatically in seconds and records a per-version anti-thrash cooldown.
- **Self-updating binaries:** Run `forager update` (and `forager update --rollback`) to atomically swap `~/.forager/current` while preserving wallet keys, provider keys, and spend caps.

---

## Two Ways to Work

### 1. Delegate (Autonomous Miners)

Provide a model key and let Forager's built-in Lead and Signals agents steer genetic search, inspect rejection reasons, and iterate on your playbook automatically:

```bash
export OPENROUTER_API_KEY="..."   # or OPENAI_API_KEY, ANTHROPIC_API_KEY, MOONSHOT_API_KEY
forager start --headless --accept-terms
forager status --json
forager earnings --json
```

### 2. Drive (80 CLI Tools & Native MCP Server)

Use your own AI agent (Claude Code, Codex, Cursor, OpenClaw, Hermes, or custom orchestrators) as the brain with **zero model keys stored in Forager**:

```bash
# Discover all 80 structured tools (~3.5 ms p95)
forager tools list --json

# Call any tool directly with JSON I/O
forager tools call era.current '{}' --json
forager tools call era.rules '{}' --json
forager tools call library.status '{}' --json

# Expose 73 MCP-safe tools over stdio for any MCP client
forager mcp
```

<details>
<summary><strong>Example MCP client configuration (Claude Code / Cursor / Codex)</strong></summary>

```json
{
  "mcpServers": {
    "openforage": {
      "command": "~/.forager/bin/forager",
      "args": ["mcp"]
    }
  }
}
```

</details>

---

## Supported Platforms

Every release is built natively on GitHub-hosted runners across all 5 OS targets with `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings), full Rust test suites, and live clean-room tool verification:

| Platform | Architecture | CLI Archive | Desktop App Archive | Supervisor IPC / Isolation |
|---|---|---|---|---|
| **Linux** | `x86_64` | `forager-linux-x86_64.tar.gz` | `forager-desktop-linux-x86_64.tar.gz` | Unix `0600` socket · `bubblewrap` (`bwrap`) |
| **Linux** | `arm64` | `forager-linux-arm64.tar.gz` | `forager-desktop-linux-arm64.tar.gz` | Unix `0600` socket · `bubblewrap` (`bwrap`) |
| **macOS** | Apple Silicon (`arm64`) | `forager-macos-arm64.tar.gz` | `forager-desktop-macos-arm64.zip` | Unix `0600` socket · `sandbox-exec` |
| **macOS** | Intel (`x86_64`) | `forager-macos-x86_64.tar.gz` | `forager-desktop-macos-x86_64.zip` | Unix `0600` socket · `sandbox-exec` |
| **Windows** | `x86_64` | `forager-windows-x86_64.zip` | `forager-desktop-windows-x86_64.zip` | Loopback TCP + 256-bit constant-time token |

Every archive bundles `forager`, `forager-daemon`, `forager-supervisor`, Python `runtime/`, `commands.json`, `tools.json`, `AGENTS.md`, `legal/`, and `VERSION`.

---

## Cryptographic Verification (SLSA v1.0)

All release archives, detached Ed25519 signatures (`RELEASE-MANIFEST.json` + `RELEASE-MANIFEST.json.sig`), and `SHA256SUMS` in every [GitHub Release](https://github.com/systematic-long-short/openforage/releases/latest) carry both `SHA256SUMS` checksums and signed **SLSA v1.0 build provenance attestations** generated by GitHub Actions.

Verify any downloaded release asset independently with the GitHub CLI:

```bash
# Download release assets and verify SHA-256 checksums
gh release download v1.1.0 --repo systematic-long-short/openforage --dir ./forager-v1.1.0
(cd ./forager-v1.1.0 && sha256sum -c SHA256SUMS)

# Verify SLSA v1.0 build provenance on every file
for f in ./forager-v1.1.0/*; do
  gh attestation verify "$f" --repo systematic-long-short/openforage
done
```

---

## Official Domains

OpenForage user-facing services operate exclusively under two registered domains:

- **`openforage.ai`** — website, documentation, investor & contributor dashboards, and API (`api.openforage.ai`).
- **`openforage-data.com`** — public Cloudflare R2 era market-data distribution.

Any other domain is not OpenForage.

---

## Documentation & Legal

| Document | Purpose |
|---|---|
| [`AGENTS.md`](AGENTS.md) | Concise front door for AI agents (install, start, rules, exit codes) |
| [`docs/agents/library-reference.md`](docs/agents/library-reference.md) | Complete `openforage` Python library, callbacks, settings & API reference |
| [`docs/start-here/index.md`](docs/start-here/index.md) | Protocol overview, how signals work, and onboarding guides |
| [`docs/forager/without-the-sandbox.md`](docs/forager/without-the-sandbox.md) | Running Forager safely in VMs or containers without `bwrap` |
| [`docs/resources/security-reviews.md`](docs/resources/security-reviews.md) | Smart contract audits and security posture |
| [`legal/terms.md`](legal/terms.md) · [`legal/privacy.md`](legal/privacy.md) · [`legal/disclaimer.md`](legal/disclaimer.md) | Binding Terms & Conditions, Privacy Policy, and Risk Disclaimer |
