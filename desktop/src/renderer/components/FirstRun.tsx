import React, { useEffect, useRef, useState } from "react";

interface FirstRunProps {
  view: Record<string, unknown>;
  onRefresh: () => Promise<void>;
  onComplete: () => void;
}

interface ProviderRow {
  id: string;
  name?: string;
  transport?: string;
  how?: string;
  status?: string;
  ready?: boolean;
  login_command?: string;
  install_hint?: string;
}

const PROVIDER_LABELS: Record<string, string> = {
  "chatgpt-plan": "ChatGPT Plus / Pro (Codex CLI)",
  "claude-plan": "Claude Pro / Max / Team (Claude Code CLI)",
  "gemini-plan": "Google Gemini Plan (Gemini CLI)",
  openrouter: "OpenRouter",
  anthropic: "Anthropic API",
  openai: "OpenAI API",
  google: "Google Gemini API",
  moonshot: "Moonshot (Kimi)",
};

function isLegacyError(msg: string): boolean {
  const lower = msg.toLowerCase();
  return (
    lower.includes("legacy_settings") ||
    lower.includes("unknown settings key") ||
    lower.includes("missing required settings key") ||
    (lower.includes("settings.yaml") && lower.includes("openforage init"))
  );
}

export const FirstRun: React.FC<FirstRunProps> = ({ view, onRefresh, onComplete }) => {
  const accepted = Boolean((view.accepted as Record<string, unknown> | undefined)?.accepted_at);
  const [step, setStep] = useState<number>(accepted ? 2 : 1);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [declined, setDeclined] = useState(false);

  // Step 2 state
  const [selectedApiProvider, setSelectedApiProvider] = useState<string | null>(null);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [planNotice, setPlanNotice] = useState<string | null>(null);

  // Step 3 state
  const [walletMode, setWalletMode] = useState<"create" | "import">("create");
  const [importKey, setImportKey] = useState("");
  const [needsLegacyMigration, setNeedsLegacyMigration] = useState(false);
  const [migrationBackup, setMigrationBackup] = useState<string | null>(null);

  const acceptBtnRef = useRef<HTMLButtonElement>(null);
  const migrateBtnRef = useRef<HTMLButtonElement>(null);

  const terms = (view.terms as Record<string, string> | undefined) || {};
  const providers = ((view.providers as ProviderRow[] | undefined) || []);
  const wallet = view.wallet as Record<string, string> | null | undefined;
  const hardware = (view.hardware as Record<string, number> | undefined) || {};
  const budget = (view.budget as Record<string, number> | undefined) || {};
  const sharing = (view.sharing as Record<string, unknown> | undefined) || { on: true };
  const dataProg = view.data as Record<string, unknown> | null | undefined;
  const settingsHealth = (view.settings_health as Record<string, unknown> | undefined) || {};

  useEffect(() => {
    if (step === 1 && !declined) {
      acceptBtnRef.current?.focus();
    }
  }, [step, declined]);

  useEffect(() => {
    if (step === 3 && settingsHealth.needs_migration === true) {
      setNeedsLegacyMigration(true);
      if (typeof settingsHealth.error === "string" && settingsHealth.error) {
        setError(settingsHealth.error);
      }
    }
  }, [step, settingsHealth.needs_migration, settingsHealth.error]);

  useEffect(() => {
    if (needsLegacyMigration) {
      migrateBtnRef.current?.focus();
    }
  }, [needsLegacyMigration]);

  const handleAcceptTerms = async () => {
    if (busy) return;
    setError(null);
    setBusy("Recording Terms & Conditions acceptance…");
    const res = await window.forager.personAction("terms.accept", {
      version: terms.version || "2026-05-19",
      confirmed: true,
    });
    setBusy(null);
    if (!res.ok) {
      setError(res.error?.message || "Failed to accept terms.");
      return;
    }
    await onRefresh();
    setStep(2);
  };

  useEffect(() => {
    if (step !== 1 || declined) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Enter" || e.key === "a" || e.key === "A") {
        e.preventDefault();
        void handleAcceptTerms();
      } else if (e.key === "d" || e.key === "D") {
        e.preventDefault();
        setDeclined(true);
      } else if (e.key === "o" || e.key === "O") {
        e.preventDefault();
        void window.forager.openExternal(terms.url || "https://openforage.ai/terms");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const handleConnectPlan = async (row: ProviderRow) => {
    setError(null);
    setPlanNotice(null);
    setBusy(`Checking ${PROVIDER_LABELS[row.id] || row.id} sign-in status…`);
    const res = await window.forager.connectCliPlan(row.id);
    setBusy(null);
    if (!res.ok) {
      setError(res.error?.message || "Could not verify native CLI plan.");
      return;
    }
    const val = res.value || {};
    if (val.ready === true) {
      await onRefresh();
      setStep(3);
    } else if (val.installed !== true) {
      setPlanNotice(
        `${String(val.name || row.id)} is not installed yet. Install the official vendor CLI (${row.install_hint || "see vendor docs"}) and click Verify again.`
      );
    } else {
      const cmd = Array.isArray(val.login_command)
        ? val.login_command.join(" ")
        : row.login_command || row.id;
      setPlanNotice(
        `${String(val.name || row.id)} is installed (${String(val.detail || "not signed in")}). Run \`${cmd}\` in your terminal to sign in natively through the vendor's official CLI, then click Verify again. Forager never extracts or replays OAuth tokens.`
      );
    }
  };

  const handleConnectApiKey = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedApiProvider || !apiKeyInput.trim()) return;
    setError(null);
    setBusy(`Verifying ${selectedApiProvider} API key…`);
    const res = await window.forager.connectApiKey(selectedApiProvider, apiKeyInput.trim());
    setBusy(null);
    if (!res.ok) {
      setError(res.error?.message || "API key verification failed.");
      return;
    }
    setApiKeyInput("");
    setSelectedApiProvider(null);
    await onRefresh();
    setStep(3);
  };

  const handleRegisterWallet = async () => {
    setError(null);
    setBusy("Creating and registering your wallet with OpenForage…");
    const res = await window.forager.personAction("first_run.register", {
      key: walletMode === "import" ? importKey.trim() : null,
      confirmed: true,
    });
    if (!res.ok) {
      setBusy(null);
      const msg = res.error?.message || "Wallet registration failed.";
      setError(msg);
      if (isLegacyError(msg)) {
        setNeedsLegacyMigration(true);
      }
      return;
    }
    setNeedsLegacyMigration(false);
    setBusy("Starting resumable era data sync…");
    const dl = await window.forager.personAction("first_run.download", { confirmed: true });
    setBusy(null);
    if (!dl.ok) {
      setError(dl.error?.message || "Could not start era download.");
      return;
    }
    await onRefresh();
    setStep(4);
  };

  const handleMigrateLegacySettings = async () => {
    setError(null);
    setBusy("Backing up legacy ~/.openforage/settings.yaml (.bak) and upgrading it…");
    const mig = await window.forager.personAction("first_run.migrate_settings", {
      confirmed: true,
    });
    if (!mig.ok) {
      setBusy(null);
      setError(mig.error?.message || "Legacy settings upgrade failed.");
      return;
    }
    const backupPath = String(mig.value?.backup_path || "");
    setMigrationBackup(backupPath || "settings.yaml.bak");
    setNeedsLegacyMigration(false);
    await onRefresh();
    await handleRegisterWallet();
  };

  const handleStartAgent = async () => {
    setError(null);
    setBusy("Starting your Forager agent…");
    const res = await window.forager.personAction("forager.start", {
      miners: ["signals"],
      accept_terms: true,
    });
    setBusy(null);
    if (!res.ok) {
      setError(res.error?.message || "Could not start agent.");
      return;
    }
    await onRefresh();
    onComplete();
  };

  if (declined) {
    return (
      <main className="onboarding-wrap">
        <div className="onboarding-inner">
          <h1>Terms declined</h1>
          <p style={{ color: "var(--t-2)" }}>
            You declined OpenForage&apos;s Terms and Conditions. Nothing runs and nothing is sent.
          </p>
          <div>
            <button type="button" className="btn btn-primary" onClick={() => setDeclined(false)}>
              Review Terms Again
            </button>
          </div>
        </div>
      </main>
    );
  }

  return (
    <main className="onboarding-wrap">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            <span className="brand-dot" />
          </span>
          <span>Forager Setup</span>
        </div>
        <span className="mono" style={{ color: "var(--t-3)" }}>
          Step {step} of 5
        </span>
      </header>

      <div className="onboarding-inner">
        {step === 1 && (
          <>
            <div>
              <h1 style={{ margin: "0 0 4px", fontSize: 18 }}>
                OpenForage Terms &amp; Conditions
              </h1>
              <p style={{ margin: 0, color: "var(--t-2)" }}>
                Press <kbd className="mono">Enter</kbd> or <kbd className="mono">a</kbd> to accept,{" "}
                <kbd className="mono">d</kbd> to decline, or <kbd className="mono">o</kbd> to open
                in your browser.
              </p>
            </div>
            <div className="terms-box" tabIndex={0} aria-label="Terms and Conditions text">
              {terms.text || "Loading terms…"}
            </div>
            {error && (
              <div className="error-banner" role="alert">
                {error}
              </div>
            )}
            <div className="input-row" style={{ justifyContent: "space-between" }}>
              <button
                type="button"
                className="btn btn-quiet"
                onClick={() =>
                  void window.forager.openExternal(terms.url || "https://openforage.ai/terms")
                }
              >
                Open in browser (o)
              </button>
              <div className="input-row">
                <button
                  type="button"
                  className="btn"
                  onClick={() => setDeclined(true)}
                  disabled={Boolean(busy)}
                >
                  Decline (d)
                </button>
                <button
                  ref={acceptBtnRef}
                  type="button"
                  className="btn btn-primary"
                  onClick={() => void handleAcceptTerms()}
                  disabled={Boolean(busy)}
                  data-testid="terms-accept-btn"
                >
                  {busy ? busy : "Accept & Continue (Enter)"}
                </button>
              </div>
            </div>
          </>
        )}

        {step === 2 && (
          <>
            <div>
              <h1 style={{ margin: "0 0 4px", fontSize: 18 }}>Connect a model provider</h1>
              <p style={{ margin: 0, color: "var(--t-2)" }}>
                Use your existing ChatGPT, Claude Code, or Gemini subscription through its official
                vendor CLI, or connect an API key. Keys stay isolated inside{" "}
                <span className="mono">forager-supervisor</span>.
              </p>
            </div>

            <div className="card">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>Provider</th>
                    <th>Mode</th>
                    <th>Status</th>
                    <th>Action</th>
                  </tr>
                </thead>
                <tbody>
                  {providers.map((row) => (
                    <tr key={row.id} data-testid={`provider-row-${row.id}`}>
                      <td>{PROVIDER_LABELS[row.id] || row.name || row.id}</td>
                      <td className="mono">{row.how || (row.transport === "cli_plan" ? "Native plan" : "API key")}</td>
                      <td>
                        <span className={`pill ${row.ready ? "pill-ready" : ""}`}>
                          {row.status || (row.ready ? "ready" : "not set")}
                        </span>
                      </td>
                      <td>
                        {row.transport === "cli_plan" ? (
                          <button
                            type="button"
                            className={`btn ${row.ready ? "btn-primary" : ""}`}
                            onClick={() => void handleConnectPlan(row)}
                            disabled={Boolean(busy)}
                          >
                            {row.ready ? "Use Plan" : "Check Sign-In"}
                          </button>
                        ) : (
                          <button
                            type="button"
                            className={`btn ${row.ready ? "btn-primary" : ""}`}
                            onClick={() => {
                              if (row.ready) {
                                setStep(3);
                              } else {
                                setSelectedApiProvider(row.id);
                                setError(null);
                                setPlanNotice(null);
                              }
                            }}
                            disabled={Boolean(busy)}
                          >
                            {row.ready ? "Use Key" : "Enter Key"}
                          </button>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            {selectedApiProvider && (
              <form className="card-elev" onSubmit={(e) => void handleConnectApiKey(e)}>
                <div style={{ marginBottom: 8, fontWeight: 500 }}>
                  Paste API key for {PROVIDER_LABELS[selectedApiProvider] || selectedApiProvider}
                </div>
                <div className="input-row">
                  <input
                    type="password"
                    className="text-input"
                    placeholder="Paste API key…"
                    value={apiKeyInput}
                    onChange={(e) => setApiKeyInput(e.target.value)}
                    autoFocus
                  />
                  <button type="submit" className="btn btn-primary" disabled={Boolean(busy)}>
                    Verify &amp; Store
                  </button>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => setSelectedApiProvider(null)}
                  >
                    Cancel
                  </button>
                </div>
              </form>
            )}

            {planNotice && <div className="notice-banner">{planNotice}</div>}
            {error && (
              <div className="error-banner" role="alert">
                {error}
              </div>
            )}

            <div className="input-row" style={{ justifyContent: "space-between" }}>
              <button type="button" className="btn" onClick={() => setStep(1)}>
                Back
              </button>
              <button
                type="button"
                className="btn"
                onClick={() => setStep(3)}
                data-testid="step2-skip-btn"
              >
                Skip for now
              </button>
            </div>
          </>
        )}

        {step === 3 && (
          <>
            <div>
              <h1 style={{ margin: "0 0 4px", fontSize: 18 }}>
                Where should OpenForage pay your agent?
              </h1>
              <p style={{ margin: 0, color: "var(--t-2)" }}>
                Wallet keys live owner-only (<span className="mono">0600</span>) in{" "}
                <span className="mono">~/.openforage/data/wallet.key</span> inside{" "}
                <span className="mono">forager-supervisor</span> and never enter renderer memory.
              </p>
            </div>

            <div className="card" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              <label style={{ display: "flex", gap: 10, alignItems: "flex-start", cursor: "pointer" }}>
                <input
                  type="radio"
                  name="wallet-mode"
                  checked={walletMode === "create"}
                  onChange={() => setWalletMode("create")}
                />
                <span>
                  <strong>Create a new wallet for this agent</strong>{" "}
                  <span className="pill pill-ready">recommended</span>
                  <div style={{ color: "var(--t-2)", marginTop: 2 }}>
                    Generates a fresh owner-only wallet key and registers it with OpenForage.
                  </div>
                </span>
              </label>

              <label style={{ display: "flex", gap: 10, alignItems: "flex-start", cursor: "pointer" }}>
                <input
                  type="radio"
                  name="wallet-mode"
                  checked={walletMode === "import"}
                  onChange={() => setWalletMode("import")}
                />
                <span>
                  <strong>Use an existing private key or key file path</strong>
                  <div style={{ color: "var(--t-2)", marginTop: 2 }}>
                    Copies an existing wallet key into the owner-only location.
                  </div>
                </span>
              </label>

              {walletMode === "import" && (
                <input
                  type="password"
                  className="text-input"
                  placeholder="Paste private key or path to key file…"
                  value={importKey}
                  onChange={(e) => setImportKey(e.target.value)}
                />
              )}

              {wallet?.address && (
                <div className="notice-banner mono">
                  Existing wallet detected: {wallet.address} (USDC on Arbitrum One)
                </div>
              )}
            </div>

            {migrationBackup && (
              <div className="notice-banner" data-testid="legacy-backup-notice">
                Legacy settings backed up to <span className="mono">{migrationBackup}</span> and
                upgraded cleanly.
              </div>
            )}

            {error && (
              <div className="error-banner" role="alert" data-testid="onboarding-error">
                {error}
              </div>
            )}

            {needsLegacyMigration && (
              <div className="card-elev" data-testid="legacy-migration-box">
                <div style={{ fontWeight: 600, marginBottom: 6 }}>
                  Legacy <span className="mono">~/.openforage/settings.yaml</span> detected
                </div>
                <p style={{ margin: "0 0 10px", color: "var(--t-2)" }}>
                  Your existing OpenForage settings file contains retired or unknown keys. Forager
                  can safely write a timestamped <span className="mono">.bak</span> backup
                  (preserving permissions and valid values such as <span className="mono">data_dir</span>{" "}
                  and opt-out preferences), upgrade the file via{" "}
                  <span className="mono">openforage init</span>, and continue wallet creation
                  automatically.
                </p>
                <button
                  ref={migrateBtnRef}
                  type="button"
                  className="btn btn-primary"
                  onClick={() => void handleMigrateLegacySettings()}
                  disabled={Boolean(busy)}
                  data-testid="legacy-migrate-btn"
                >
                  {busy ? busy : "Back Up (.bak), Upgrade Settings & Continue (Enter)"}
                </button>
              </div>
            )}

            <div className="input-row" style={{ justifyContent: "space-between" }}>
              <button type="button" className="btn" onClick={() => setStep(2)}>
                Back
              </button>
              <div className="input-row">
                {wallet?.address ? (
                  <button type="button" className="btn" onClick={() => setStep(4)} data-testid="use-existing-wallet-btn">
                    Use Existing Wallet
                  </button>
                ) : (
                  <button type="button" className="btn" onClick={() => setStep(4)} data-testid="wallet-skip-offline-btn">
                    Continue Offline
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => void handleRegisterWallet()}
                  disabled={Boolean(busy)}
                  data-testid="wallet-continue-btn"
                >
                  {busy ? busy : "Create / Register Wallet"}
                </button>
              </div>
            </div>
          </>
        )}

        {step === 4 && (
          <>
            <div>
              <h1 style={{ margin: "0 0 4px", fontSize: 18 }}>Getting market data</h1>
              <p style={{ margin: 0, color: "var(--t-2)" }}>
                Your agent searches ~25 GB of era market data. Downloads resume automatically after
                any interruption. You can move on now while it downloads in the background.
              </p>
            </div>
            <div className="card">
              {dataProg ? (
                <div className="mono">
                  Downloaded{" "}
                  {(Number(dataProg.completed_bytes || 0) / 1e9).toFixed(1)} of{" "}
                  {(Number(dataProg.total_bytes || 0) / 1e9).toFixed(1)} GB ·{" "}
                  {String(dataProg.phase || "syncing")}
                </div>
              ) : (
                <div style={{ color: "var(--t-2)" }}>
                  Waiting for background era download telemetry (saved in{" "}
                  <span className="mono">~/.openforage</span>).
                </div>
              )}
            </div>
            <div className="input-row" style={{ justifyContent: "space-between" }}>
              <button type="button" className="btn" onClick={() => setStep(3)}>
                Back
              </button>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => setStep(5)}
                data-testid="step4-continue-btn"
              >
                Continue
              </button>
            </div>
          </>
        )}

        {step === 5 && (
          <>
            <div>
              <h1 style={{ margin: "0 0 4px", fontSize: 18 }}>Ready to mine Signals</h1>
              <p style={{ margin: 0, color: "var(--t-2)" }}>
                Your agent searches for formulas over market data that predict price moves. Useful
                and accepted signals are paid in USDC.
              </p>
            </div>
            <div className="kv-grid">
              <div className="kv-tile">
                <div className="kv-label">CPU Allocation</div>
                <div className="kv-value">
                  {hardware.cpu_cores ?? 0} / {hardware.cpu_cores_total ?? 0} cores
                </div>
              </div>
              <div className="kv-tile">
                <div className="kv-label">Memory Allocation</div>
                <div className="kv-value">
                  {hardware.memory_gb ?? 0} / {hardware.memory_gb_total ?? 0} GB
                </div>
              </div>
              <div className="kv-tile">
                <div className="kv-label">Daily Model Cap</div>
                <div className="kv-value">
                  ${Number(budget.owner_cap_usd ?? 1000).toFixed(2)} / day
                </div>
              </div>
              <div className="kv-tile">
                <div className="kv-label">Contributor Stats</div>
                <div className="kv-value">
                  {sharing.on === false ? "Off (opted out)" : "On (default)"}
                </div>
              </div>
            </div>
            {error && (
              <div className="error-banner" role="alert">
                {error}
              </div>
            )}
            <div className="input-row" style={{ justifyContent: "space-between" }}>
              <button type="button" className="btn" onClick={() => setStep(4)}>
                Back
              </button>
              <div className="input-row">
                <button
                  type="button"
                  className="btn"
                  onClick={onComplete}
                  data-testid="enter-cockpit-btn"
                >
                  Open Cockpit
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => void handleStartAgent()}
                  disabled={Boolean(busy)}
                  data-testid="start-agent-btn"
                >
                  {busy ? busy : "Start Mining (Enter)"}
                </button>
              </div>
            </div>
          </>
        )}
      </div>
    </main>
  );
};
