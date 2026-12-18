// Announcements from Prism's authors: a small JSON feed (see announcements.rs), shown one at a
// time in a window like What's new. This decides which one to show and reads its texts in the
// user's language.

import type { IconName } from "../design/icons";
import { ICON_NAMES } from "../design/icons/names";
import { versionNewer } from "./version";

/** A text, or the same text in several languages: `{ "en": "…", "cs": "…" }`. */
export type Text = string | Record<string, string>;

export interface AnnouncementButton {
  label: Text;
  url: string;
  /** One of Prism's icons, or an emoji. */
  icon?: string;
  /** "primary" stands out (the accent, or `color`); the rest are quieter. */
  style?: "primary" | "secondary";
  /** The button's own colour, `#rrggbb` (Discord's blurple, Ko-fi's blue…). */
  color?: string;
}

export type Block =
  | { type: "text"; text: Text }
  | { type: "image"; src: string; alt?: Text }
  | { type: "list"; items: Text[] }
  | { type: "note"; text: Text; icon?: string };

export interface Announcement {
  id: string;
  title: Text;
  subtitle?: Text;
  /** One of Prism's icons, or an emoji, in the round badge at the top. */
  icon?: string;
  /** A picture at the top instead of the badge (https only). */
  image?: string;
  imageAlt?: Text;
  /** The badge's colour, `#rrggbb`. */
  color?: string;
  /** Paragraphs (plain strings) and blocks. */
  body?: (Text | Block)[];
  buttons?: AnnouncementButton[];
  /** Shown from and until these days (YYYY-MM-DD, inclusive). */
  from?: string;
  until?: string;
  /** Only in these versions of Prism (inclusive). */
  minVersion?: string;
  maxVersion?: string;
  platforms?: ("windows" | "macos" | "linux")[];
  /** Only to people using Prism in these languages. */
  languages?: string[];
}

export interface Context {
  version: string;
  language: string;
  platform: "windows" | "macos" | "linux";
  /** Today, YYYY-MM-DD. */
  today: string;
  seen: readonly string[];
}

/** The text in the user's language: exact, then its base ("pt" for "pt-BR"), then English. */
export function textOf(value: Text | undefined, language: string): string {
  if (value == null) return "";
  if (typeof value === "string") return value;
  const base = language.split("-")[0];
  return value[language] ?? value[base] ?? value.en ?? Object.values(value)[0] ?? "";
}

/** An address that may be opened or shown: https only. */
export function safeUrl(url: unknown): string | null {
  if (typeof url !== "string") return null;
  try {
    const u = new URL(url.trim());
    return u.protocol === "https:" ? u.href : null;
  } catch {
    return null;
  }
}

/** A colour that may be used: `#rgb` or `#rrggbb`. */
export function safeColor(color: unknown): string | null {
  return typeof color === "string" && /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(color.trim()) ? color.trim() : null;
}

/** A Prism icon's name, or null for anything else (then it's shown as text: an emoji). */
export function iconName(icon: string | undefined): IconName | null {
  return icon && (ICON_NAMES as readonly string[]).includes(icon) ? (icon as IconName) : null;
}

const day = (s: string | undefined) => (s && /^\d{4}-\d{2}-\d{2}/.test(s) ? s.slice(0, 10) : null);

/** Whether `a` is for this user now. */
export function eligible(a: Announcement, c: Context): boolean {
  if (!a || typeof a.id !== "string" || !a.id || c.seen.includes(a.id)) return false;
  if (!textOf(a.title, c.language)) return false;
  const from = day(a.from);
  const until = day(a.until);
  if (from && c.today < from) return false;
  if (until && c.today > until) return false;
  if (a.minVersion && versionNewer(a.minVersion, c.version)) return false;
  if (a.maxVersion && versionNewer(c.version, a.maxVersion)) return false;
  if (Array.isArray(a.platforms) && a.platforms.length && !a.platforms.includes(c.platform)) return false;
  if (Array.isArray(a.languages) && a.languages.length) {
    const base = c.language.split("-")[0];
    if (!a.languages.includes(c.language) && !a.languages.includes(base)) return false;
  }
  return true;
}

/** The announcement to show now: the first one in the feed that's for this user. */
export function nextAnnouncement(feed: unknown, c: Context): Announcement | null {
  const list = (feed as { announcements?: unknown } | null)?.announcements;
  if (!Array.isArray(list)) return null;
  return (list as Announcement[]).find((a) => eligible(a, c)) ?? null;
}

/** The ids kept as seen: the newest 200. */
export function markSeen(seen: readonly string[], id: string): string[] {
  return [...seen.filter((x) => x !== id), id].slice(-200);
}

/** A sample, for trying the window in the browser preview (`?announce=demo`). */
export const SAMPLE: Announcement = {
  id: "sample",
  title: { en: "Prism has a Discord server", cs: "Prism má Discord server" },
  subtitle: { en: "Come say hi 👋", cs: "Přijď pozdravit 👋" },
  icon: "💬",
  color: "#5865F2",
  body: [
    { en: "Ask questions, share ideas and hear about new versions first.", cs: "Ptej se, sdílej nápady a dozvíš se o nových verzích jako první." },
    { type: "list", items: [{ en: "Help with downloads and videos", cs: "Pomoc se stahováním a videi" }, { en: "Ideas for what comes next", cs: "Nápady, co přidat dál" }] },
  ],
  buttons: [
    { label: { en: "Join the Discord", cs: "Přidat se na Discord" }, url: "https://discord.com", icon: "message", style: "primary", color: "#5865F2" },
    { label: { en: "Support on Ko-fi", cs: "Podpořit na Ko-fi" }, url: "https://ko-fi.com", icon: "☕" },
  ],
};
