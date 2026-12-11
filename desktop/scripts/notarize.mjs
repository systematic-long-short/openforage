import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { notarize } from "@electron/notarize";

export function materializeAppleApiKey(rawValue, keyId) {
  const trimmed = String(rawValue || "").trim();
  if (!trimmed) {
    throw new Error("APPLE_API_KEY is empty");
  }
  if (!trimmed.includes("\n") && !trimmed.includes("BEGIN ") && fs.existsSync(trimmed) && fs.statSync(trimmed).isFile()) {
    return { keyPath: trimmed, cleanup: () => {} };
  }

  let pem = trimmed;
  if (!pem.includes("-----BEGIN PRIVATE KEY-----")) {
    const decoded = Buffer.from(trimmed.replace(/\s+/g, ""), "base64").toString("utf8").trim();
    if (!decoded.includes("-----BEGIN PRIVATE KEY-----")) {
      throw new Error("APPLE_API_KEY must be an existing .p8 file path, PEM text, or base64-encoded PEM");
    }
    pem = decoded;
  }
  const normalizedPem = pem.replace(/\r\n/g, "\n").trimEnd() + "\n";
  const safeKeyId = String(keyId || "key").replace(/[^A-Za-z0-9_-]/g, "");
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), "forager-notary-"));
  fs.chmodSync(tempDir, 0o700);
  const keyPath = path.join(tempDir, `AuthKey_${safeKeyId || "key"}.p8`);
  fs.writeFileSync(keyPath, normalizedPem, { mode: 0o600, encoding: "utf8" });
  fs.chmodSync(keyPath, 0o600);

  const cleanup = () => {
    try {
      if (fs.existsSync(keyPath)) {
        const size = fs.statSync(keyPath).size;
        fs.writeFileSync(keyPath, Buffer.alloc(size, 0));
      }
    } catch {
      // best-effort shred before unlink
    }
    try {
      fs.rmSync(tempDir, { recursive: true, force: true });
    } catch {
      // best-effort temp cleanup
    }
  };

  return { keyPath, cleanup };
}

export default async function afterSign(context) {
  if (context.electronPlatformName !== "darwin") {
    return;
  }
  const appName = context.packager.appInfo.productFilename;
  const appPath = path.join(context.appOutDir, `${appName}.app`);

  const appleApiKey = process.env.APPLE_API_KEY;
  const appleApiKeyId = process.env.APPLE_API_KEY_ID;
  const appleApiIssuer = process.env.APPLE_API_ISSUER;
  if (appleApiKey && appleApiKeyId && appleApiIssuer) {
    const { keyPath, cleanup } = materializeAppleApiKey(appleApiKey, appleApiKeyId);
    try {
      console.log(`[notarize] submitting ${appPath} to Apple notarytool via App Store Connect API key (.p8 file)...`);
      await notarize({
        tool: "notarytool",
        appPath,
        appleApiKey: keyPath,
        appleApiKeyId,
        appleApiIssuer,
      });
      console.log(`[notarize] notarized and stapled ${appPath} (API key)`);
    } finally {
      cleanup();
    }
    return;
  }

  const appleId = process.env.APPLE_ID;
  const appleIdPassword = process.env.APPLE_APP_SPECIFIC_PASSWORD;
  const teamId = process.env.APPLE_TEAM_ID;
  if (appleId && appleIdPassword && teamId) {
    console.log(`[notarize] submitting ${appPath} to Apple notarytool via Apple ID...`);
    await notarize({
      tool: "notarytool",
      appPath,
      appleId,
      appleIdPassword,
      teamId,
    });
    console.log(`[notarize] notarized and stapled ${appPath} (Apple ID)`);
    return;
  }

  console.log(
    "[notarize] Neither App Store Connect API key (APPLE_API_KEY/APPLE_API_KEY_ID/APPLE_API_ISSUER) nor Apple ID (APPLE_ID/APPLE_APP_SPECIFIC_PASSWORD/APPLE_TEAM_ID) configured; skipping notarization (dev build)"
  );
}
