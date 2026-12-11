import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const desktopRoot = path.resolve(__dirname, "..");
const repoRoot = path.resolve(desktopRoot, "..");
const targetRelease = process.env.FORAGER_RELEASE_BIN_DIR
  ? path.resolve(process.env.FORAGER_RELEASE_BIN_DIR)
  : path.join(repoRoot, "target", "release");
const outBin = path.join(desktopRoot, "resources", "bin");
const outMeta = path.join(desktopRoot, "resources", "meta");
fs.mkdirSync(outBin, { recursive: true });
fs.mkdirSync(outMeta, { recursive: true });

const ext = process.platform === "win32" ? ".exe" : "";
for (const stem of ["forager", "forager-daemon", "forager-supervisor"]) {
  const filename = `${stem}${ext}`;
  const src = path.join(targetRelease, filename);
  if (!fs.existsSync(src)) {
    throw new Error(`Missing compiled sidecar binary: ${src}`);
  }
  const dest = path.join(outBin, filename);
  fs.copyFileSync(src, dest);
  if (process.platform !== "win32") {
    fs.chmodSync(dest, 0o755);
  }
}

const foragerBin = path.join(outBin, `forager${ext}`);
const commandsDest = path.join(outMeta, "commands.json");
const toolsDest = path.join(outMeta, "tools.json");

const prebuiltCommands = path.join(repoRoot, "commands.json");
const prebuiltTools = path.join(repoRoot, "tools.json");

if (fs.existsSync(prebuiltCommands)) {
  fs.copyFileSync(prebuiltCommands, commandsDest);
} else {
  execFileSync(foragerBin, ["commands-json", "--out", commandsDest], { stdio: "inherit" });
}

if (fs.existsSync(prebuiltTools)) {
  fs.copyFileSync(prebuiltTools, toolsDest);
} else {
  const toolsOut = execFileSync(foragerBin, ["tools", "list", "--json"], {
    env: {
      ...process.env,
      FORAGER_NO_TOOLS_CACHE: "1",
      FORAGER_RUNTIME_DIR: path.join(repoRoot, "runtime"),
      PYTHONPATH: path.join(repoRoot, "runtime"),
    },
    encoding: "utf8",
  });
  fs.writeFileSync(toolsDest, toolsOut, "utf8");
}

console.log(`[stage-sidecars] staged 3 binaries + commands.json + tools.json into ${desktopRoot}/resources`);
