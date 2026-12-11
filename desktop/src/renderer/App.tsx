import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  AgentSpace,
  CliPathStatus,
  HandshakePayload,
  PaletteItem,
  PanelSlug,
  PanelSpec,
  PushEvent,
} from "../shared/types";
import { CommandPalette } from "./components/CommandPalette";
import { FirstRun } from "./components/FirstRun";
import { VirtualList } from "./components/VirtualList";
import { StructuredPanel } from "./panels/StructuredPanel";

const PANEL_READ_TOOL: Record<PanelSlug, string | null> = {
  help: null,
  playbook: "playbook.show",
  threads: "threads.list",
  budget: "settings.read",
  settings: "settings.read",
  models: "models.view",
  connect: "__providers__",
  agents: "status",
  earnings: "earnings.view",
  why: "why.any",
  rules: "rules.read",
  supervisor: "supervisor.view",
  export: "wallet.show",
  experiments: "experiment.list",
  algorithms: "algorithm.list",
  pipelines: "pipeline.list",
  change: "playbook.change",
  campaign: "campaign.view",
  progress: "status",
  thread_inspect: "threads.list",
};

const SLASH_TO_PANEL: Record<string, PanelSlug> = {
  "/help": "help",
  "/playbook": "playbook",
  "/playbook diff": "change",
  "/threads": "threads",
  "/budget": "budget",
  "/settings": "settings",
  "/models": "models",
  "/connect": "connect",
  "/login": "connect",
  "/agents": "agents",
  "/miners": "agents",
  "/earnings": "earnings",
  "/rules": "rules",
  "/supervisor": "supervisor",
  "/wallet export": "export",
  "/experiments": "experiments",
  "/algorithms": "algorithms",
  "/pipelines": "pipelines",
  "/campaign": "campaign",
  "/progress": "progress",
};

export const App: React.FC = () => {
  const [handshake, setHandshake] = useState<HandshakePayload | null>(null);
  const [firstRunView, setFirstRunView] = useState<Record<string, unknown> | null>(null);
  const [showOnboarding, setShowOnboarding] = useState(false);

  const [agent, setAgent] = useState<AgentSpace>("lead");
  const [activePanel, setActivePanel] = useState<PanelSlug | null>(null);
  const [panelData, setPanelData] = useState<Record<string, unknown> | null>(null);
  const [panelError, setPanelError] = useState<string | null>(null);
  const [panelLoading, setPanelLoading] = useState(false);

  const [workspaceData, setWorkspaceData] = useState<Record<string, unknown> | null>(null);
  const [wakeLog, setWakeLog] = useState<string[]>([]);
  const [daemonAlive, setDaemonAlive] = useState(false);
  const [supervisorAlive, setSupervisorAlive] = useState(false);
  const [cliPath, setCliPath] = useState<CliPathStatus | null>(null);

  const [paletteOpen, setPaletteOpen] = useState(false);
  const [composer, setComposer] = useState("");
  const [notice, setNotice] = useState<string | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);

  const loadWorkspace = useCallback(async (space: AgentSpace) => {
    const tool =
      space === "lead" ? "lead.view" : space === "signals" ? "signals.view" : "views.view";
    const res = await window.forager.callTool(tool, {});
    if (res.ok && res.value) {
      setWorkspaceData(res.value);
    }
  }, []);

  const loadPanel = useCallback(
    async (slug: PanelSlug, explicitArgs?: Record<string, unknown>) => {
      setPanelLoading(true);
      setPanelError(null);
      const tool = PANEL_READ_TOOL[slug];
      if (!tool) {
        setPanelData({});
        setPanelLoading(false);
        return;
      }
      if (tool === "__providers__") {
        const res = await window.forager.listProviders();
        setPanelLoading(false);
        if (res.ok && res.value) setPanelData(res.value);
        else setPanelError(res.error?.message || "Failed to load providers");
        return;
      }
      if (slug === "why" && (!explicitArgs || !explicitArgs.ref)) {
        setPanelData({ hint: "Enter a submission ID (4+ chars) or reason code above and click Inspect." });
        setPanelLoading(false);
        return;
      }
      const res = await window.forager.callTool(tool, explicitArgs || {});
      setPanelLoading(false);
      if (res.ok && res.value) {
        setPanelData(res.value);
      } else if (slug === "export" && /No wallet on this machine yet/i.test(res.error?.message || "")) {
        setPanelData({ status: "no_wallet", message: res.error?.message });
        setPanelError(null);
      } else {
        setPanelData(null);
        setPanelError(res.error?.message || `Could not read ${slug}`);
      }
    },
    []
  );

  const refreshFirstRun = useCallback(async () => {
    const res = await window.forager.callTool("first_run.view", {});
    if (res.ok && res.value) {
      setFirstRunView(res.value);
      const accepted = Boolean(
        (res.value.accepted as Record<string, unknown> | undefined)?.accepted_at
      );
      const hasWallet = Boolean(res.value.wallet);
      setShowOnboarding(!accepted || !hasWallet);
    }
  }, []);

  const bootstrap = useCallback(async () => {
    setBootError(null);
    const hs = await window.forager.handshake();
    if (!hs.ok || !hs.value) {
      setBootError(hs.error?.message || "Could not connect to Forager daemon IPC");
      return;
    }
    setHandshake(hs.value);
    setCliPath(hs.value.cli_path);
    setDaemonAlive(true);
    setSupervisorAlive(hs.value.supervisor_running);

    const fr = await window.forager.callTool("first_run.view", {});
    if (fr.ok && fr.value) {
      setFirstRunView(fr.value);
      const accepted = Boolean(
        (fr.value.accepted as Record<string, unknown> | undefined)?.accepted_at
      );
      const hasWallet = Boolean(fr.value.wallet);
      setShowOnboarding(!accepted || !hasWallet);
    }
    const wl = await window.forager.getWakeLog(10000);
    if (wl.ok && wl.value) {
      setWakeLog(wl.value.lines);
    }
    await loadWorkspace("lead");
  }, [loadWorkspace]);

  const activePanelRef = useRef<PanelSlug | null>(activePanel);
  const agentRef = useRef<AgentSpace>(agent);
  useEffect(() => {
    activePanelRef.current = activePanel;
  }, [activePanel]);
  useEffect(() => {
    agentRef.current = agent;
  }, [agent]);

  useEffect(() => {
    void bootstrap();
    const unsub = window.forager.onPushEvent((ev: PushEvent) => {
      setDaemonAlive(Boolean((ev.daemon as Record<string, unknown>)?.running ?? true));
      setSupervisorAlive(Boolean(ev.supervisor_running));
      if (ev.state_changed) {
        if (activePanelRef.current && activePanelRef.current !== "why") {
          void loadPanel(activePanelRef.current);
        } else if (!activePanelRef.current) {
          void loadWorkspace(agentRef.current);
        }
      }
      if (Array.isArray(ev.wake_log) && ev.wake_log.length > 0) {
        if (ev.wake_log_changed) {
          void window.forager.getWakeLog(10000).then((wl) => {
            if (wl.ok && wl.value && wl.value.lines.length > 0) {
              setWakeLog(wl.value.lines);
            }
          });
        } else {
          setWakeLog((prev) => (prev.length >= ev.wake_log.length ? prev : ev.wake_log));
        }
      }
    });
    const unsubPaint = window.forager.onRequestPaintAck((seq: number) => {
      requestAnimationFrame(() => {
        window.forager.sendPaintAck(seq);
      });
    });
    return () => {
      unsub();
      unsubPaint();
    };
  }, [bootstrap, loadPanel, loadWorkspace]);

  useEffect(() => {
    if (activePanel) {
      void loadPanel(activePanel);
    } else {
      void loadWorkspace(agent);
    }
  }, [activePanel, agent, loadPanel, loadWorkspace]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "p") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (e.key === "Escape" && !paletteOpen && activePanel) {
        setActivePanel(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [activePanel, paletteOpen]);

  const panels: PanelSpec[] = useMemo(() => handshake?.panels || [], [handshake]);
  const paletteItems: PaletteItem[] = useMemo(() => handshake?.palette || [], [handshake]);
  const activePanelSpec = useMemo(
    () => panels.find((p) => p.slug === activePanel) || null,
    [panels, activePanel]
  );

  const handleSlashOrChat = async (raw: string) => {
    const text = raw.trim();
    if (!text) return;
    setNotice(null);

    if (text === "/exit" || text === "/quit") {
      await window.forager.hideToTray();
      return;
    }
    if (text === "/onboarding") {
      await refreshFirstRun();
      setShowOnboarding(true);
      return;
    }
    if (text === "/dashboard") {
      const res = await window.forager.callTool("dashboard.link", {});
      if (res.ok && typeof res.value?.url === "string") {
        await window.forager.openExternal(String(res.value.url));
        setNotice(`Opened contributor dashboard: ${String(res.value.url)}`);
      } else {
        setNotice(res.error?.message || "Could not fetch dashboard link.");
      }
      return;
    }
    if (text.startsWith("/why ")) {
      const q = text.slice(5).trim();
      setActivePanel("why");
      await loadPanel("why", { query: q });
      return;
    }
    if (text.startsWith("/threads inspect ")) {
      const id = text.slice("/threads inspect ".length).trim();
      setActivePanel("thread_inspect");
      await loadPanel("thread_inspect", { id });
      return;
    }
    const directPanel = SLASH_TO_PANEL[text];
    if (directPanel) {
      setActivePanel(directPanel);
      return;
    }
    // Live Lead chat + wake
    const asked = await window.forager.personAction("lead.ask", { text });
    if (!asked.ok) {
      setNotice(asked.error?.message || "Failed to send message to Lead.");
      return;
    }
    setNotice("Message recorded for Lead. Starting wake…");
    await window.forager.wakeLead("read,local", "the person asked");
    await loadWorkspace("lead");
  };

  const handlePaletteSelect = (item: PaletteItem) => {
    const act = item.action;
    if (act.kind === "go") {
      setActivePanel(null);
      setAgent(act.agent);
    } else if (act.kind === "open") {
      setActivePanel(act.panel);
    } else if (act.kind === "type") {
      setComposer(act.prefix);
    } else if (act.kind === "slash") {
      void handleSlashOrChat(act.command);
    } else if (act.kind === "leave") {
      void window.forager.hideToTray();
    }
  };

  if (bootError) {
    return (
      <main className="onboarding-wrap">
        <div className="onboarding-inner">
          <h1>Forager Desktop</h1>
          <div className="error-banner" role="alert">
            {bootError}
          </div>
          <div>
            <button type="button" className="btn btn-primary" onClick={() => void bootstrap()}>
              Retry Connection
            </button>
          </div>
        </div>
      </main>
    );
  }

  if (showOnboarding && firstRunView) {
    return (
      <FirstRun
        view={firstRunView}
        onRefresh={refreshFirstRun}
        onComplete={() => {
          setShowOnboarding(false);
          void loadWorkspace("lead");
        }}
      />
    );
  }

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            <span className="brand-dot" />
          </span>
          <span>Forager</span>
          <span className="mono" style={{ color: "var(--t-3)", fontSize: 11 }}>
            v{handshake?.app_version || "1.1.0"}
          </span>
        </div>

        <nav className="workspace-tabs" aria-label="Agent workspaces">
          {(["lead", "signals", "views"] as AgentSpace[]).map((sp) => (
            <button
              key={sp}
              type="button"
              className={`tab-btn ${!activePanel && agent === sp ? "active" : ""}`}
              onClick={() => {
                setActivePanel(null);
                setAgent(sp);
              }}
              data-testid={`workspace-tab-${sp}`}
            >
              {sp[0].toUpperCase() + sp.slice(1)}
            </button>
          ))}
        </nav>

        <div className="topbar-actions">
          <button
            type="button"
            className="btn"
            onClick={() => setPaletteOpen(true)}
            data-testid="open-palette-btn"
          >
            Commands <span className="mono" style={{ color: "var(--t-3)" }}>Ctrl+P</span>
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => {
              void refreshFirstRun().then(() => setShowOnboarding(true));
            }}
            data-testid="open-setup-btn"
          >
            Setup
          </button>
          <button
            type="button"
            className="btn btn-quiet"
            onClick={() => void window.forager.hideToTray()}
            data-testid="hide-tray-btn"
          >
            Tray
          </button>
          <button
            type="button"
            className="btn btn-quiet"
            onClick={() => void window.forager.hibernateToTray()}
            data-testid="hibernate-tray-btn"
          >
            Hibernate
          </button>
        </div>
      </header>

      <div className="main-grid">
        <aside className="sidebar" aria-label="Structured panels">
          <div>
            <div className="nav-section-title">Cockpit Panels ({panels.length})</div>
            {panels.map((p) => (
              <button
                key={p.slug}
                type="button"
                className={`nav-item ${activePanel === p.slug ? "active" : ""}`}
                onClick={() => setActivePanel(p.slug)}
                data-testid={`nav-panel-${p.slug}`}
              >
                <span>{p.title}</span>
                {p.person_only && <span className="nav-badge">person</span>}
              </button>
            ))}
          </div>

          <div style={{ marginTop: "auto", paddingTop: 8, borderTop: "1px solid var(--line-1)" }}>
            <div className="nav-section-title">Tools</div>
            <button
              type="button"
              className="nav-item"
              onClick={() =>
                void window.forager.launchServe().then((r) => {
                  if (r.ok && r.value?.url) {
                    setNotice(`Started forager serve workbench at ${r.value.url}`);
                  }
                })
              }
            >
              <span>Open forager serve</span>
              <span className="nav-badge">8765</span>
            </button>
            <button
              type="button"
              className="nav-item"
              onClick={() =>
                void window.forager.installCliPath().then((r) => {
                  if (r.ok && r.value) {
                    setCliPath(r.value);
                    setNotice(`CLI installed at ${r.value.link_path}`);
                  }
                })
              }
            >
              <span>CLI on PATH</span>
              <span className="nav-badge">{cliPath?.ready ? "ok" : "setup"}</span>
            </button>
          </div>
        </aside>

        {activePanelSpec ? (
          <StructuredPanel
            panel={activePanelSpec}
            data={panelData}
            error={panelError}
            loading={panelLoading}
            cliPath={cliPath}
            onRefresh={() => void loadPanel(activePanelSpec.slug)}
            onRunTool={async (name, args) => {
              const res = await window.forager.callTool(name, args);
              if (!res.ok) setPanelError(res.error?.message || `${name} failed`);
              else {
                setPanelData(res.value || {});
                setPanelError(null);
              }
            }}
            onPersonAction={async (name, args) => {
              const res = await window.forager.personAction(name, args);
              if (!res.ok) setPanelError(res.error?.message || `${name} refused`);
              else {
                setPanelData(res.value || {});
                setPanelError(null);
                setNotice(`${name} completed.`);
              }
            }}
            onConnectApiKey={async (provider, key) => {
              const res = await window.forager.connectApiKey(provider, key);
              if (!res.ok) setPanelError(res.error?.message || "API key verification failed");
              else {
                setNotice(`Connected ${provider} API key.`);
                await loadPanel("connect");
              }
            }}
            onConnectCliPlan={async (provider) => {
              const res = await window.forager.connectCliPlan(provider);
              if (!res.ok) setPanelError(res.error?.message || "Plan check failed");
              else {
                setNotice(`${provider}: ${String(res.value?.detail || "checked")}`);
                await loadPanel("connect");
              }
            }}
            onInstallCliPath={async () => {
              const res = await window.forager.installCliPath();
              if (res.ok && res.value) {
                setCliPath(res.value);
                setNotice(`Installed version-locked CLI at ${res.value.link_path}`);
              } else {
                setPanelError(res.error?.message || "CLI install failed");
              }
            }}
            onOpenExternal={(url) => void window.forager.openExternal(url)}
            onInspectWhy={(query) => void loadPanel("why", { query })}
            onInspectThread={(id) => void loadPanel("thread_inspect", { id })}
          />
        ) : (
          <main className="content-area" data-testid={`workspace-${agent}`}>
            <div className="panel-header">
              <div>
                <h1 className="panel-title">
                  {agent[0].toUpperCase() + agent.slice(1)} Workspace
                </h1>
                <div className="panel-sub">
                  Shared engine home <span className="mono">{handshake?.home || "~/.forager"}</span>
                </div>
              </div>
              <button
                type="button"
                className="btn"
                onClick={() => void loadWorkspace(agent)}
              >
                Refresh
              </button>
            </div>

            <div className="panel-body">
              {notice && (
                <div className="notice-banner" role="status">
                  {notice}
                </div>
              )}

              <div className="card">
                <div style={{ fontWeight: 600, marginBottom: 8 }}>Live Workspace State</div>
                <pre className="pre-block" tabIndex={0}>{JSON.stringify(workspaceData || {}, null, 2)}</pre>
              </div>

              <div className="card">
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    marginBottom: 8,
                  }}
                >
                  <span style={{ fontWeight: 600 }}>Live Lead Wake &amp; Tool Stream</span>
                  <span className="mono" style={{ color: "var(--t-3)", fontSize: 11 }}>
                    {wakeLog.length} lines
                  </span>
                </div>
                <VirtualList
                  items={wakeLog}
                  height={220}
                  emptyText="No wake log lines yet. Send a message or run a slash command below."
                />
              </div>
            </div>

            <form
              className="composer"
              onSubmit={(e) => {
                e.preventDefault();
                const val = composer;
                setComposer("");
                void handleSlashOrChat(val);
              }}
            >
              <input
                className="text-input"
                placeholder="Ask Lead or run a slash command (/settings, /connect, /campaign, /earnings)…"
                aria-label="Message Lead or enter slash command"
                value={composer}
                onChange={(e) => setComposer(e.target.value)}
                data-testid="composer-input"
              />
              <button type="submit" className="btn btn-primary" data-testid="composer-submit">
                Send
              </button>
            </form>
          </main>
        )}
      </div>

      <footer className="statusbar">
        <div className="input-row" style={{ gap: 12 }}>
          <span className="mono">
            daemon: {daemonAlive ? `running (${handshake?.daemon_pid ?? "ok"})` : "stopped"}
          </span>
          <span className="mono">
            supervisor: {supervisorAlive ? "isolated" : "stopped"}
          </span>
          <span className="mono">protocol: v{handshake?.protocol_version ?? 2}</span>
        </div>
        <div className="mono" style={{ color: "var(--t-3)" }}>
          Useful and accepted signals are paid in USDC · Window close keeps mining in tray
        </div>
      </footer>

      <CommandPalette
        open={paletteOpen}
        items={paletteItems}
        onClose={() => setPaletteOpen(false)}
        onSelect={handlePaletteSelect}
      />
    </div>
  );
};
