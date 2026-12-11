import crypto from "node:crypto";
import path from "node:path";
import { BrowserWindow, ipcMain, session, shell } from "electron";

export const STRICT_CSP = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self'",
  "font-src 'self'",
  "img-src 'self' data:",
  "connect-src 'none'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");

export const PERSON_ONLY_METHODS = new Set<string>([
  "terms.accept",
  "first_run.register",
  "first_run.download",
  "first_run.migrate_settings",
  "wallet.export",
  "settings.set",
  "settings.defaults",
  "budget.set",
  "supervisor.decide",
  "rules.write",
  "rules.delete",
  "python",
  "miners.start",
  "miners.stop",
  "forager.start",
  "forager.stop",
  "playbook.rollback",
  "playbook.import",
  "playbook.export",
  "doctor.run",
  "heartbeat.update",
  "effort.cycle",
  "agents.export",
  "autonomous.update",
  "goal.update",
  "schedule.add",
  "schedule.remove",
  "reflect.request",
  "lead.ask",
  "app.open_url",
  "app.wake_lead",
  "app.providers.connect_key",
  "app.providers.connect_plan",
  "app.cli_path.install",
  "tool.call",
  "tools.call",
]);

export const HIGH_SENSITIVITY_CONFIRM = new Set<string>([
  "wallet.export",
  "budget.set",
  "settings.set",
  "supervisor.decide",
]);

export function isAllowedExternalUrl(raw: unknown): boolean {
  if (typeof raw !== "string") {
    return false;
  }
  const url = raw.trim();
  if (!url || url.length > 2048 || /[\s\x00-\x1f]/.test(url)) {
    return false;
  }
  try {
    const parsed = new URL(url);
    if (parsed.protocol === "https:") {
      return Boolean(parsed.hostname);
    }
    if (parsed.protocol === "http:") {
      return parsed.hostname === "127.0.0.1" || parsed.hostname === "localhost";
    }
    return false;
  } catch {
    return false;
  }
}

export async function openSafeExternalUrl(raw: unknown): Promise<{ opened: string }> {
  if (!isAllowedExternalUrl(raw)) {
    throw new Error(`Refused unsafe external URL: ${String(raw)}`);
  }
  const clean = (raw as string).trim();
  await shell.openExternal(clean);
  return { opened: clean };
}

export function hardenDefaultSession(): void {
  const ses = session.defaultSession;

  ses.webRequest.onBeforeRequest((details, callback) => {
    const url = details.url || "";
    const allowed =
      url.startsWith("forager://app/") ||
      url.startsWith("devtools://") ||
      url.startsWith("data:image/");
    callback({ cancel: !allowed });
  });

  ses.webRequest.onHeadersReceived((details, callback) => {
    const headers = { ...(details.responseHeaders || {}) };
    headers["Content-Security-Policy"] = [STRICT_CSP];
    callback({ responseHeaders: headers });
  });

  ses.setPermissionRequestHandler((_wc, _permission, callback) => {
    callback(false);
  });

  ses.setPermissionCheckHandler(() => false);
}

export function hardenWindowNavigation(win: BrowserWindow): void {
  win.webContents.on("will-navigate", (event, targetUrl) => {
    if (!targetUrl.startsWith("forager://app/")) {
      event.preventDefault();
    }
  });

  win.webContents.on("will-attach-webview", (event) => {
    event.preventDefault();
  });

  win.webContents.setWindowOpenHandler(({ url }) => {
    if (isAllowedExternalUrl(url)) {
      void shell.openExternal(url);
    }
    return { action: "deny" };
  });
}

export function isTrustedRendererSender(senderUrl: string): boolean {
  return senderUrl.startsWith("forager://app/");
}

export function resolveForagerAssetPath(
  rawUrl: string,
  rendererRoot: string
): { status: 200; filePath: string } | { status: 403 | 404; reason: string } {
  if (/(^|[\/])\.\.([\/]|$)/i.test(rawUrl) || /%2e%2e/i.test(rawUrl)) {
    return { status: 403, reason: "Forbidden path traversal" };
  }
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return { status: 403, reason: "Malformed URL" };
  }
  if (parsed.protocol !== "forager:" || parsed.hostname !== "app") {
    return { status: 403, reason: "Forbidden host" };
  }
  let decoded: string;
  try {
    const rawPath = parsed.pathname === "/" ? "/index.html" : parsed.pathname;
    decoded = decodeURIComponent(rawPath).replace(/^\/+/, "");
  } catch {
    return { status: 403, reason: "Invalid encoding" };
  }
  if (decoded.includes("..") || decoded.includes("\0")) {
    return { status: 403, reason: "Forbidden path" };
  }
  const candidate = path.resolve(rendererRoot, decoded);
  if (candidate !== rendererRoot && !candidate.startsWith(rendererRoot + path.sep)) {
    return { status: 403, reason: "Forbidden path" };
  }
  return { status: 200, filePath: candidate };
}

export async function confirmSensitivePersonAction(
  win: BrowserWindow | null,
  method: string
): Promise<boolean> {
  if (!HIGH_SENSITIVITY_CONFIRM.has(method)) {
    return true;
  }
  const requestId = crypto.randomBytes(16).toString("hex");
  const channel = `forager:confirm-reply:${requestId}`;

  return await new Promise<boolean>((resolve) => {
    let settled = false;
    const modal = new BrowserWindow({
      width: 480,
      height: 250,
      resizable: false,
      minimizable: false,
      maximizable: false,
      modal: Boolean(win && !win.isDestroyed()),
      parent: win && !win.isDestroyed() ? win : undefined,
      show: true,
      title: "Confirm person-only action",
      backgroundColor: "#07080a",
      autoHideMenuBar: true,
      webPreferences: {
        preload: path.join(__dirname, "..", "preload", "confirm.js"),
        contextIsolation: true,
        nodeIntegration: false,
        sandbox: true,
        webSecurity: true,
        allowRunningInsecureContent: false,
        webviewTag: false,
        spellcheck: false,
      },
    });
    hardenWindowNavigation(modal);
    const modalWebContentsId = modal.webContents.id;

    const finish = (approved: boolean): void => {
      if (settled) return;
      settled = true;
      ipcMain.removeHandler(channel);
      if (!modal.isDestroyed()) {
        modal.destroy();
      }
      resolve(approved);
    };

    ipcMain.handle(channel, (event, decision: unknown) => {
      if (event.sender.id !== modalWebContentsId) {
        throw new Error("Refused confirmation reply from non-modal window");
      }
      finish(decision === true);
      return { recorded: true };
    });

    modal.on("closed", () => finish(false));

    const qs = new URLSearchParams({
      method,
      channel,
    }).toString();
    void modal.loadURL(`forager://app/confirm.html?${qs}`);
  });
}
