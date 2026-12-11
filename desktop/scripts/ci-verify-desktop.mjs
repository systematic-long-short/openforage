import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const RELEASE_DIR = path.join(DESKTOP_DIR, "release");

function assert(cond, msg) {
  if (!cond) throw new Error(`CI DESKTOP VERIFY FAILED: ${msg}`);
}

function findUnpackedBinary() {
  const platform = process.platform;
  if (platform === "darwin") {
    const dirs = fs.readdirSync(RELEASE_DIR).filter((d) => d.startsWith("mac"));
    for (const d of dirs) {
      const bin = path.join(RELEASE_DIR, d, "Forager.app", "Contents", "MacOS", "Forager");
      const res = path.join(RELEASE_DIR, d, "Forager.app", "Contents", "Resources");
      if (fs.existsSync(bin)) return { bin, res };
    }
  } else if (platform === "win32") {
    const bin = path.join(RELEASE_DIR, "win-unpacked", "Forager.exe");
    const res = path.join(RELEASE_DIR, "win-unpacked", "resources");
    if (fs.existsSync(bin)) return { bin, res };
  } else {
    const dirs = fs.readdirSync(RELEASE_DIR).filter((d) => d.startsWith("linux") && d.endsWith("unpacked"));
    for (const d of dirs) {
      const bin = path.join(RELEASE_DIR, d, "forager-desktop");
      const res = path.join(RELEASE_DIR, d, "resources");
      if (fs.existsSync(bin)) return { bin, res };
    }
  }
  throw new Error(`Could not locate unpacked Electron binary under ${RELEASE_DIR}`);
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      const port = typeof addr === "object" && addr ? addr.port : 0;
      srv.close(() => resolve(port));
    });
    srv.on("error", reject);
  });
}

function killTree(child) {
  if (!child || !child.pid) return;
  try { child.stdout?.destroy(); } catch {}
  try { child.stderr?.destroy(); } catch {}
  if (process.platform !== "win32") {
    try { process.kill(-child.pid, "SIGKILL"); } catch {}
  }
  try { child.kill("SIGKILL"); } catch {}
}

async function runTimedProbe(bin, args, env, ms = 2500) {
  return new Promise((resolve) => {
    let stdout = "";
    const child = spawn(bin, args, {
      env,
      detached: process.platform !== "win32",
      stdio: ["ignore", "pipe", "ignore"],
    });
    child.stdout?.on("data", (d) => {
      stdout += d.toString();
    });
    const timer = setTimeout(() => {
      killTree(child);
      resolve({ stdout, timedOut: true });
    }, ms);
    child.once("exit", (code) => {
      clearTimeout(timer);
      killTree(child);
      resolve({ stdout, code, timedOut: false });
    });
  });
}

async function waitForCdp(port, wsUrlRef, timeoutMs = 35_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (wsUrlRef.url) return wsUrlRef.url;
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/version`, {
        signal: AbortSignal.timeout(1500),
      });
      if (res.ok) {
        const data = await res.json();
        if (data?.webSocketDebuggerUrl) return data.webSocketDebuggerUrl;
        return `http://127.0.0.1:${port}`;
      }
    } catch {}
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`CDP on port ${port} timed out after ${timeoutMs} ms`);
}

async function main() {
  const { bin, res } = findUnpackedBinary();
  const ext = process.platform === "win32" ? ".exe" : "";
  const foragerBin = path.join(res, "bin", `forager${ext}`);

  // 1. Verify bundled resources & sidecars
  assert(fs.existsSync(path.join(res, "app.asar")), "app.asar missing");
  for (const stem of ["forager", "forager-daemon", "forager-supervisor"]) {
    assert(fs.existsSync(path.join(res, "bin", `${stem}${ext}`)), `missing sidecar ${stem}${ext}`);
  }
  assert(fs.existsSync(path.join(res, "runtime", "forager_runtime", "kernel.py")), "missing bundled runtime");

  // 2. Verify Electron fuse wire directly in binary (or Electron Framework on macOS)
  const fuseTarget =
    process.platform === "darwin"
      ? path.join(path.dirname(bin), "..", "Frameworks", "Electron Framework.framework", "Electron Framework")
      : bin;
  const buf = fs.readFileSync(fuseTarget);
  const sentinel = Buffer.from("dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX");
  const idx = buf.indexOf(sentinel);
  assert(idx !== -1, `Electron fuse wire sentinel not found in ${fuseTarget}`);
  const len = buf[idx + sentinel.length + 1];
  const wire = Array.from({ length: len }, (_, i) =>
    String.fromCharCode(buf[idx + sentinel.length + 2 + i])
  ).join("");
  assert(wire[0] === "0", `RunAsNode fuse not 0: ${wire}`);
  assert(wire[1] === "1", `CookieEncryption fuse not 1: ${wire}`);
  assert(wire[2] === "0", `NodeOptions fuse not 0: ${wire}`);
  assert(wire[3] === "0", `CliInspect fuse not 0: ${wire}`);
  assert(wire[4] === "1", `AsarIntegrity fuse not 1: ${wire}`);
  assert(wire[5] === "1", `OnlyLoadFromAsar fuse not 1: ${wire}`);
  console.log(`PASS fuse-wire verified (${wire}) on ${process.platform}-${process.arch}`);

  // 3. Verify macOS entitlements omit App Sandbox
  if (process.platform === "darwin") {
    const plist = fs.readFileSync(path.join(DESKTOP_DIR, "build", "entitlements.mac.plist"), "utf8");
    assert(!plist.includes("com.apple.security.app-sandbox"), "macOS entitlements must not enable app-sandbox");
    assert(plist.includes("com.apple.security.cs.allow-jit"), "macOS entitlements missing allow-jit");
  }

  // 4. Verify ELECTRON_RUN_AS_NODE=1 is neutralized without hanging macOS GUI helpers
  const tmpBase = process.platform === "darwin" ? "/tmp" : os.tmpdir();
  const tmp = fs.mkdtempSync(path.join(tmpBase, "fg-ci-"));
  const foragerHome = path.join(tmp, ".forager");
  const appDataDir = path.join(tmp, "appdata");
  const localAppDataDir = path.join(tmp, "localappdata");
  const userDataDir = path.join(tmp, "electron-userdata");
  fs.mkdirSync(foragerHome, { recursive: true });
  fs.mkdirSync(appDataDir, { recursive: true });
  fs.mkdirSync(localAppDataDir, { recursive: true });
  fs.mkdirSync(userDataDir, { recursive: true });
  const baseEnv = {
    ...process.env,
    HOME: tmp,
    USERPROFILE: tmp,
    APPDATA: appDataDir,
    LOCALAPPDATA: localAppDataDir,
    FORAGER_HOME: foragerHome,
    FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE: "1",
    FORAGER_DESKTOP_CLOSE_QUITS: "1",
  };
  try {
    const marker = "BREACH_CI_RUN_AS_NODE";
    const probeArgs = ["-e", `console.log("${marker}")`, `--user-data-dir=${path.join(tmp, "probe-ud")}`];
    if (process.platform === "linux") probeArgs.push("--no-sandbox", "--disable-gpu-sandbox");
    const r = await runTimedProbe(bin, probeArgs, { ...baseEnv, ELECTRON_RUN_AS_NODE: "1" }, 2500);
    assert(!r.stdout.includes(marker), "ELECTRON_RUN_AS_NODE=1 was not blocked");
    console.log("PASS ELECTRON_RUN_AS_NODE=1 blocked");

    // 5. Launch real fused desktop binary over CDP, verify renderer security + tokens + Terms Enter accept!
    const port = await getFreePort();
    const args = [`--remote-debugging-port=${port}`, `--user-data-dir=${userDataDir}`];
    if (process.platform !== "darwin") args.push("--disable-gpu");
    if (process.platform === "linux") {
      args.push("--no-sandbox", "--disable-gpu-sandbox");
    }
    if (process.platform === "darwin") {
      args.push("--use-mock-keychain", "--password-store=basic");
    }
    const procLogs = [];
    const proc = spawn(bin, args, {
      env: baseEnv,
      detached: process.platform !== "win32",
      stdio: ["ignore", "pipe", "pipe"],
    });
    const wsUrlRef = { url: null };
    proc.stdout?.on("data", (d) => procLogs.push(`[stdout] ${d.toString()}`));
    proc.stderr?.on("data", (d) => {
      const s = d.toString();
      procLogs.push(`[stderr] ${s}`);
      const m = s.match(/DevTools listening on (ws:\/\/\S+)/);
      if (m) wsUrlRef.url = m[1];
    });
    let procExit = null;
    proc.on("exit", (code, sig) => { procExit = { code, sig }; });
    let browser = null;
    try {
      let cdpEndpoint;
      try {
        cdpEndpoint = await waitForCdp(port, wsUrlRef, 35_000);
      } catch (err) {
        console.error("Desktop exit state:", procExit);
        console.error("Desktop logs:", procLogs.join("").slice(-3000));
        throw err;
      }
      browser = await chromium.connectOverCDP(cdpEndpoint);
      let page = null;
      for (let i = 0; i < 40 && !page; i++) {
        for (const ctx of browser.contexts()) {
          if (ctx.pages().length > 0) {
            page = ctx.pages()[0];
            break;
          }
        }
        if (!page) await new Promise((r2) => setTimeout(r2, 150));
      }
      assert(page, "Desktop BrowserWindow did not appear over CDP");
      try {
        await page.waitForSelector('[data-testid="terms-accept-btn"]', { timeout: 25_000 });
      } catch (err) {
        const bodyText = await page.evaluate(() => document.body?.innerText || "").catch(() => "<eval failed>");
        const daemonLogPath = path.join(foragerHome, "logs", "daemon.log");
        const daemonLog = fs.existsSync(daemonLogPath) ? fs.readFileSync(daemonLogPath, "utf8").slice(-2000) : "<no daemon.log>";
        console.error("Page URL:", page.url());
        console.error("Page text:", bodyText.slice(0, 1000));
        console.error("Daemon log:", daemonLog);
        console.error("Desktop proc logs:", procLogs.join("").slice(-2000));
        throw err;
      }
      const info = await page.evaluate(() => ({
        hasRequire: typeof window.require !== "undefined",
        hasProcess: typeof window.process !== "undefined",
        hasIpcRenderer: Boolean(window.forager && "ipcRenderer" in window.forager),
        bg: getComputedStyle(document.body).backgroundColor,
        font: getComputedStyle(document.body).fontFamily,
      }));
      assert(!info.hasRequire && !info.hasProcess && !info.hasIpcRenderer, `Renderer isolation breach: ${JSON.stringify(info)}`);
      assert(info.bg === "rgb(7, 8, 10)", `Expected #07080a bg, got ${info.bg}`);
      assert(info.font.includes("Geist"), `Expected Geist font, got ${info.font}`);

      await page.keyboard.press("Enter");
      await page.waitForSelector('[data-testid="provider-row-chatgpt-plan"]', { timeout: 15_000 });
      const hs = await page.evaluate(() => window.forager.handshake());
      assert(hs.ok && hs.value?.panels.length === 20 && hs.value?.palette.length === 26, "Handshake panel/palette mismatch");
      console.log(
        JSON.stringify({
          platform: process.platform,
          arch: process.arch,
          wire,
          bg: info.bg,
          font: info.font,
          enter_terms_accepted: true,
          panels: hs.value.panels.length,
          palette: hs.value.palette.length,
        })
      );
    } finally {
      if (browser) {
        try { await browser.close(); } catch {}
      }
      killTree(proc);
    }
  } finally {
    spawnSync(foragerBin, ["shutdown", "--force"], { env: baseEnv, timeout: 15_000 });
    try { fs.rmSync(tmp, { recursive: true, force: true }); } catch {}
  }
}

main()
  .then(() => process.exit(0))
  .catch((err) => {
    console.error(err);
    process.exit(1);
  });
