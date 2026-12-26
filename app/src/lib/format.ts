// Human-readable formatting helpers (sizes, speeds, durations, dates).

import { getLocale, isJalaliCalendar, t } from "./i18n";
import { dateToJalali, formatJalaliNamed, isoToJalaliNamed, isoToJalaliNumeric } from "./jalali";
import type { SpeedUnit } from "./types";

const UNITS = ["B", "KB", "MB", "GB", "TB"];
const BIT_UNITS = ["bps", "Kbps", "Mbps", "Gbps", "Tbps"];

let speedUnit: SpeedUnit = "bytes";

export function setSpeedUnit(unit: SpeedUnit | undefined): SpeedUnit {
  speedUnit = unit === "bits" ? "bits" : "bytes";
  return speedUnit;
}

export function getSpeedUnit(): SpeedUnit {
  return speedUnit;
}

export function formatZeroSpeed(): string {
  return speedUnit === "bits" ? "0 bps" : "0 B/s";
}

export function formatBytes(n?: number | null, digits = 1): string {
  if (n == null || !Number.isFinite(n)) return "—";
  if (n < 1024) return `${Math.round(n)} B`;
  let v = n;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(digits)} ${UNITS[i]}`;
}

export function formatSpeed(bps?: number | null): string {
  if (!bps) return "—";
  if (speedUnit === "bits") {
    let v = bps * 8;
    let i = 0;
    while (v >= 1000 && i < BIT_UNITS.length - 1) {
      v /= 1000;
      i++;
    }
    if (i === 0) return `${Math.round(v)} ${BIT_UNITS[0]}`;
    return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${BIT_UNITS[i]}`;
  }
  return `${formatBytes(bps)}/s`;
}

export function formatDuration(secs?: number | null): string {
  if (secs == null || !Number.isFinite(secs)) return "—";
  const s = Math.max(0, Math.round(secs));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${String(s % 60).padStart(2, "0")}s`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${String(m % 60).padStart(2, "0")}m`;
  return `${Math.floor(h / 24)}d ${h % 24}h`;
}

/** Media duration as h:mm:ss / m:ss. */
export function formatClock(secs?: number | null): string {
  if (secs == null) return "";
  const s = Math.round(secs);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

export function formatDate(ms?: number | null): string {
  if (!ms) return "—";
  const d = new Date(ms);
  const now = new Date();
  const sameDay = d.toDateString() === now.toDateString();
  const yesterday = new Date(now.getTime() - 86_400_000).toDateString() === d.toDateString();
  const time = d.toLocaleTimeString(getLocale(), { hour: "2-digit", minute: "2-digit" });
  if (sameDay) return t("Today {time}", { time });
  if (yesterday) return t("Yesterday {time}", { time });
  if (isJalaliCalendar()) {
    const j = dateToJalali(d);
    const nowJ = dateToJalali(now);
    return formatJalaliNamed(j, j.jy !== nowJ.jy);
  }
  return d.toLocaleDateString(getLocale(), { day: "numeric", month: "short", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}

/** Formats an ISO Gregorian date (`YYYY-MM-DD`) as numeric Jalali when active, else as-is. */
export function formatDateKey(iso: string): string {
  return isJalaliCalendar() ? isoToJalaliNumeric(iso) : iso;
}

/** Formats a schedule timestamp (`YYYY-MM-DD HH:MM`) with Jalali date when active, else as-is. */
export function formatScheduleDateTime(dt: string): string {
  if (!isJalaliCalendar()) return dt;
  const m = /^(\d{4}-\d{2}-\d{2})\s+(.+)$/.exec(dt.trim());
  return m ? `${isoToJalaliNumeric(m[1])} ${m[2]}` : dt;
}

/** Formats an ISO Gregorian date (`YYYY-MM-DD`) as short day + month ("2 Dec" / "12 آذر"). */
export function formatDayLabel(iso: string): string {
  if (isJalaliCalendar()) return isoToJalaliNamed(iso, false);
  return new Intl.DateTimeFormat(getLocale(), { day: "numeric", month: "short" }).format(new Date(`${iso}T12:00:00`));
}

/** Formats an ISO Gregorian date (`YYYY-MM-DD`) with full month name and year. */
export function formatFullDate(iso: string): string {
  if (isJalaliCalendar()) return isoToJalaliNamed(iso, true);
  return new Date(`${iso}T12:00:00`).toLocaleDateString(getLocale(), { day: "numeric", month: "long", year: "numeric" });
}

/** How long ago `ms` was, for a status line: "just now", "5 min ago", then the date (#291). */
export function formatAgo(ms: number, now = Date.now()): string {
  const secs = Math.max(0, now - ms) / 1000;
  if (secs < 60) return t("just now");
  if (secs < 3600) return t("{count} min ago", { count: Math.floor(secs / 60) });
  return formatDate(ms);
}

export function percent(done: number, total?: number | null): number | null {
  if (!total || total <= 0) return null;
  return Math.min(100, (done / total) * 100);
}

/**
 * Parse a speed string into bytes/s, returning `null` when invalid.
 * - `bps` (any case, e.g. `10 Mbps`, `500 kbps`) or lowercase `b`/`b/s` without `i` (e.g. `10 Mb`,
 *   `800 kb/s`) are treated as decimal bits/s and divided by 8.
 * - Uppercase `B`/`B/s`, IEC `iB` (`MiB/s`, `KiB`), bare prefixes (`5M`, `800k`), or plain numbers
 *   (`500`) are treated as binary bytes/s (1024-based).
 */
export function tryParseRate(input: string): number | null {
  const trimmed = input.trim();
  if (!trimmed) return 0;
  const m = trimmed.match(/^(\d+(?:\.\d+)?)\s*([kmgKMG]?)(i?)(bps|b|B)?(\/s)?$/);
  if (!m) return null;
  const num = parseFloat(m[1]!);
  if (!Number.isFinite(num) || num < 0) return null;
  if (num === 0) return 0;
  const prefix = (m[2] ?? "").toLowerCase() as "" | "k" | "m" | "g";
  const iec = m[3] === "i";
  const unit = m[4] ?? "";
  const perSec = Boolean(m[5]);
  // Reject invalid combinations like "10 Mbps/s" or "10 ibps".
  if (unit.toLowerCase() === "bps" && (perSec || iec)) return null;
  if (iec && !unit) return null;
  const isBits = !iec && (unit.toLowerCase() === "bps" || unit === "b");
  if (isBits) {
    const dec = { "": 1, k: 1_000, m: 1_000_000, g: 1_000_000_000 }[prefix];
    return Math.max(1, Math.round((num * dec) / 8));
  }
  const bin = { "": 1, k: 1024, m: 1024 ** 2, g: 1024 ** 3 }[prefix];
  return Math.round(num * bin);
}

/** Parse "5M", "800k", "2.5 MB/s", "10 Mbps" etc. into bytes/s (0 on failure). */
export function parseRate(input: string): number {
  return tryParseRate(input) ?? 0;
}

export function fileExtension(name: string): string {
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

export function hostOf(url?: string | null): string {
  if (!url) return "";
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}
