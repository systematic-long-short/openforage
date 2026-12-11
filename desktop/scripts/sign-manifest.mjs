import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const DOMAIN = Buffer.from("openforage:forager-releases:v1\0", "utf8");

function sha256File(filePath) {
  const bytes = fs.readFileSync(filePath);
  return {
    sha256: crypto.createHash("sha256").update(bytes).digest("hex"),
    size_bytes: bytes.length,
  };
}

function loadSigningKey() {
  const pemEnv = process.env.FORAGER_RELEASE_ED25519_PRIVATE_KEY;
  if (pemEnv && pemEnv.trim()) {
    const text = pemEnv.includes("BEGIN PRIVATE KEY")
      ? pemEnv
      : Buffer.from(pemEnv.trim(), "base64").toString("utf8");
    return { privateKey: crypto.createPrivateKey(text), mode: "configured_secret" };
  }
  const pemPath = process.env.FORAGER_RELEASE_ED25519_KEY_FILE;
  if (pemPath && fs.existsSync(pemPath)) {
    return {
      privateKey: crypto.createPrivateKey(fs.readFileSync(pemPath)),
      mode: "key_file",
    };
  }
  if (process.env.FORAGER_REQUIRE_CONFIGURED_SIGNING_KEY === "1") {
    throw new Error(
      "FORAGER_RELEASE_ED25519_PRIVATE_KEY is required for public release tags; refusing ephemeral dev key"
    );
  }
  const pair = crypto.generateKeyPairSync("ed25519");
  return { privateKey: pair.privateKey, mode: "ephemeral_ci_dev" };
}

function main() {
  const assetsDir = process.argv[2] || "release-assets";
  const version = process.env.FORAGER_RELEASE_VERSION || "1.1.0";
  const commit = process.env.GITHUB_SHA || "dev";
  const files = fs.readdirSync(assetsDir).sort();

  const artifacts = {};
  const cliTargetMap = {
    "forager-linux-x86_64.tar.gz": "linux-x86_64",
    "forager-linux-arm64.tar.gz": "linux-arm64",
    "forager-macos-arm64.tar.gz": "macos-arm64",
    "forager-macos-x86_64.tar.gz": "macos-x86_64",
    "forager-windows-x86_64.zip": "windows-x86_64",
  };

  for (const name of files) {
    if (
      name === "SHA256SUMS" ||
      name === "RELEASE-MANIFEST.json" ||
      name === "RELEASE-MANIFEST.json.sig" ||
      name === "RELEASE-PUBLIC-KEY.txt"
    ) {
      continue;
    }
    const full = path.join(assetsDir, name);
    if (!fs.statSync(full).isFile()) continue;
    const { sha256, size_bytes } = sha256File(full);
    const key = cliTargetMap[name] || name;
    const kind = cliTargetMap[name]
      ? "cli_bundle"
      : name.startsWith("forager-desktop-")
        ? "desktop_bundle"
        : "metadata";
    artifacts[key] = { filename: name, sha256, size_bytes, kind };
  }

  const manifest = {
    format: "openforage-forager-releases/1",
    version,
    commit,
    published_at: new Date().toISOString(),
    artifacts,
  };
  const manifestBytes = Buffer.from(JSON.stringify(manifest, null, 2) + "\n", "utf8");
  const { privateKey, mode } = loadSigningKey();
  const sig = crypto.sign(null, Buffer.concat([DOMAIN, manifestBytes]), privateKey);
  const pubKey = crypto.createPublicKey(privateKey);
  const spkiDer = pubKey.export({ type: "spki", format: "der" });
  const rawPubB64 = spkiDer.subarray(spkiDer.length - 32).toString("base64url");

  // Self-verify signature before writing
  const verified = crypto.verify(null, Buffer.concat([DOMAIN, manifestBytes]), pubKey, sig);
  if (!verified) {
    throw new Error("Ed25519 self-verification failed");
  }

  fs.writeFileSync(path.join(assetsDir, "RELEASE-MANIFEST.json"), manifestBytes);
  fs.writeFileSync(
    path.join(assetsDir, "RELEASE-MANIFEST.json.sig"),
    sig.toString("base64url") + "\n"
  );
  fs.writeFileSync(path.join(assetsDir, "RELEASE-PUBLIC-KEY.txt"), rawPubB64 + "\n");
  console.log(
    JSON.stringify(
      {
        signed: true,
        mode,
        artifacts: Object.keys(artifacts).length,
        public_key_b64: rawPubB64,
      },
      null,
      2
    )
  );
}

main();
