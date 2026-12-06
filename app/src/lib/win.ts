// Current-window controls. All are no-ops outside Tauri (browser preview).

import { api, inTauri } from "./api";
import { demoHost } from "./demoHost";
import { t } from "./i18n";
import { askServerPath, closeServerWindow, inServer } from "./server";

async function current() {
  if (!inTauri) return null;
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

export const win = {
  show: async () => {
    const w = await current();
    if (w) {
      await w.show();
      await w.setFocus();
    }
  },
  /** Closes this window for good (dialogs are destroyed, not kept hidden); the main window
   * goes through the normal close request (to the tray, if enabled). */
  close: async () => {
    demoHost()?.close(window);
    if (inServer) closeServerWindow();
    const w = await current();
    if (!w) return;
    if (w.label === "main") await w.close();
    else await api.disposeWindow().catch(() => w.destroy());
  },
  minimize: async () => (await current())?.minimize(),
  toggleMaximize: async () => (await current())?.toggleMaximize(),
  // On a server the browser's tab is the window, and the page fills it (square corners).
  isMaximized: async () => inServer || ((await (await current())?.isMaximized()) ?? false),
  onResized: async (cb: () => void) => (await current())?.onResized(cb),
  setAlwaysOnTop: async (on: boolean) => (await current())?.setAlwaysOnTop(on),
};

/** Folder picker (plugin-dialog). Returns null when cancelled or outside Tauri. On a server, the
 *  folder is one on the server, typed in. */
export async function pickFolder(defaultPath?: string): Promise<string | null> {
  if (inServer) return askServerPath(t("A folder on the server"), defaultPath);
  if (!inTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ directory: true, multiple: false, defaultPath });
  return typeof r === "string" ? r : null;
}

export async function pickFile(filters: { name: string; extensions: string[] }[]): Promise<string | null> {
  if (inServer) return askServerPath(t("A file on the server"));
  if (!inTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ directory: false, multiple: false, filters });
  return typeof r === "string" ? r : null;
}

export async function pickSavePath(defaultPath: string, filters: { name: string; extensions: string[] }[]): Promise<string | null> {
  if (inServer) return askServerPath(t("Where on the server to save it"), defaultPath);
  if (!inTauri) return null;
  const { save } = await import("@tauri-apps/plugin-dialog");
  return save({ defaultPath, filters });
}

// The clipboard goes through Rust in the app: WebView2 would show a permission prompt
// for navigator.clipboard.readText().
export async function copyText(text: string) {
  try {
    if (inTauri) {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("clipboard_write", { text });
    } else if (navigator.clipboard) {
      await navigator.clipboard.writeText(text);
    } else {
      // A page served over plain HTTP from another computer (Prism on a server) has no
      // navigator.clipboard: the old way still copies.
      return copyWithSelection(text);
    }
    return true;
  } catch {
    return false;
  }
}

function copyWithSelection(text: string): boolean {
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  try {
    return document.execCommand("copy");
  } finally {
    area.remove();
  }
}

export async function readClipboardText(): Promise<string> {
  try {
    if (inTauri) {
      const { invoke } = await import("@tauri-apps/api/core");
      return await invoke<string>("clipboard_read");
    }
    // The website's demo never asks to read the visitor's clipboard.
    if (demoHost()) return "";
    return await navigator.clipboard.readText();
  } catch {
    return "";
  }
}
