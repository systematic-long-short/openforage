import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { materializeAppleApiKey } from "./notarize.mjs";

const samplePem = "-----BEGIN PRIVATE KEY-----\nMIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgTESTKEYDATA0000000\n-----END PRIVATE KEY-----\n";

const r1 = materializeAppleApiKey(samplePem, "ABC12345");
assert.ok(r1.keyPath.endsWith("AuthKey_ABC12345.p8"));
assert.equal(fs.readFileSync(r1.keyPath, "utf8"), samplePem);
if (process.platform !== "win32") {
  assert.equal(fs.statSync(r1.keyPath).mode & 0o777, 0o600);
  assert.equal(fs.statSync(path.dirname(r1.keyPath)).mode & 0o777, 0o700);
}
r1.cleanup();
assert.equal(fs.existsSync(r1.keyPath), false);
assert.equal(fs.existsSync(path.dirname(r1.keyPath)), false);

const b64 = Buffer.from(samplePem, "utf8").toString("base64");
const r2 = materializeAppleApiKey(b64, "XYZ98765");
assert.equal(fs.readFileSync(r2.keyPath, "utf8"), samplePem);
r2.cleanup();
assert.equal(fs.existsSync(r2.keyPath), false);

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "forager-notary-existing-"));
const existingPath = path.join(tmpDir, "existing.p8");
fs.writeFileSync(existingPath, samplePem, { mode: 0o600 });
const r3 = materializeAppleApiKey(existingPath, "EXISTING");
assert.equal(r3.keyPath, existingPath);
r3.cleanup();
assert.equal(fs.existsSync(existingPath), true);
fs.rmSync(tmpDir, { recursive: true, force: true });

assert.throws(() => materializeAppleApiKey("", "K1"), /empty/);
assert.throws(() => materializeAppleApiKey("not-a-pem-or-file", "K1"), /must be an existing/);

console.log("[test-notarize-helper] PASS: PEM, base64, existing path, 0600 mode, malformed refusal, and cleanup verified.");
