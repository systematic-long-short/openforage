import React, { useState } from "react";
import type { CliPathStatus, PanelSpec } from "../../shared/types";

interface StructuredPanelProps {
  panel: PanelSpec;
  data: Record<string, unknown> | null;
  error: string | null;
  loading: boolean;
  cliPath: CliPathStatus | null;
  onRefresh: () => void;
  onRunTool: (name: string, args?: Record<string, unknown>) => Promise<void>;
  onPersonAction: (name: string, args?: Record<string, unknown>) => Promise<void>;
  onConnectApiKey: (provider: string, key: string) => Promise<void>;
  onConnectCliPlan: (provider: string) => Promise<void>;
  onInstallCliPath: () => Promise<void>;
  onOpenExternal: (url: string) => void;
  onInspectWhy: (query: string) => void;
  onInspectThread: (id: string) => void;
}

const HELP_ROWS = [
  ["Cmd/Ctrl+P", "Open Command Palette (26 commands)"],
  ["Tab / Shift+Tab", "Cycle Lead, Signals, and Views workspaces"],
  ["Esc", "Return from a structured panel to the active workspace"],
  ["/playbook, /playbook diff", "Inspect playbooks and latest Signals diff"],
  ["/threads, /threads inspect <id>", "Inspect and scale local search threads"],
  ["/algorithms, /experiments, /campaign", "Manage forked algorithms, judged trials, and campaigns"],
  ["/earnings, /progress, /why <id>", "Track payouts, daily progress, and rejection reasons"],
  ["/connect, /models, /budget, /settings", "Manage native CLI plans, API keys, caps, and sharing"],
  ["/supervisor, /rules, /wallet export", "Person-only controls isolated from sandboxed agents"],
];

export const StructuredPanel: React.FC<StructuredPanelProps> = ({
  panel,
  data,
  error,
  loading,
  cliPath,
  onRefresh,
  onRunTool,
  onPersonAction,
  onConnectApiKey,
  onConnectCliPlan,
  onInstallCliPath,
  onOpenExternal,
  onInspectWhy,
  onInspectThread,
}) => {
  const [whyInput, setWhyInput] = useState("");
  const [threadInput, setThreadInput] = useState("");
  const [capInput, setCapInput] = useState("");
  const [settingKey, setSettingKey] = useState("sharing");
  const [settingVal, setSettingVal] = useState("on");
  const [apiProvider, setApiProvider] = useState("openrouter");
  const [apiKeyVal, setApiKeyVal] = useState("");
  const [campaignObj, setCampaignObj] = useState("");
  const [campaignStateTo, setCampaignStateTo] = useState("baseline");

  const renderContent = () => {
    if (panel.slug === "help") {
      return (
        <div className="card">
          <table className="data-table">
            <thead>
              <tr>
                <th>Shortcut / Command</th>
                <th>Action</th>
              </tr>
            </thead>
            <tbody>
              {HELP_ROWS.map(([key, desc]) => (
                <tr key={key}>
                  <td className="mono">{key}</td>
                  <td>{desc}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    }

    if (loading && !data) {
      return <div className="card">Loading {panel.title}…</div>;
    }

    if (panel.slug === "connect") {
      const cliPlans = ((data?.cli_plans as Array<Record<string, unknown>> | undefined) || []);
      const apiProviders = ((data?.api_providers as Array<Record<string, unknown>> | undefined) || []);
      return (
        <>
          <div className="card">
            <h2 style={{ margin: "0 0 8px", fontSize: 14 }}>Native Subscription Plans (Official Vendor CLIs)</h2>
            <p style={{ margin: "0 0 10px", color: "var(--t-2)" }}>
              Executed strictly inside <span className="mono">forager-supervisor</span> with tools disabled and zero OAuth token extraction.
            </p>
            <table className="data-table">
              <thead>
                <tr>
                  <th>Plan</th>
                  <th>CLI</th>
                  <th>Status</th>
                  <th>Action</th>
                </tr>
              </thead>
              <tbody>
                {cliPlans.map((p) => (
                  <tr key={String(p.id)}>
                    <td>{String(p.name || p.id)}</td>
                    <td className="mono">{String(p.binary || "—")}</td>
                    <td>
                      <span className={`pill ${p.ready ? "pill-ready" : ""}`}>
                        {String(p.status || (p.ready ? "ready" : "not ready"))}
                      </span>
                    </td>
                    <td>
                      <button
                        type="button"
                        className="btn"
                        onClick={() => void onConnectCliPlan(String(p.id))}
                      >
                        Re-check
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className="card">
            <h2 style={{ margin: "0 0 8px", fontSize: 14 }}>Connect API Key</h2>
            <div className="input-row">
              <select
                className="text-input"
                style={{ maxWidth: 180 }}
                aria-label="API Provider"
                value={apiProvider}
                onChange={(e) => setApiProvider(e.target.value)}
              >
                <option value="openrouter">OpenRouter</option>
                <option value="anthropic">Anthropic</option>
                <option value="openai">OpenAI</option>
                <option value="google">Google Gemini API</option>
                <option value="moonshot">Moonshot</option>
              </select>
              <input
                type="password"
                className="text-input"
                placeholder="Paste provider API key…"
                aria-label="Provider API Key"
                value={apiKeyVal}
                onChange={(e) => setApiKeyVal(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  if (!apiKeyVal.trim()) return;
                  void onConnectApiKey(apiProvider, apiKeyVal.trim());
                  setApiKeyVal("");
                }}
              >
                Verify &amp; Store
              </button>
            </div>
            {apiProviders.length > 0 && (
              <div style={{ marginTop: 10, color: "var(--t-2)" }}>
                Connected API providers:{" "}
                <span className="mono">
                  {apiProviders
                    .filter((a) => a.connected)
                    .map((a) => String(a.id))
                    .join(", ") || "none"}
                </span>
              </div>
            )}
          </div>
        </>
      );
    }

    if (panel.slug === "budget") {
      const budget = (data?.budget as Record<string, unknown> | undefined) || data || {};
      return (
        <>
          <div className="kv-grid">
            <div className="kv-tile">
              <div className="kv-label">Daily Owner Cap</div>
              <div className="kv-value">
                ${Number(budget.owner_cap_usd ?? 1000).toFixed(2)}
              </div>
            </div>
            <div className="kv-tile">
              <div className="kv-label">Lead / Signals / Views</div>
              <div className="kv-value">
                ${Number(budget.lead ?? 0).toFixed(2)} / ${Number(budget.signals ?? 0).toFixed(2)} / $
                {Number(budget.views ?? 0).toFixed(2)}
              </div>
            </div>
          </div>
          <div className="card">
            <div style={{ marginBottom: 8, fontWeight: 500 }}>Update Daily Owner Cap (USD)</div>
            <div className="input-row">
              <input
                type="number"
                className="text-input"
                placeholder="e.g. 25"
                aria-label="Daily owner cap USD"
                value={capInput}
                onChange={(e) => setCapInput(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  if (!capInput.trim()) return;
                  void onPersonAction("settings.set", {
                    pairs: { "budget.owner_cap_usd": capInput.trim() },
                    confirmed: true,
                  });
                  setCapInput("");
                }}
              >
                Save Cap
              </button>
            </div>
          </div>
        </>
      );
    }

    if (panel.slug === "settings") {
      const sharing = (data?.sharing as Record<string, unknown> | undefined) || {};
      const updates = (data?.updates as Record<string, unknown> | undefined) || {};
      return (
        <>
          <div className="kv-grid">
            <div className="kv-tile">
              <div className="kv-label">Contributor Stats Sharing</div>
              <div className="kv-value">
                {sharing.on === false ? "Off (opted out)" : "On (default)"}
              </div>
            </div>
            <div className="kv-tile">
              <div className="kv-label">Forager / Library</div>
              <div className="kv-value">
                {String(updates.forager_version || "1.1.0")} /{" "}
                {String(updates.library_version || "—")}
              </div>
            </div>
            <div className="kv-tile">
              <div className="kv-label">Bundled CLI on PATH</div>
              <div className="kv-value">{cliPath?.state || "checking"}</div>
            </div>
          </div>

          <div className="card">
            <div style={{ marginBottom: 8, fontWeight: 500 }}>Update Setting</div>
            <div className="input-row">
              <input
                className="text-input mono"
                value={settingKey}
                onChange={(e) => setSettingKey(e.target.value)}
                aria-label="Setting key"
              />
              <input
                className="text-input mono"
                value={settingVal}
                onChange={(e) => setSettingVal(e.target.value)}
                aria-label="Setting value"
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() =>
                  void onPersonAction("settings.set", {
                    pairs: { [settingKey]: settingVal },
                    confirmed: true,
                  })
                }
              >
                Apply
              </button>
              <button
                type="button"
                className="btn"
                onClick={() => void onInstallCliPath()}
                data-testid="install-cli-path-btn"
              >
                Install CLI on PATH
              </button>
            </div>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </>
      );
    }

    if (panel.slug === "why") {
      return (
        <>
          <div className="card">
            <div className="input-row">
              <input
                className="text-input mono"
                placeholder="Submission ID (4+ chars) or reason code…"
                aria-label="Submission ID or reason code"
                value={whyInput}
                onChange={(e) => setWhyInput(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => whyInput.trim() && onInspectWhy(whyInput.trim())}
              >
                Inspect
              </button>
            </div>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </>
      );
    }

    if (panel.slug === "thread_inspect") {
      return (
        <>
          <div className="card">
            <div className="input-row">
              <input
                className="text-input mono"
                placeholder="Search thread ID…"
                aria-label="Thread ID"
                value={threadInput}
                onChange={(e) => setThreadInput(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => threadInput.trim() && onInspectThread(threadInput.trim())}
              >
                Inspect Thread
              </button>
            </div>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </>
      );
    }

    if (panel.slug === "export") {
      return (
        <div className="card" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <p style={{ margin: 0, color: "var(--t-2)" }}>
            Exporting your wallet key writes or displays sensitive signing material. Only a person at
            this keyboard can confirm this action; sandboxed agents cannot reach it.
          </p>
          <div>
            <button
              type="button"
              className="btn btn-danger"
              onClick={() => void onPersonAction("wallet.export", { confirmed: true })}
              data-testid="wallet-export-btn"
            >
              Confirm Wallet Export
            </button>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </div>
      );
    }

    if (panel.slug === "campaign") {
      return (
        <>
          <div className="card" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            <div className="input-row">
              <input
                className="text-input"
                placeholder="New research campaign objective…"
                aria-label="Campaign objective"
                value={campaignObj}
                onChange={(e) => setCampaignObj(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  if (!campaignObj.trim()) return;
                  void onPersonAction("campaign.open", { objective: campaignObj.trim() });
                  setCampaignObj("");
                }}
              >
                Open Campaign
              </button>
            </div>
            <div className="input-row">
              <select
                className="text-input"
                style={{ maxWidth: 180 }}
                aria-label="Target campaign state"
                value={campaignStateTo}
                onChange={(e) => setCampaignStateTo(e.target.value)}
              >
                <option value="baseline">baseline</option>
                <option value="research">research</option>
                <option value="paused">paused</option>
                <option value="stopped">stopped</option>
              </select>
              <button
                type="button"
                className="btn"
                onClick={() =>
                  void onPersonAction("campaign.transition", {
                    to: campaignStateTo,
                    reason: "Steered from Forager Desktop",
                  })
                }
              >
                Transition
              </button>
            </div>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </>
      );
    }

    if (panel.slug === "earnings") {
      return (
        <>
          <div className="input-row">
            <button
              type="button"
              className="btn"
              onClick={() => void onRunTool("earnings.summary", {})}
            >
              Refresh Earnings
            </button>
            <button
              type="button"
              className="btn"
              onClick={() => void onRunTool("dashboard.link", {})}
            >
              Open Contributor Dashboard
            </button>
          </div>
          <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        </>
      );
    }

    return (
      <div className="card">
        <pre className="pre-block" tabIndex={0}>{JSON.stringify(data || {}, null, 2)}</pre>
        {typeof data?.url === "string" && (
          <div style={{ marginTop: 10 }}>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => onOpenExternal(String(data.url))}
            >
              Open External Link
            </button>
          </div>
        )}
      </div>
    );
  };

  return (
    <section className="content-area" aria-label={panel.title} data-testid={`panel-${panel.slug}`}>
      <div className="panel-header">
        <div>
          <h1 className="panel-title">{panel.title}</h1>
          <div className="panel-sub mono">{panel.slash}</div>
        </div>
        <div className="input-row">
          <button type="button" className="btn" onClick={onRefresh}>
            Refresh
          </button>
        </div>
      </div>
      <div className="panel-body">
        {panel.person_only && (
          <div className="person-banner" data-testid="person-only-banner">
            Person-only control surface — sandboxed agents cannot alter this panel.
          </div>
        )}
        {error && (
          <div className="error-banner" role="alert">
            {error}
          </div>
        )}
        {renderContent()}
      </div>
    </section>
  );
};
