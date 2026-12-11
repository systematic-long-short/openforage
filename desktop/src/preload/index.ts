import { contextBridge, ipcRenderer } from "electron";
import type { ForagerDesktopApi, PushEvent } from "../shared/types";

const api: ForagerDesktopApi = {
  handshake: () => ipcRenderer.invoke("forager:handshake"),
  callTool: (name, args = {}) => ipcRenderer.invoke("forager:tool", { name, args }),
  personAction: (name, args = {}) => ipcRenderer.invoke("forager:person-action", { name, args }),
  listProviders: () => ipcRenderer.invoke("forager:providers-list"),
  connectApiKey: (provider, key) =>
    ipcRenderer.invoke("forager:connect-api-key", { provider, key }),
  connectCliPlan: (provider) =>
    ipcRenderer.invoke("forager:connect-cli-plan", { provider }),
  openExternal: (url) => ipcRenderer.invoke("forager:open-external", { url }),
  getCliPath: () => ipcRenderer.invoke("forager:cli-path-status"),
  installCliPath: () => ipcRenderer.invoke("forager:cli-path-install"),
  getWakeLog: (lines = 120) => ipcRenderer.invoke("forager:wake-log", { lines }),
  wakeLead: (effects = "read", reason = "the person asked") =>
    ipcRenderer.invoke("forager:wake-lead", { effects, reason }),
  verifyReleaseManifest: (manifestJson, signatureB64, publicKeyB64) =>
    ipcRenderer.invoke("forager:verify-release", {
      manifestJson,
      signatureB64,
      publicKeyB64,
    }),
  launchServe: () => ipcRenderer.invoke("forager:launch-serve"),
  hideToTray: () => ipcRenderer.invoke("forager:hide-to-tray"),
  hibernateToTray: () => ipcRenderer.invoke("forager:hibernate-to-tray"),
  shutdownAll: () => ipcRenderer.invoke("forager:shutdown-all"),
  onRequestPaintAck: (cb: (seq: number) => void) => {
    const wrapped = (_event: Electron.IpcRendererEvent, seq: number) => cb(seq);
    ipcRenderer.on("forager:request-paint-ack", wrapped);
    return () => {
      ipcRenderer.removeListener("forager:request-paint-ack", wrapped);
    };
  },
  sendPaintAck: (seq: number) => {
    ipcRenderer.send("forager:paint-ack", seq);
  },
  onPushEvent: (cb: (event: PushEvent) => void) => {
    const wrapped = (_event: Electron.IpcRendererEvent, payload: PushEvent) => cb(payload);
    ipcRenderer.on("forager:push", wrapped);
    return () => {
      ipcRenderer.removeListener("forager:push", wrapped);
    };
  },
};

contextBridge.exposeInMainWorld("forager", api);
