import { spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import type { PushEvent, RpcResult } from "../shared/types";

interface PendingCall {
  resolve: (value: RpcResult<unknown>) => void;
  timer: NodeJS.Timeout;
}

interface WindowsEndpoint {
  transport: string;
  addr: string;
  token: string;
}

export class ForagerIpcBridge {
  private socket: net.Socket | null = null;
  private subSocket: net.Socket | null = null;
  private buffer = "";
  private subBuffer = "";
  private nextId = 1;
  private pending = new Map<number, PendingCall>();
  private pushListeners = new Set<(event: PushEvent) => void>();
  private reconnectTimer: NodeJS.Timeout | null = null;
  private disposed = false;

  constructor(private readonly resourceRoot: string) {}

  public foragerHome(): string {
    if (process.env.FORAGER_HOME && process.env.FORAGER_HOME.trim()) {
      return process.env.FORAGER_HOME.trim();
    }
    return path.join(os.homedir(), ".forager");
  }

  public appSocketPath(): string {
    return path.join(this.foragerHome(), "sock", "app.sock");
  }

  public sidecarBin(stem: "forager" | "forager-daemon" | "forager-supervisor"): string {
    const ext = process.platform === "win32" ? ".exe" : "";
    const envDir = process.env.FORAGER_BIN_DIR;
    const candidates = [
      envDir ? path.join(envDir, `${stem}${ext}`) : "",
      path.join(this.resourceRoot, "bin", `${stem}${ext}`),
      path.join(this.foragerHome(), "current", "bin", `${stem}${ext}`),
      path.resolve(__dirname, "..", "..", "..", "target", "release", `${stem}${ext}`),
      path.resolve(__dirname, "..", "..", "..", "target", "debug", `${stem}${ext}`),
    ].filter(Boolean);
    for (const candidate of candidates) {
      if (fs.existsSync(candidate)) {
        return candidate;
      }
    }
    return `${stem}${ext}`;
  }

  public sidecarEnv(): NodeJS.ProcessEnv {
    const env: NodeJS.ProcessEnv = { ...process.env };
    const bundledRuntime = path.join(this.resourceRoot, "runtime");
    if (!env.FORAGER_RUNTIME_DIR && fs.existsSync(bundledRuntime)) {
      env.FORAGER_RUNTIME_DIR = bundledRuntime;
    }
    return env;
  }

  public async ensureDaemonRunning(): Promise<void> {
    if (await this.canConnect()) {
      return;
    }
    const daemonBin = this.sidecarBin("forager-daemon");
    const home = this.foragerHome();
    fs.mkdirSync(path.join(home, "logs"), { recursive: true });
    const logFd = fs.openSync(path.join(home, "logs", "daemon.log"), "a");
    const child = spawn(daemonBin, [], {
      detached: true,
      stdio: ["ignore", logFd, logFd],
      env: this.sidecarEnv(),
      windowsHide: true,
    });
    child.unref();
    fs.closeSync(logFd);

    const deadline = Date.now() + 12_000;
    while (Date.now() < deadline) {
      if (await this.canConnect()) {
        return;
      }
      await new Promise((r) => setTimeout(r, 120));
    }
    throw new Error(`forager-daemon did not open ${this.appSocketPath()} within 12s`);
  }

  public async call<T = unknown>(
    method: string,
    params: Record<string, unknown> = {},
    channel = "person_local",
    timeoutMs = 30_000
  ): Promise<RpcResult<T>> {
    try {
      const sock = await this.getSocket();
      const id = this.nextId++;
      const payload =
        JSON.stringify({ id, method, params, channel }) + "\n";

      return await new Promise<RpcResult<T>>((resolve) => {
        const timer = setTimeout(() => {
          this.pending.delete(id);
          resolve({
            ok: false,
            error: {
              kind: "server_unavailable",
              message: `IPC call "${method}" timed out after ${timeoutMs} ms`,
            },
          });
        }, timeoutMs);

        this.pending.set(id, {
          resolve: resolve as (val: RpcResult<unknown>) => void,
          timer,
        });
        sock.write(payload, (err) => {
          if (err) {
            clearTimeout(timer);
            this.pending.delete(id);
            this.resetSocket();
            resolve({
              ok: false,
              error: { kind: "needs_action", message: `IPC write failed: ${err.message}` },
            });
          }
        });
      });
    } catch (err) {
      return {
        ok: false,
        error: {
          kind: "needs_action",
          message: err instanceof Error ? err.message : String(err),
        },
      };
    }
  }

  public addPushListener(listener: (event: PushEvent) => void): () => void {
    this.pushListeners.add(listener);
    if (!this.subSocket) {
      void this.connectSubscription();
    }
    return () => {
      this.pushListeners.delete(listener);
    };
  }

  public dispose(): void {
    this.disposed = true;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.resetSocket();
    if (this.subSocket) {
      this.subSocket.destroy();
      this.subSocket = null;
    }
  }

  private async canConnect(): Promise<boolean> {
    try {
      const s = await this.openRawSocket();
      s.destroy();
      return true;
    } catch {
      return false;
    }
  }

  private openRawSocket(): Promise<net.Socket> {
    const sockPath = this.appSocketPath();
    if (process.platform === "win32") {
      return new Promise((resolve, reject) => {
        try {
          const text = fs.readFileSync(sockPath, "utf8");
          const desc = JSON.parse(text) as WindowsEndpoint;
          const [host, portStr] = desc.addr.split(":");
          const port = Number(portStr);
          const s = net.createConnection({ host, port }, () => {
            s.setNoDelay(true);
            s.write(JSON.stringify({ auth: desc.token }) + "\n");
            resolve(s);
          });
          s.once("error", reject);
        } catch (err) {
          reject(err);
        }
      });
    }
    return new Promise((resolve, reject) => {
      const s = net.createConnection(sockPath, () => resolve(s));
      s.once("error", reject);
    });
  }

  private async getSocket(): Promise<net.Socket> {
    if (this.socket && !this.socket.destroyed) {
      return this.socket;
    }
    await this.ensureDaemonRunning();
    const s = await this.openRawSocket();
    this.socket = s;
    this.buffer = "";

    s.on("data", (chunk: Buffer) => {
      this.buffer += chunk.toString("utf8");
      let idx = this.buffer.indexOf("\n");
      while (idx !== -1) {
        const line = this.buffer.slice(0, idx).trim();
        this.buffer = this.buffer.slice(idx + 1);
        if (line) {
          this.handleReplyLine(line);
        }
        idx = this.buffer.indexOf("\n");
      }
    });

    s.on("close", () => this.resetSocket());
    s.on("error", () => this.resetSocket());
    return s;
  }

  private handleReplyLine(line: string): void {
    try {
      const msg = JSON.parse(line) as {
        id: number;
        ok: boolean;
        value?: unknown;
        error?: { kind: string; message: string };
      };
      const entry = this.pending.get(msg.id);
      if (!entry) return;
      clearTimeout(entry.timer);
      this.pending.delete(msg.id);
      entry.resolve({
        ok: Boolean(msg.ok),
        value: msg.value,
        error: msg.error,
      });
    } catch {
      // Ignore malformed trailing fragments
    }
  }

  private resetSocket(): void {
    if (this.socket) {
      this.socket.destroy();
      this.socket = null;
    }
    for (const [id, entry] of this.pending.entries()) {
      clearTimeout(entry.timer);
      entry.resolve({
        ok: false,
        error: { kind: "needs_action", message: "IPC socket disconnected" },
      });
      this.pending.delete(id);
    }
  }

  private async connectSubscription(): Promise<void> {
    if (this.disposed) return;
    try {
      await this.ensureDaemonRunning();
      const s = await this.openRawSocket();
      this.subSocket = s;
      this.subBuffer = "";
      s.write(
        JSON.stringify({
          id: 900001,
          method: "app.subscribe",
          params: {},
          channel: "person_local",
        }) + "\n"
      );
      s.on("data", (chunk: Buffer) => {
        this.subBuffer += chunk.toString("utf8");
        let idx = this.subBuffer.indexOf("\n");
        while (idx !== -1) {
          const line = this.subBuffer.slice(0, idx).trim();
          this.subBuffer = this.subBuffer.slice(idx + 1);
          if (line) {
            try {
              const event = JSON.parse(line) as PushEvent;
              for (const listener of this.pushListeners) {
                listener(event);
              }
            } catch {
              // ignore
            }
          }
          idx = this.subBuffer.indexOf("\n");
        }
      });
      const schedule = () => {
        if (this.subSocket === s) {
          this.subSocket = null;
        }
        if (!this.disposed && this.pushListeners.size > 0 && !this.reconnectTimer) {
          this.reconnectTimer = setTimeout(() => {
            this.reconnectTimer = null;
            void this.connectSubscription();
          }, 1500);
        }
      };
      s.on("close", schedule);
      s.on("error", schedule);
    } catch {
      if (!this.disposed && this.pushListeners.size > 0 && !this.reconnectTimer) {
        this.reconnectTimer = setTimeout(() => {
          this.reconnectTimer = null;
          void this.connectSubscription();
        }, 2000);
      }
    }
  }
}
