import crypto from "node:crypto";
import { execFile, execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import originalFs from "original-fs";
import os from "node:os";
import path from "node:path";
import { app, BrowserWindow, ipcMain, Menu, nativeImage, protocol, Tray } from "electron";
import { ForagerIpcBridge } from "./ipc-bridge";
import {
  confirmSensitivePersonAction,
  hardenDefaultSession,
  hardenWindowNavigation,
  isTrustedRendererSender,
  openSafeExternalUrl,
  PERSON_ONLY_METHODS,
  resolveForagerAssetPath,
  STRICT_CSP,
} from "./security";
import type { PushEvent } from "../shared/types";

function verifyPackagedAsarIntegritySync(): void {
  if (!app.isPackaged) return;
  const asarPath = path.join(process.resourcesPath, "app.asar");
  const digestPath = path.join(process.resourcesPath, "asar.sha256");
  if (!originalFs.existsSync(asarPath)) {
    process.stderr.write(`[forager-desktop] FATAL: ASAR integrity check failed: missing ${asarPath}\n`);
    process.exit(1);
  }
  if (!fs.existsSync(digestPath)) {
    process.stderr.write(`[forager-desktop] FATAL: ASAR integrity manifest missing: ${digestPath}\n`);
    process.exit(1);
  }
  let expected = "";
  let observed = "";
  try {
    expected = fs.readFileSync(digestPath, "utf8").trim().toLowerCase();
    observed = crypto
      .createHash("sha256")
      .update(originalFs.readFileSync(asarPath))
      .digest("hex")
      .toLowerCase();
  } catch (err) {
    process.stderr.write(`[forager-desktop] FATAL: ASAR integrity read error: ${String(err)}\n`);
    process.exit(1);
  }
  if (expected.length !== 64 || !/^[0-9a-f]{64}$/.test(expected) || observed !== expected) {
    process.stderr.write(
      `[forager-desktop] FATAL: ASAR integrity check failed: expected ${expected}, observed ${observed}\n`
    );
    process.exit(1);
  }
}

// Fail-closed ASAR integrity verification runs synchronously BEFORE app.whenReady().
verifyPackagedAsarIntegritySync();

const headlessNoGpu =
  process.env.FORAGER_DISABLE_GPU === "1" ||
  (process.platform === "linux" && !fs.existsSync("/dev/dri/renderD128"));
if (headlessNoGpu) {
  if (!process.env.GDK_GL) process.env.GDK_GL = "disable";
  if (!process.env.VK_DRIVER_FILES) process.env.VK_DRIVER_FILES = "/dev/null";
  if (!process.env.VK_ICD_FILENAMES) process.env.VK_ICD_FILENAMES = "/dev/null";
  if (!process.env.LIBGL_DRIVERS_PATH) process.env.LIBGL_DRIVERS_PATH = "/nonexistent";
  app.disableHardwareAcceleration();
  app.commandLine.appendSwitch("disable-gpu");
  app.commandLine.appendSwitch("disable-software-rasterizer");
  app.commandLine.appendSwitch("disable-vulkan");
  app.commandLine.appendSwitch("use-gl", "disabled");
  app.commandLine.appendSwitch("in-process-gpu");
  app.commandLine.appendSwitch("disable-extensions");
  app.commandLine.appendSwitch("disable-background-networking");
  app.commandLine.appendSwitch("disable-default-apps");
  app.commandLine.appendSwitch("disable-sync");
  app.commandLine.appendSwitch("disable-translate");
  app.commandLine.appendSwitch("disable-webgl");
  app.commandLine.appendSwitch("disable-3d-apis");
  app.commandLine.appendSwitch("disable-speech-api");
  app.commandLine.appendSwitch("disable-accelerated-2d-canvas");
}
app.commandLine.appendSwitch("disk-cache-size", "1");
app.commandLine.appendSwitch("disable-http-cache");
app.commandLine.appendSwitch("disable-gpu-shader-disk-cache");
app.commandLine.appendSwitch("disable-breakpad");
app.commandLine.appendSwitch("disable-crash-reporter");
app.commandLine.appendSwitch("disable-component-update");
app.commandLine.appendSwitch("enable-features", "NetworkServiceInProcess2");
app.commandLine.appendSwitch(
  "disable-features",
  "Vulkan,DefaultANGLEVulkan,VulkanFromANGLE,AudioServiceOutOfProcess,MediaRouter,OptimizationHints,BackForwardCache,SpareRendererForSitePerProcess"
);
app.commandLine.appendSwitch("renderer-process-limit", "1");
app.commandLine.appendSwitch("js-flags", "--max-old-space-size=32");

protocol.registerSchemesAsPrivileged([
  {
    scheme: "forager",
    privileges: {
      standard: true,
      secure: true,
      supportFetchAPI: false,
      corsEnabled: false,
      stream: false,
    },
  },
]);

const MIME_BY_EXT: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".woff2": "font/woff2",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".json": "application/json; charset=utf-8",
};

function registerAppProtocol(): void {
  const rendererRoot = path.resolve(__dirname, "..", "renderer");
  protocol.handle("forager", (request) => {
    const resolved = resolveForagerAssetPath(request.url, rendererRoot);
    if (resolved.status !== 200) {
      return new Response(resolved.reason, {
        status: resolved.status,
        headers: {
          "Content-Type": "text/plain; charset=utf-8",
          "Content-Security-Policy": STRICT_CSP,
          "X-Content-Type-Options": "nosniff",
        },
      });
    }
    try {
      const bytes = fs.readFileSync(resolved.filePath);
      const ext = path.extname(resolved.filePath).toLowerCase();
      return new Response(bytes, {
        status: 200,
        headers: {
          "Content-Type": MIME_BY_EXT[ext] || "application/octet-stream",
          "Content-Security-Policy": STRICT_CSP,
          "X-Content-Type-Options": "nosniff",
        },
      });
    } catch {
      return new Response("Not found", {
        status: 404,
        headers: {
          "Content-Type": "text/plain; charset=utf-8",
          "Content-Security-Policy": STRICT_CSP,
          "X-Content-Type-Options": "nosniff",
        },
      });
    }
  });
}

const LAUNCH_T0 = performance.now();
let mainWindow: BrowserWindow | null = null;
let tray: Tray | null = null;
let isQuitting = false;
let isHibernating = false;
let hibernateTimer: NodeJS.Timeout | null = null;
let lastHideAtMs = 0;
let nextPaintSeq = 1;
const pendingPaintAcks = new Map<number, { t0: number; resolve: (elapsedMs: number) => void }>();

const perfRecord: Record<string, number | boolean | string> = {
  pid: process.pid,
  launch_epoch_ms: Date.now(),
};

function writePerfIfConfigured(): void {
  const out = process.env.FORAGER_PERF_JSON;
  if (!out) return;
  try {
    fs.writeFileSync(out, JSON.stringify(perfRecord, null, 2) + "\n", "utf8");
  } catch {
    // non-fatal telemetry trace
  }
}

const resourceRoot = app.isPackaged
  ? process.resourcesPath
  : path.resolve(__dirname, "..", "..");

const bridge = new ForagerIpcBridge(resourceRoot);

function readTrayHibernateGraceMs(): number {
  const settingsPath = path.join(bridge.foragerHome(), "settings.toml");
  try {
    const text = fs.readFileSync(settingsPath, "utf8");
    const m = text.match(/tray_hibernate_seconds\s*=\s*(\d+)/);
    if (m) {
      const secs = Number(m[1]);
      if (Number.isFinite(secs) && secs >= 1) {
        return secs * 1000;
      }
    }
  } catch {
    // default below
  }
  return 300_000;
}

function reclaimNativeTrayKeeper(): void {
  const cliBin = bridge.sidecarBin("forager");
  try {
    execFileSync(cliBin, ["tray-keeper", "--home", bridge.foragerHome(), "--stop"], {
      env: bridge.sidecarEnv(),
      stdio: "ignore",
      timeout: 4000,
    });
  } catch {
    // no prior tray-keeper running
  }
}

async function hibernateDesktopToNativeTray(): Promise<{
  ok: boolean;
  tray_keeper_pid?: number;
  native_tray?: boolean;
  error?: string;
}> {
  if (isHibernating) {
    return { ok: true };
  }
  isHibernating = true;
  if (hibernateTimer) {
    clearTimeout(hibernateTimer);
    hibernateTimer = null;
  }

  const cliBin = bridge.sidecarBin("forager");
  const home = bridge.foragerHome();
  fs.mkdirSync(path.join(home, "run"), { recursive: true });
  const readyFile = path.join(
    home,
    "run",
    `tray-ready-${process.pid}-${Date.now()}.json`
  );
  try {
    if (fs.existsSync(readyFile)) fs.unlinkSync(readyFile);
  } catch {
    // ignore
  }

  try {
    const child = spawn(
      cliBin,
      [
        "tray-keeper",
        "--home",
        home,
        "--desktop-bin",
        process.execPath,
        "--ready-file",
        readyFile,
      ],
      {
        detached: true,
        stdio: "ignore",
        env: bridge.sidecarEnv(),
        windowsHide: true,
      }
    );
    child.unref();

    let readyPayload: { ready?: boolean; pid?: number; native_tray?: boolean; backend?: string } | null = null;
    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      if (fs.existsSync(readyFile)) {
        try {
          const parsed = JSON.parse(fs.readFileSync(readyFile, "utf8")) as {
            ready?: boolean;
            pid?: number;
            native_tray?: boolean;
            backend?: string;
          };
          if (parsed && parsed.ready === true && typeof parsed.pid === "number") {
            readyPayload = parsed;
            break;
          }
        } catch {
          // retry until atomic write settles
        }
      }
      await new Promise((r) => setTimeout(r, 30));
    }
    try {
      if (fs.existsSync(readyFile)) fs.unlinkSync(readyFile);
    } catch {
      // ignore
    }

    if (!readyPayload || typeof readyPayload.pid !== "number") {
      isHibernating = false;
      return { ok: false, error: "Native tray-keeper did not report ready within 5s; keeping Electron tray alive" };
    }

    perfRecord.tray_hibernated_at_ms = Number((performance.now() - LAUNCH_T0).toFixed(2));
    perfRecord.tray_keeper_pid = readyPayload.pid;
    perfRecord.tray_keeper_native_tray = Boolean(readyPayload.native_tray);
    perfRecord.tray_keeper_backend = String(readyPayload.backend || "unknown");
    writePerfIfConfigured();

    // Atomic handoff complete: native tray-keeper owns the system tray icon, daemon+supervisor stay untouched.
    isQuitting = true;
    setTimeout(() => {
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.destroy();
        mainWindow = null;
      }
      if (tray) {
        tray.destroy();
        tray = null;
      }
      bridge.dispose();
      app.quit();
    }, 20);

    return {
      ok: true,
      tray_keeper_pid: readyPayload.pid,
      native_tray: Boolean(readyPayload.native_tray),
    };
  } catch (err) {
    isHibernating = false;
    return { ok: false, error: String(err) };
  }
}

function createTrayIcon(): Electron.NativeImage {
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">` +
    `<rect width="16" height="16" rx="3" fill="#07080a"/>` +
    `<rect x="3" y="3" width="10" height="10" rx="2" fill="none" stroke="#7fb39a" stroke-width="1.6"/>` +
    `<circle cx="8" cy="8" r="2" fill="#7fb39a"/>` +
    `</svg>`;
  return nativeImage.createFromDataURL(
    `data:image/svg+xml;base64,${Buffer.from(svg).toString("base64")}`
  );
}

function createWindow(): BrowserWindow {
  const win = new BrowserWindow({
    width: 1280,
    height: 800,
    minWidth: 960,
    minHeight: 640,
    show: false,
    title: "Forager",
    backgroundColor: "#07080a",
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, "..", "preload", "index.js"),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      webSecurity: true,
      allowRunningInsecureContent: false,
      webviewTag: false,
      spellcheck: false,
      backgroundThrottling: true,
    },
  });

  hardenWindowNavigation(win);

  win.once("ready-to-show", () => {
    if (win.isDestroyed()) return;
    if (perfRecord.cold_first_paint_ms === undefined) {
      perfRecord.cold_first_paint_ms = Number((performance.now() - LAUNCH_T0).toFixed(2));
      writePerfIfConfigured();
    }
    if (!win.isVisible()) {
      win.show();
    }
  });

  win.on("close", (event) => {
    if (!isQuitting && process.env.FORAGER_DESKTOP_CLOSE_QUITS !== "1") {
      event.preventDefault();
      hideWindowToTray();
    }
  });

  win.on("closed", () => {
    if (mainWindow === win) {
      mainWindow = null;
    }
  });

  void win.loadURL("forager://app/index.html");
  mainWindow = win;
  return win;
}

function hideWindowToTray(): void {
  if (!mainWindow || mainWindow.isDestroyed()) return;
  lastHideAtMs = performance.now();
  mainWindow.hide();
  const graceMs = readTrayHibernateGraceMs();
  if (hibernateTimer) clearTimeout(hibernateTimer);
  hibernateTimer = setTimeout(() => {
    if (mainWindow && !mainWindow.isDestroyed() && !mainWindow.isVisible()) {
      void hibernateDesktopToNativeTray();
    }
  }, graceMs);
}

function showWindowFromTray(): void {
  if (hibernateTimer) {
    clearTimeout(hibernateTimer);
    hibernateTimer = null;
  }
  const t0 = performance.now();
  if (!mainWindow || mainWindow.isDestroyed()) {
    const win = createWindow();
    win.once("ready-to-show", () => {
      perfRecord.tray_reopen_cold_ms = Number((performance.now() - t0).toFixed(2));
      writePerfIfConfigured();
    });
    return;
  }
  mainWindow.show();
  mainWindow.focus();
  if (lastHideAtMs > 0) {
    const seq = nextPaintSeq++;
    const timeout = setTimeout(() => {
      const pending = pendingPaintAcks.get(seq);
      if (pending) {
        pendingPaintAcks.delete(seq);
        const elapsed = Number((performance.now() - pending.t0).toFixed(2));
        perfRecord.tray_reopen_warm_ms = elapsed;
        writePerfIfConfigured();
        pending.resolve(elapsed);
      }
    }, 2000);
    pendingPaintAcks.set(seq, {
      t0,
      resolve: () => clearTimeout(timeout),
    });
    mainWindow.webContents.send("forager:request-paint-ack", seq);
  }
}

function setupTray(): void {
  try {
    tray = new Tray(createTrayIcon());
    tray.setToolTip("Forager — OpenForage Agent");
    const menu = Menu.buildFromTemplate([
      { label: "Open Forager", click: () => showWindowFromTray() },
      {
        label: "Hibernate Desktop (keep mining & tray)",
        click: () => {
          void hibernateDesktopToNativeTray();
        },
      },
      {
        label: "Install `forager` CLI on PATH",
        click: () => {
          void bridge.call("app.cli_path.install", {}, "person_local");
        },
      },
      { type: "separator" },
      {
        label: "Quit Desktop (keep mining)",
        click: () => {
          isQuitting = true;
          app.quit();
        },
      },
      {
        label: "Shut Down Everything",
        click: () => {
          void runForagerShutdown().finally(() => {
            isQuitting = true;
            app.quit();
          });
        },
      },
    ]);
    tray.setContextMenu(menu);
    tray.on("click", () => showWindowFromTray());
  } catch {
    // Headless xvfb without StatusNotifier tray bus still runs cleanly
  }
}

function runForagerShutdown(): Promise<{
  ok: boolean;
  value?: Record<string, unknown>;
  error?: { kind: string; message: string };
}> {
  return new Promise((resolve) => {
    const bin = bridge.sidecarBin("forager");
    execFile(bin, ["shutdown"], { env: bridge.sidecarEnv(), timeout: 20_000 }, (err, stdout, stderr) => {
      if (err) {
        resolve({
          ok: false,
          error: { kind: "failed", message: (stderr || err.message).trim() },
        });
        return;
      }
      try {
        resolve({ ok: true, value: JSON.parse(stdout) as Record<string, unknown> });
      } catch {
        resolve({ ok: true, value: { status: "shut down" } });
      }
    });
  });
}

function guardSender(event: Electron.IpcMainInvokeEvent | Electron.IpcMainEvent): void {
  const url = event.senderFrame?.url || event.sender.getURL() || "";
  if (!isTrustedRendererSender(url)) {
    throw new Error(`Refused untrusted IPC sender: ${url}`);
  }
}

function registerIpcHandlers(): void {
  ipcMain.on("forager:paint-ack", (event, seq: unknown) => {
    guardSender(event);
    if (typeof seq !== "number") return;
    const pending = pendingPaintAcks.get(seq);
    if (!pending) return;
    pendingPaintAcks.delete(seq);
    const elapsed = Number((performance.now() - pending.t0).toFixed(2));
    perfRecord.tray_reopen_warm_ms = elapsed;
    perfRecord.tray_reopen_warm_seq = seq;
    writePerfIfConfigured();
    pending.resolve(elapsed);
  });

  ipcMain.handle("forager:handshake", async (event) => {
    guardSender(event);
    return bridge.call("app.handshake", {}, "person_local");
  });

  ipcMain.handle("forager:tool", async (event, payload: { name?: unknown; args?: unknown }) => {
    guardSender(event);
    if (!payload || typeof payload.name !== "string" || !payload.name.trim()) {
      return {
        ok: false,
        error: { kind: "bad_input", message: "forager:tool requires non-empty string `name`" },
      };
    }
    const name = payload.name.trim();
    const args =
      payload.args && typeof payload.args === "object" && !Array.isArray(payload.args)
        ? (payload.args as Record<string, unknown>)
        : {};
    if (PERSON_ONLY_METHODS.has(name)) {
      return {
        ok: false,
        error: {
          kind: "needs_action",
          message: `"${name}" is person-only and must use the verified person-action channel`,
        },
      };
    }
    if (name === "campaign.transition" && args.to === "stopped") {
      return {
        ok: false,
        error: {
          kind: "needs_action",
          message: "campaign.transition(to=stopped) is person-only and requires a verified local person channel",
        },
      };
    }
    return bridge.call(name, args, "renderer_read");
  });

  ipcMain.handle("forager:person-action", async (event, payload: { name?: unknown; args?: unknown }) => {
    guardSender(event);
    if (!payload || typeof payload.name !== "string" || !payload.name.trim()) {
      return {
        ok: false,
        error: { kind: "bad_input", message: "forager:person-action requires non-empty string `name`" },
      };
    }
    const name = payload.name.trim();
    if (name === "tool.call" || name === "tools.call") {
      return {
        ok: false,
        error: { kind: "needs_action", message: "nested tool.call/tools.call dispatch is refused" },
      };
    }
    const rawArgs =
      payload.args && typeof payload.args === "object" && !Array.isArray(payload.args)
        ? { ...(payload.args as Record<string, unknown>) }
        : {};
    if (name === "settings.set") {
      delete rawArgs.confirmed;
    }
    const approved = await confirmSensitivePersonAction(mainWindow, name);
    if (!approved) {
      return {
        ok: false,
        error: { kind: "needs_action", message: `Person cancelled "${name}".` },
      };
    }
    const args = name === "settings.set" ? { ...rawArgs, confirmed: true } : rawArgs;
    return bridge.call(name, args, "person_local");
  });

  ipcMain.handle("forager:providers-list", async (event) => {
    guardSender(event);
    return bridge.call("app.providers.list", {}, "person_local");
  });

  ipcMain.handle("forager:connect-api-key", async (event, payload: { provider: string; key: string }) => {
    guardSender(event);
    return bridge.call(
      "app.providers.connect_key",
      { provider: payload.provider, key: payload.key },
      "person_local"
    );
  });

  ipcMain.handle("forager:connect-cli-plan", async (event, payload: { provider: string }) => {
    guardSender(event);
    return bridge.call("app.providers.connect_plan", { provider: payload.provider }, "person_local");
  });

  ipcMain.handle("forager:open-external", async (event, payload: { url: unknown }) => {
    guardSender(event);
    try {
      const value = await openSafeExternalUrl(payload?.url);
      return { ok: true, value };
    } catch (err) {
      return { ok: false, error: { kind: "bad_input", message: String(err) } };
    }
  });

  ipcMain.handle("forager:cli-path-status", async (event) => {
    guardSender(event);
    return bridge.call("app.cli_path.status", {}, "person_local");
  });

  ipcMain.handle("forager:cli-path-install", async (event) => {
    guardSender(event);
    return bridge.call("app.cli_path.install", {}, "person_local");
  });

  ipcMain.handle("forager:wake-log", async (event, payload: { lines?: number }) => {
    guardSender(event);
    return bridge.call("app.wake_log", { lines: payload?.lines ?? 120 }, "person_local");
  });

  ipcMain.handle("forager:wake-lead", async (event, payload: { effects?: string; reason?: string }) => {
    guardSender(event);
    return bridge.call(
      "app.wake_lead",
      { effects: payload?.effects || "read", reason: payload?.reason || "the person asked" },
      "person_local"
    );
  });

  ipcMain.handle(
    "forager:verify-release",
    async (event, payload: { manifestJson: string; signatureB64: string; publicKeyB64?: string }) => {
      guardSender(event);
      return bridge.call(
        "app.update.verify_manifest",
        {
          manifest_json: payload.manifestJson,
          signature_b64: payload.signatureB64,
          public_key_b64: payload.publicKeyB64 || null,
        },
        "person_local"
      );
    }
  );

  ipcMain.handle("forager:launch-serve", async (event) => {
    guardSender(event);
    const bin = bridge.sidecarBin("forager");
    const child = spawn(bin, ["serve"], {
      detached: true,
      stdio: "ignore",
      env: bridge.sidecarEnv(),
      windowsHide: true,
    });
    child.unref();
    return { ok: true, value: { url: "http://127.0.0.1:8765" } };
  });

  ipcMain.handle("forager:hide-to-tray", (event) => {
    guardSender(event);
    hideWindowToTray();
  });

  ipcMain.handle("forager:hibernate-to-tray", async (event) => {
    guardSender(event);
    return hibernateDesktopToNativeTray();
  });

  ipcMain.handle("forager:shutdown-all", async (event) => {
    guardSender(event);
    return runForagerShutdown();
  });
}

const isolatedHome = Boolean(process.env.FORAGER_HOME);
const gotLock = isolatedHome ? true : app.requestSingleInstanceLock();
if (!gotLock) {
  app.quit();
} else {
  app.on("second-instance", () => showWindowFromTray());

  void app.whenReady().then(() => {
    reclaimNativeTrayKeeper();
    registerAppProtocol();
    hardenDefaultSession();
    registerIpcHandlers();
    setupTray();

    bridge.addPushListener((push: PushEvent) => {
      if (mainWindow && !mainWindow.isDestroyed() && mainWindow.isVisible()) {
        mainWindow.webContents.send("forager:push", push);
      }
    });

    createWindow();
  });

  app.on("before-quit", () => {
    isQuitting = true;
    bridge.dispose();
    if (tray) {
      tray.destroy();
      tray = null;
    }
  });

  app.on("window-all-closed", () => {
    if (isQuitting || process.env.FORAGER_DESKTOP_CLOSE_QUITS === "1") {
      app.quit();
    }
  });

  app.on("activate", () => {
    showWindowFromTray();
  });
}
