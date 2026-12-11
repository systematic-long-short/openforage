export type AgentSpace = "lead" | "signals" | "views";

export type PanelSlug =
  | "help"
  | "playbook"
  | "threads"
  | "budget"
  | "settings"
  | "models"
  | "connect"
  | "agents"
  | "earnings"
  | "why"
  | "rules"
  | "supervisor"
  | "export"
  | "experiments"
  | "algorithms"
  | "pipelines"
  | "change"
  | "campaign"
  | "progress"
  | "thread_inspect";

export interface PanelSpec {
  id: PanelSlug;
  slug: PanelSlug;
  title: string;
  slash: string;
  person_only: boolean;
}

export type PaletteAct =
  | { kind: "go"; agent: AgentSpace }
  | { kind: "open"; panel: PanelSlug }
  | { kind: "type"; prefix: string }
  | { kind: "slash"; command: string }
  | { kind: "leave" };

export interface PaletteItem {
  group: string;
  label: string;
  hint: string;
  action: PaletteAct;
}

export interface CliPathStatus {
  state: string;
  app_version: string;
  bundled_binary: string;
  link_path: string;
  dir_on_path: boolean;
  installed_version: string | null;
  ready: boolean;
  shell_hint: string;
}

export interface HandshakePayload {
  protocol_version: number;
  app_version: string;
  home: string;
  socket: string;
  daemon_pid: number;
  supervisor_running: boolean;
  agents: AgentSpace[];
  panels: PanelSpec[];
  palette: PaletteItem[];
  cli_path: CliPathStatus;
}

export interface PushEvent {
  event: string;
  at_ms: number;
  daemon: Record<string, unknown>;
  supervisor_running: boolean;
  wake_log_changed: boolean;
  state_changed?: boolean;
  wake_log: string[];
}

export interface RpcResult<T = unknown> {
  ok: boolean;
  value?: T;
  error?: { kind: string; message: string };
}

export interface ForagerDesktopApi {
  handshake(): Promise<RpcResult<HandshakePayload>>;
  callTool(name: string, args?: Record<string, unknown>): Promise<RpcResult<Record<string, unknown>>>;
  personAction(name: string, args?: Record<string, unknown>): Promise<RpcResult<Record<string, unknown>>>;
  listProviders(): Promise<RpcResult<Record<string, unknown>>>;
  connectApiKey(provider: string, key: string): Promise<RpcResult<Record<string, unknown>>>;
  connectCliPlan(provider: string): Promise<RpcResult<Record<string, unknown>>>;
  openExternal(url: string): Promise<RpcResult<{ opened: string }>>;
  getCliPath(): Promise<RpcResult<CliPathStatus>>;
  installCliPath(): Promise<RpcResult<CliPathStatus>>;
  getWakeLog(lines?: number): Promise<RpcResult<{ lines: string[] }>>;
  wakeLead(effects?: string, reason?: string): Promise<RpcResult<Record<string, unknown>>>;
  verifyReleaseManifest(
    manifestJson: string,
    signatureB64: string,
    publicKeyB64?: string
  ): Promise<RpcResult<Record<string, unknown>>>;
  launchServe(): Promise<RpcResult<{ started: boolean; url: string }>>;
  hideToTray(): Promise<void>;
  hibernateToTray: () => Promise<{ ok: boolean; tray_keeper_pid?: number; native_tray?: boolean; error?: string }>;
  shutdownAll(): Promise<RpcResult<Record<string, unknown>>>;
  onPushEvent(cb: (event: PushEvent) => void): () => void;
  onRequestPaintAck(cb: (seq: number) => void): () => void;
  sendPaintAck(seq: number): void;
}
