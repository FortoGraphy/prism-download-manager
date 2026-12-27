// Human-readable formatting helpers (sizes, speeds, durations, dates).

import { getLocale, isJalaliCalendar, t } from "./i18n";
import { dateToJalali, formatJalaliNamed, isoToJalaliNamed, isoToJalaliNumeric } from "./jalali";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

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

/** Rates are stored in bytes/s; Mb/s uses decimal megabits (1 Mb = 1,000,000 bits). */
export function formatSpeed(bps?: number | null, megabits = false, showZero = false): string {
  if (bps == null || !Number.isFinite(bps) || bps < 0 || (!showZero && bps === 0)) return "—";
  if (!megabits) return `${formatBytes(bps)}/s`;
  const mb = bps * 8 / 1_000_000;
  if (mb > 0 && mb < 0.001) return "<0.001 Mb/s";
  return `${Number(mb.toFixed(mb < 1 ? 3 : 1))} Mb/s`;
}

/** Keep all integer bytes/s representable when editing a limiter in Mb/s. */
export function formatRateInput(bps: number, megabits: boolean): string {
  if (bps <= 0) return "";
  return megabits ? `${Number((bps * 8 / 1_000_000).toFixed(6))} Mb/s` : formatSpeed(bps);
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

/** Parse "5M", "800k", "2.5 MB" etc. into bytes/s (0 on failure). */
export function parseRate(input: string): number {
  // Explicit Mb/s is case-sensitive, so the existing MB/s (bytes) syntax stays unchanged.
  const bits = input.trim().match(/^(\d+(?:\.\d+)?)\s*Mb\/s$/);
  if (bits) return Math.round(Number(bits[1]) * 1_000_000 / 8);
  const m = input.trim().match(/^(\d+(?:\.\d+)?)\s*([kmg]?)(?:i?b)?(?:\/s)?$/i);
  if (!m) return 0;
  const mult = { "": 1, k: 1024, m: 1024 ** 2, g: 1024 ** 3 }[m[2].toLowerCase() as "" | "k" | "m" | "g"];
  return Math.round(parseFloat(m[1]) * mult);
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
