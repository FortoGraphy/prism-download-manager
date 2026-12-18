// "Open when finished" (#391): which finished files may open by themselves.

import type { Settings } from "./types";

/** Types that never open by themselves: programs, installers, scripts, shortcuts and anything
 * else the system would run rather than show. The same list as `NEVER_OPEN` in
 * crates/prism-core/src/settings.rs, which checks it again before anything opens. */
export const NEVER_OPEN: readonly string[] = [
  // Windows programs, installers and what runs them.
  "exe", "com", "scr", "pif", "cpl", "msc", "msi", "msp", "mst", "msix", "msixbundle", "appx",
  "appxbundle", "appinstaller", "application", "appref-ms", "gadget", "dll", "ocx", "sys", "drv",
  "efi",
  // Scripts and the shell.
  "bat", "cmd", "ps1", "psm1", "psd1", "ps1xml", "psc1", "psc2", "vbs", "vbe", "js", "jse",
  "wsf", "wsh", "wsc", "ws", "hta", "sct", "shb", "shs", "msh", "msh1", "msh2", "mshxml",
  "msh1xml", "msh2xml", "py", "pyw", "pyc", "pyz", "pl", "rb", "php", "lua", "tcl", "jar",
  "class", "sh", "bash", "zsh", "ksh", "csh", "fish", "command", "tool", "run", "bin", "out",
  "elf", "so", "dylib",
  // Shortcuts, settings and links that run something.
  "lnk", "url", "website", "scf", "inf", "ins", "isp", "reg", "library-ms", "searchconnector-ms",
  "settingcontent-ms", "diagcab", "xbap", "xll", "chm", "hlp", "desktop", "webloc", "inetloc",
  "fileloc",
  // macOS and Linux apps and installers.
  "app", "dmg", "pkg", "mpkg", "prefpane", "kext", "workflow", "action", "scpt", "applescript",
  "terminal", "deb", "rpm", "appimage", "flatpak", "flatpakref", "snap", "apk", "apks", "xapk",
  // Disk images, which open by being mounted.
  "iso", "img", "vhd", "vhdx",
];

/** The lower-case type of a file name ("" when it has none). */
export function fileType(name: string): string {
  const base = (name.split(/[\\/]/).pop() ?? name).replace(/[. ]+$/, "");
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(dot + 1).toLowerCase() : "";
}

/** A type as typed in Settings ("*.PDF", ".pdf", " pdf ") the way it's kept ("pdf"). */
export function normalizeType(input: string): string {
  return input.trim().replace(/^\*?\.+/, "").trim().toLowerCase();
}

/** Whether a type ("exe") is one that never opens by itself. */
export function neverOpens(type: string): boolean {
  const t = normalizeType(type);
  return !t || NEVER_OPEN.includes(t);
}

/** Whether "Open when finished" starts ticked for a file of this name: the setting is on, its
 * type is listed, and it isn't a program. */
export function opensByDefault(fileName: string, downloads: Pick<Settings["downloads"], "openWhenFinished" | "openTypes"> | undefined): boolean {
  if (!downloads?.openWhenFinished) return false;
  const type = fileType(fileName);
  return !neverOpens(type) && (downloads.openTypes ?? []).some((t) => normalizeType(t) === type);
}

/** Whether the "Open when finished" box is offered for a file of this name at all. */
export function mayOpen(fileName: string): boolean {
  return !neverOpens(fileType(fileName));
}
