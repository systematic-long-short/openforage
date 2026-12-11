import { contextBridge, ipcRenderer } from "electron";

const params = new URLSearchParams(window.location.search);
const channel = params.get("channel") || "";
const method = params.get("method") || "";

contextBridge.exposeInMainWorld("foragerConfirm", {
  method,
  decide: (approved: boolean) => {
    if (!channel.startsWith("forager:confirm-reply:")) {
      return Promise.reject(new Error("Invalid confirmation channel"));
    }
    return ipcRenderer.invoke(channel, Boolean(approved));
  },
});
