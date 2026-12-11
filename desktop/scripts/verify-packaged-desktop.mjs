import { execFileSync, spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { _electron as electron, chromium } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

const DESKTOP_DIR = path.resolve(path.dirname(new URL(import.meta.url).pathname), "..");
const RUNS_DIR = process.env.FORAGER_RUNS_DIR || path.join(os.tmpdir(), "forager-desktop-verify");
fs.mkdirSync(RUNS_DIR, { recursive: true });
const SHOTS_DIR = path.join(RUNS_DIR, "desktop-screenshots");
fs.mkdirSync(SHOTS_DIR, { recursive: true });

const UNPACKED_DIR = path.join(DESKTOP_DIR, "release", "linux-unpacked");
const ELECTRON_BIN = path.join(UNPACKED_DIR, "forager-desktop");
const ASAR_PATH = path.join(UNPACKED_DIR, "resources", "app.asar");
const FORAGER_BIN = path.join(UNPACKED_DIR, "resources", "bin", "forager");
const VENV_PY = process.env.FORAGER_PYTHON || "/tmp/forager-probe-venv/bin/python";

function assert(cond, msg) {
  if (!cond) throw new Error(`ASSERTION FAILED: ${msg}`);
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

async function waitForCdp(port, timeoutMs = 20_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (res.ok) return await res.json();
    } catch {
      // retry
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`CDP on port ${port} did not become ready within ${timeoutMs} ms`);
}

async function runFuseAttacks() {
  const results = {};
  const tmpFuse = fs.mkdtempSync(path.join(os.tmpdir(), "forager-fuse-test-"));
  const fuseHome = path.join(tmpFuse, ".forager");
  fs.mkdirSync(fuseHome, { recursive: true });
  const fuseEnv = {
    ...process.env,
    HOME: tmpFuse,
    FORAGER_HOME: fuseHome,
    FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE: "1",
  };

  try {
    // 1. ELECTRON_RUN_AS_NODE=1 MUST NOT execute arbitrary Node code!
    const marker = "FUSE_BREACH_RUN_AS_NODE";
    const r1 = spawnSync(ELECTRON_BIN, ["-e", `console.log("${marker}")`], {
      env: { ...fuseEnv, ELECTRON_RUN_AS_NODE: "1" },
      timeout: 3500,
      encoding: "utf8",
    });
    assert(
      !(r1.stdout || "").includes(marker),
      `ELECTRON_RUN_AS_NODE=1 was NOT blocked by fuses! stdout=${r1.stdout}`
    );
    results.run_as_node_blocked = true;

    // 2. NODE_OPTIONS=--inspect MUST NOT open a Node inspector!
    const r2 = spawnSync(ELECTRON_BIN, ["--no-sandbox"], {
      env: { ...fuseEnv, NODE_OPTIONS: "--inspect=19229" },
      timeout: 3000,
      encoding: "utf8",
    });
    assert(
      !(r2.stderr || "").includes("Debugger listening on"),
      `NODE_OPTIONS=--inspect was NOT blocked by fuses! stderr=${r2.stderr}`
    );
    results.node_options_blocked = true;

    // 3. --inspect CLI flag MUST NOT open a Node inspector!
    const r3 = spawnSync(ELECTRON_BIN, ["--no-sandbox", "--inspect=19230"], {
      env: fuseEnv,
      timeout: 3000,
      encoding: "utf8",
    });
    assert(
      !(r3.stderr || "").includes("Debugger listening on"),
      `--inspect CLI flag was NOT blocked by fuses! stderr=${r3.stderr}`
    );
    results.cli_inspect_blocked = true;

    // 4. Verify fuse wire bytes directly in packaged binary
    assert(fs.existsSync(ASAR_PATH), "app.asar missing from packaged resources");
    const binBuf = fs.readFileSync(ELECTRON_BIN);
    const sentinel = Buffer.from("dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX");
    const idx = binBuf.indexOf(sentinel);
    assert(idx !== -1, "Electron fuse wire sentinel not found in packaged binary");
    const version = binBuf[idx + sentinel.length];
    const len = binBuf[idx + sentinel.length + 1];
    const wire = [];
    for (let i = 0; i < len; i++) {
      wire.push(String.fromCharCode(binBuf[idx + sentinel.length + 2 + i]));
    }
    assert(wire[0] === "0", `Fuse RunAsNode expected '0', got '${wire[0]}'`);
    assert(wire[1] === "1", `Fuse EnableCookieEncryption expected '1', got '${wire[1]}'`);
    assert(wire[2] === "0", `Fuse EnableNodeOptions expected '0', got '${wire[2]}'`);
    assert(wire[3] === "0", `Fuse EnableCliInspect expected '0', got '${wire[3]}'`);
    assert(wire[4] === "1", `Fuse EnableEmbeddedAsarIntegrityValidation expected '1', got '${wire[4]}'`);
    assert(wire[5] === "1", `Fuse OnlyLoadAppFromAsar expected '1', got '${wire[5]}'`);
    results.fuse_wire_verified = { version, wire: wire.join("") };
    results.asar_integrity_fuse_enabled = true;
  } finally {
    spawnSync(FORAGER_BIN, ["shutdown", "--force"], { env: fuseEnv, timeout: 10_000 });
    fs.rmSync(tmpFuse, { recursive: true, force: true });
  }

  return results;
}

async function runFusedPackagedCockpitProof() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "forager-desktop-e2e-"));
  const userHome = path.join(tmp, "home");
  const foragerHome = path.join(userHome, ".forager");
  const openforageDir = path.join(userHome, ".openforage");
  const cliBinDir = path.join(tmp, "local-bin");
  const perfPath = path.join(tmp, "perf.json");
  fs.mkdirSync(foragerHome, { recursive: true });
  fs.mkdirSync(openforageDir, { recursive: true });
  fs.mkdirSync(cliBinDir, { recursive: true });

  // Seed legacy dirty ~/.openforage/settings.yaml
  const settingsPath = path.join(openforageDir, "settings.yaml");
  fs.writeFileSync(
    settingsPath,
    [
      `data_dir: "${path.join(openforageDir, "data")}"`,
      'server_url: "https://api.openforage.ai"',
      "wall_clock_seconds: 86400",
      "contributor_stats_upload_interval_seconds: 60",
      "contributor_stats_upload_opt_out: true",
      "",
    ].join("\n"),
    { mode: 0o600 }
  );

  const env = {
    ...process.env,
    HOME: userHome,
    FORAGER_HOME: foragerHome,
    FORAGER_PYTHON: VENV_PY,
    FORAGER_CLI_BIN_DIR: cliBinDir,
    OPENFORAGE_SETTINGS_PATH: settingsPath,
    FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE: "1",
    FORAGER_DESKTOP_ALLOW_HEADLESS_CONFIRM: "1",
    FORAGER_TRAY_HIBERNATE_MS: "600000",
    FORAGER_PERF_JSON: perfPath,
  };

  const cdpPort = await getFreePort();
  const proc = spawn(
    ELECTRON_BIN,
    ["--no-sandbox", "--disable-gpu-sandbox", `--remote-debugging-port=${cdpPort}`],
    { env, stdio: "ignore" }
  );

  const report = {};
  const externalRequests = [];
  let browser = null;

  try {
    await waitForCdp(cdpPort, 20_000);
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${cdpPort}`);
    let win = null;
    for (let i = 0; i < 40 && !win; i++) {
      const ctxs = browser.contexts();
      for (const c of ctxs) {
        const pages = c.pages();
        if (pages.length > 0) {
          win = pages[0];
          break;
        }
      }
      if (!win) await new Promise((r) => setTimeout(r, 150));
    }
    assert(win, "Fused packaged Electron window did not appear over CDP");

    win.on("request", (req) => {
      const url = req.url();
      if (!url.startsWith("forager://app/") && !url.startsWith("file://") && !url.startsWith("data:")) {
        externalRequests.push(url);
      }
    });

    await win.setViewportSize({ width: 1440, height: 900 });
    await win.waitForSelector('[data-testid="terms-accept-btn"]', { timeout: 25_000 });

    // 1. Renderer security & openforage-aesthetic token checks
    const secCheck = await win.evaluate(() => ({
      hasRequire: typeof window.require !== "undefined",
      hasProcess: typeof window.process !== "undefined",
      hasIpcRenderer: Boolean(window.forager && "ipcRenderer" in window.forager),
      hasForagerApi: Boolean(window.forager && typeof window.forager.handshake === "function"),
      bgColor: getComputedStyle(document.body).backgroundColor,
      textColor: getComputedStyle(document.body).color,
      fontFamily: getComputedStyle(document.body).fontFamily,
    }));
    assert(!secCheck.hasRequire, "Renderer leaked window.require");
    assert(!secCheck.hasProcess, "Renderer leaked window.process");
    assert(!secCheck.hasIpcRenderer, "Preload leaked raw ipcRenderer");
    assert(secCheck.hasForagerApi, "Preload missing typed window.forager API");
    assert(secCheck.bgColor === "rgb(7, 8, 10)", `Expected #07080a bg, got ${secCheck.bgColor}`);
    assert(secCheck.fontFamily.includes("Geist"), `Expected Geist font, got ${secCheck.fontFamily}`);
    report.renderer_security_and_tokens = secCheck;

    const hasForbiddenNeon = await win.evaluate(() =>
      Array.from(document.styleSheets).some((s) => {
        try {
          return Array.from(s.cssRules).some((r) => r.cssText.toLowerCase().includes("4ade80"));
        } catch {
          return false;
        }
      })
    );
    assert(!hasForbiddenNeon, "Forbidden neon #4ade80 detected in stylesheet");
    report.zero_forbidden_neon = true;

    // 2. Step 1: Screenshot + Axe check + Accept Terms via Enter key!
    await win.screenshot({ path: path.join(SHOTS_DIR, "onboarding-step1-terms-1440x900.png") });
    const axeTerms = await new AxeBuilder({ page: win }).setLegacyMode(true).analyze();
    const seriousTerms = axeTerms.violations.filter((v) =>
      ["critical", "serious"].includes(v.impact || "")
    );
    assert(seriousTerms.length === 0, `Axe violations on Step 1: ${JSON.stringify(seriousTerms)}`);

    await win.keyboard.press("Enter");
    await win.waitForSelector('[data-testid="provider-row-chatgpt-plan"]', { timeout: 15_000 });
    await win.waitForSelector('[data-testid="provider-row-claude-plan"]', { timeout: 5_000 });
    await win.waitForSelector('[data-testid="provider-row-gemini-plan"]', { timeout: 5_000 });
    await win.waitForSelector('[data-testid="provider-row-openrouter"]', { timeout: 5_000 });

    const toml = fs.readFileSync(path.join(foragerHome, "settings.toml"), "utf8");
    assert(toml.includes("accepted_at"), "Terms Enter accept did not persist to settings.toml");
    report.onboarding_step1_enter_accepted = true;
    await win.screenshot({ path: path.join(SHOTS_DIR, "onboarding-step2-providers-1440x900.png") });

    // 3. Step 2 -> Step 3: unclipped legacy settings.yaml error + one-step migration!
    await win.click('[data-testid="step2-skip-btn"]');
    await win.waitForSelector('[data-testid="legacy-migration-box"]', { timeout: 15_000 });
    const errText = await win.textContent('[data-testid="onboarding-error"]');
    assert(
      errText && errText.includes("wall_clock_seconds"),
      `Expected unclipped error naming wall_clock_seconds, got: ${errText}`
    );
    await win.screenshot({ path: path.join(SHOTS_DIR, "onboarding-step3-legacy-settings-1440x900.png") });

    const migRes = await win.evaluate(() =>
      window.forager.personAction("first_run.migrate_settings", { confirmed: true })
    );
    assert(migRes.ok && migRes.value?.migrated === true, `Desktop migration failed: ${JSON.stringify(migRes)}`);
    const baks = fs.readdirSync(openforageDir).filter((f) => f.startsWith("settings.yaml.bak."));
    assert(baks.length === 1, `Expected 1 .bak file, got ${baks}`);
    const migratedText = fs.readFileSync(settingsPath, "utf8");
    assert(!migratedText.includes("wall_clock_seconds"), "wall_clock_seconds remained after migration");
    assert(migratedText.includes("contributor_stats_upload_opt_out: true"), "opt_out lost during migration");
    report.desktop_legacy_settings_migration = {
      unclipped_error_shown: true,
      backup_created: baks[0],
      retired_keys_stripped: true,
      opt_out_preserved: true,
    };

    // 4. Person-only isolation & unsafe URL refusal
    const forged = await win.evaluate(() =>
      window.forager.callTool("wallet.export", { confirmed: true })
    );
    assert(!forged.ok, `callTool allowed person-only wallet.export! ${JSON.stringify(forged)}`);
    const forgedUrl = await win.evaluate(() =>
      window.forager.openExternal("javascript:alert(1)")
    );
    assert(!forgedUrl.ok, "openExternal allowed javascript: URL!");
    report.person_only_and_url_isolation = {
      wallet_export_via_tool_refused: true,
      javascript_url_refused: true,
    };

    // 5. Handshake + Bundled CLI PATH install
    const hs = await win.evaluate(() => window.forager.handshake());
    assert(hs.ok && hs.value?.panels.length === 20 && hs.value?.palette.length === 26);
    const cpRes = await win.evaluate(() => window.forager.installCliPath());
    assert(cpRes.ok && cpRes.value?.ready === true, `CLI PATH install failed: ${JSON.stringify(cpRes)}`);
    report.desktop_cli_path_install = cpRes.value;

    // 6. Generate real local wallet.key via openforage & reload into full Cockpit!
    const genOut = execFileSync(
      VENV_PY,
      [
        "-c",
        `import pathlib, secrets; from openforage import _onboarding_wallet as ow; ` +
          `d = pathlib.Path(${JSON.stringify(path.join(openforageDir, "data"))}); d.mkdir(parents=True, exist_ok=True); ` +
          `ow._write_wallet_key(d, "0x" + secrets.token_hex(32)); print("ok")`,
      ],
      { encoding: "utf8" }
    ).trim();
    assert(genOut === "ok");

    await win.reload();
    await win.waitForSelector('[data-testid="workspace-lead"]', { timeout: 20_000 });

    // 7. All 3 agent workspaces
    for (const space of ["lead", "signals", "views"]) {
      await win.click(`[data-testid="workspace-tab-${space}"]`);
      await win.waitForSelector(`[data-testid="workspace-${space}"]`, { timeout: 10_000 });
    }
    report.workspaces_verified = ["lead", "signals", "views"];

    // 8. Command Palette (26 entries)
    await win.click('[data-testid="open-palette-btn"]');
    await win.waitForSelector(".palette-modal", { timeout: 5_000 });
    const paletteCount = await win.locator(".palette-item").count();
    assert(paletteCount === 26, `Expected 26 palette entries, got ${paletteCount}`);
    await win.screenshot({ path: path.join(SHOTS_DIR, "cockpit-command-palette-1440x900.png") });
    await win.keyboard.press("Escape");
    report.command_palette_entries = paletteCount;

    // 9. All 20 structured panels + @axe-core/playwright (0 critical/serious)
    const panelSlugs = hs.value.panels.map((p) => p.slug);
    assert(panelSlugs.length === 20, `Expected 20 panels, got ${panelSlugs.length}`);
    const axeSummary = {};
    for (const slug of panelSlugs) {
      await win.click(`[data-testid="nav-panel-${slug}"]`);
      await win.waitForSelector(`[data-testid="panel-${slug}"]`, { timeout: 10_000 });
      {
        const axe = await new AxeBuilder({ page: win }).setLegacyMode(true).analyze();
        const crit = axe.violations.filter((v) => ["critical", "serious"].includes(v.impact || ""));
        assert(crit.length === 0, `Axe critical/serious violations on panel ${slug}: ${JSON.stringify(crit)}`);
        axeSummary[slug] = 0;
      }
      if (slug === "supervisor") {
        const banner = await win.textContent('[data-testid="person-only-banner"]');
        assert(banner && banner.includes("Person-only"), "Supervisor panel missing person-only banner");
        await win.screenshot({ path: path.join(SHOTS_DIR, "panel-supervisor-1440x900.png") });
      }
    }
    report.panels_verified = panelSlugs;
    report.axe_critical_serious_violations = axeSummary;

    // 10. 1280x800 + reduced-motion screenshot
    await win.click('[data-testid="workspace-tab-lead"]');
    await win.waitForSelector('[data-testid="workspace-lead"]', { timeout: 10_000 });
    await win.setViewportSize({ width: 1280, height: 800 });
    await win.emulateMedia({ reducedMotion: "reduce" });
    await win.screenshot({ path: path.join(SHOTS_DIR, "cockpit-lead-1280x800-reduced-motion.png") });

    // 11. Zero external network requests from renderer
    assert(externalRequests.length === 0, `Unexpected renderer outbound requests: ${externalRequests}`);
    report.renderer_outbound_requests = 0;

    // 12. Tray keep-alive + desktop quit keeps daemon/supervisor alive!
    const daemonPidBefore = Number(
      fs.readFileSync(path.join(foragerHome, "run", "daemon.pid"), "utf8").trim()
    );
    await win.click('[data-testid="hide-tray-btn"]');
    await new Promise((r) => setTimeout(r, 400));
    assert(fs.existsSync(`/proc/${daemonPidBefore}`), "Hide-to-tray killed forager-daemon!");
    report.tray_keep_alive_daemon_survives = true;

    if (fs.existsSync(perfPath)) {
      report.perf_smoke = JSON.parse(fs.readFileSync(perfPath, "utf8"));
    }

    await browser.close();
    browser = null;
    proc.kill("SIGTERM");
    await new Promise((r) => setTimeout(r, 600));
    assert(fs.existsSync(`/proc/${daemonPidBefore}`), "Desktop exit killed forager-daemon!");
    report.desktop_quit_keeps_daemon_alive = true;

    // 13. Clean `forager shutdown` -> 0 orphans!
    const sd = spawnSync(FORAGER_BIN, ["shutdown"], { env, encoding: "utf8", timeout: 20_000 });
    assert(sd.status === 0, `forager shutdown failed: ${sd.stdout} ${sd.stderr}`);
    await new Promise((r) => setTimeout(r, 400));
    assert(!fs.existsSync(path.join(foragerHome, "sock", "app.sock")), "app.sock leaked after shutdown");
    report.shutdown_zero_orphans = true;
  } finally {
    if (browser) {
      try { await browser.close(); } catch {}
    }
    if (proc.exitCode === null) {
      try { proc.kill("SIGKILL"); } catch {}
    }
    spawnSync(FORAGER_BIN, ["shutdown", "--force"], { env, timeout: 10_000 });
    fs.rmSync(tmp, { recursive: true, force: true });
  }

  return report;
}

async function runPlaywrightElectronLaunchAsarSmoke() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "forager-pw-asar-"));
  const foragerHome = path.join(tmp, ".forager");
  fs.mkdirSync(foragerHome, { recursive: true });
  const env = {
    ...process.env,
    HOME: tmp,
    FORAGER_HOME: foragerHome,
    FORAGER_BIN_DIR: path.join(UNPACKED_DIR, "resources", "bin"),
    FORAGER_RUNTIME_DIR: path.join(UNPACKED_DIR, "resources", "runtime"),
    FORAGER_PYTHON: VENV_PY,
    FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE: "1",
    FORAGER_DESKTOP_CLOSE_QUITS: "1",
  };
  const app = await electron.launch({
    args: [ASAR_PATH, "--no-sandbox", "--disable-gpu-sandbox"],
    env,
  });
  try {
    const win = await app.firstWindow();
    await win.waitForSelector('[data-testid="terms-accept-btn"]', { timeout: 20_000 });
    const title = await win.title();
    return { launched_via_playwright_electron: true, title, asar: path.basename(ASAR_PATH) };
  } finally {
    await Promise.race([app.evaluate(({ app: a }) => a.quit()).catch(() => {}), new Promise((r) => setTimeout(r, 2000))]);
    await Promise.race([app.close().catch(() => {}), new Promise((r) => setTimeout(r, 2000))]);
    try { app.process().kill("SIGKILL"); } catch {}
    spawnSync(FORAGER_BIN, ["shutdown", "--force"], { env, timeout: 10_000 });
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

(async () => {
  console.error("[verify] 1/3 running fuse attacks...");
  const fuses = await runFuseAttacks();
  console.error("[verify] 2/3 running fused packaged cockpit proof (20 panels + axe-core)...");
  const cockpit = await runFusedPackagedCockpitProof();
  console.error("[verify] 3/3 running Playwright _electron.launch(app.asar) smoke...");
  const pwAsar = await runPlaywrightElectronLaunchAsarSmoke();
  const full = { fuses, cockpit, playwright_electron_asar: pwAsar };
  fs.writeFileSync(
    path.join(RUNS_DIR, "electron-proof.json"),
    JSON.stringify(full, null, 2) + "\n"
  );
  console.log(JSON.stringify(full, null, 2));
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
