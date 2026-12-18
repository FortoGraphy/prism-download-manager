// Web links: opened in the user's browser (a new tab in the browser preview).

import { inTauri } from "./api";

/** Prism on GitHub. */
export const REPO_URL = "https://github.com/FortoGraphy/prism-download-manager";

/** The invitation to the Prism server on Discord (it doesn't run out). */
export const DISCORD_URL = "https://discord.gg/ftQqvC27PB";

export async function openUrl(url: string) {
  if (inTauri) {
    const opener = await import("@tauri-apps/plugin-opener");
    await opener.openUrl(url);
  } else {
    window.open(url, "_blank", "noopener");
  }
}
