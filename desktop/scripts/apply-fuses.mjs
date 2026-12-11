import crypto from "node:crypto";
import path from "node:path";
import fs from "node:fs";
import { flipFuses, FuseVersion, FuseV1Options } from "@electron/fuses";

function resolveExecutable(context) {
  const { appOutDir, electronPlatformName, packager } = context;
  const productFilename = packager.appInfo.productFilename;
  if (electronPlatformName === "darwin") {
    return path.join(appOutDir, `${productFilename}.app`);
  }
  if (electronPlatformName === "win32") {
    return path.join(appOutDir, `${productFilename}.exe`);
  }
  const exact = path.join(appOutDir, packager.executableName || "forager-desktop");
  if (fs.existsSync(exact)) {
    return exact;
  }
  return path.join(appOutDir, productFilename);
}

function resolveResourcesDir(context) {
  const { appOutDir, electronPlatformName, packager } = context;
  if (electronPlatformName === "darwin") {
    return path.join(appOutDir, `${packager.appInfo.productFilename}.app`, "Contents", "Resources");
  }
  return path.join(appOutDir, "resources");
}

export default async function afterPack(context) {
  const target = resolveExecutable(context);
  console.log(`[fuses] flipping Electron fuses on ${target}`);
  await flipFuses(target, {
    version: FuseVersion.V1,
    resetAdHocDarwinSignature: context.electronPlatformName === "darwin",
    [FuseV1Options.RunAsNode]: false,
    [FuseV1Options.EnableCookieEncryption]: true,
    [FuseV1Options.EnableNodeOptionsEnvironmentVariable]: false,
    [FuseV1Options.EnableNodeCliInspectArguments]: false,
    [FuseV1Options.EnableEmbeddedAsarIntegrityValidation]: true,
    [FuseV1Options.OnlyLoadAppFromAsar]: true,
    [FuseV1Options.GrantFileProtocolExtraPrivileges]: false,
  });
  const resDir = resolveResourcesDir(context);
  const asarPath = path.join(resDir, "app.asar");
  if (fs.existsSync(asarPath)) {
    const digest = crypto.createHash("sha256").update(fs.readFileSync(asarPath)).digest("hex");
    fs.writeFileSync(path.join(resDir, "asar.sha256"), digest + "\n", "utf8");
    console.log(`[fuses] wrote app.asar sha256 ${digest} into ${resDir}`);
  }
  console.log(`[fuses] applied hardened fuses cleanly on ${target}`);
}
