// Pure per-column filter types, matching logic, sanitization, and label helpers
// for the main download table.

import type { ColumnKey } from "./columns";
import { fileExtension, formatDateKey } from "./format";
import { t, tk } from "./i18n";
import { displayName, progressOf } from "./present";
import type { Category, DownloadItem, Progress, Status } from "./types";

export type SizeBucket = "lt10m" | "10m_100m" | "100m_1g" | "gt1g" | "unknown";
export type ProgressBucket = "0" | "1_50" | "50_99" | "100" | "unknown";
export type SpeedBucket = "idle" | "lt1m" | "1m_10m" | "gt10m";
export type EtaBucket = "lt1m" | "1m_10m" | "10m_60m" | "gt1h" | "unknown";
export type DatePreset = "today" | "7d" | "30d" | "never";
export type DescriptionMode = "any" | "nonempty" | "empty";

export interface DateFilter {
  preset?: DatePreset;
  from?: string;
  to?: string;
}

export interface ColumnFilters {
  name?: string;
  size?: SizeBucket[];
  status?: Status[];
  progress?: ProgressBucket[];
  speed?: SpeedBucket[];
  eta?: EtaBucket[];
  lastTry?: DateFilter;
  added?: DateFilter;
  saveDir?: string[];
  category?: string[];
  description?: { text?: string; mode?: DescriptionMode };
}

const MB = 1024 * 1024;
const GB = 1024 * MB;
const DAY_MS = 86_400_000;

export const SIZE_OPTIONS: readonly { value: SizeBucket; label: string }[] = [
  { value: "lt10m", label: tk("Under 10 MB") },
  { value: "10m_100m", label: tk("10–100 MB") },
  { value: "100m_1g", label: tk("100 MB – 1 GB") },
  { value: "gt1g", label: tk("Over 1 GB") },
  { value: "unknown", label: tk("Unknown size") },
];

export const STATUS_FILTER_OPTIONS: readonly { value: Status; label: string }[] = [
  { value: "downloading", label: tk("Downloading") },
  { value: "connecting", label: tk("Connecting") },
  { value: "retrying", label: tk("Retrying") },
  { value: "processing", label: tk("Processing") },
  { value: "queued", label: tk("Queued") },
  { value: "paused", label: tk("Paused") },
  { value: "idle", label: tk("Stopped") },
  { value: "completed", label: tk("Completed") },
  { value: "failed", label: tk("Failed") },
];

export const PROGRESS_OPTIONS: readonly { value: ProgressBucket; label: string }[] = [
  { value: "0", label: tk("0%") },
  { value: "1_50", label: tk("1–49%") },
  { value: "50_99", label: tk("50–99%") },
  { value: "100", label: tk("100%") },
  { value: "unknown", label: tk("Unknown") },
];

export const SPEED_OPTIONS: readonly { value: SpeedBucket; label: string }[] = [
  { value: "idle", label: tk("Idle") },
  { value: "lt1m", label: tk("Under 1 MB/s") },
  { value: "1m_10m", label: tk("1–10 MB/s") },
  { value: "gt10m", label: tk("Over 10 MB/s") },
];

export const ETA_OPTIONS: readonly { value: EtaBucket; label: string }[] = [
  { value: "lt1m", label: tk("Under 1 min") },
  { value: "1m_10m", label: tk("1–10 min") },
  { value: "10m_60m", label: tk("10–60 min") },
  { value: "gt1h", label: tk("Over 1 hour") },
  { value: "unknown", label: tk("Unknown") },
];

export const DATE_PRESET_OPTIONS: readonly { value: DatePreset; label: string }[] = [
  { value: "today", label: tk("Today") },
  { value: "7d", label: tk("Last 7 days") },
  { value: "30d", label: tk("Last 30 days") },
  { value: "never", label: tk("No date") },
];

const SIZE_SET = new Set<string>(SIZE_OPTIONS.map((o) => o.value));
const STATUS_SET = new Set<string>(STATUS_FILTER_OPTIONS.map((o) => o.value));
const PROGRESS_SET = new Set<string>(PROGRESS_OPTIONS.map((o) => o.value));
const SPEED_SET = new Set<string>(SPEED_OPTIONS.map((o) => o.value));
const ETA_SET = new Set<string>(ETA_OPTIONS.map((o) => o.value));
const DATE_PRESET_SET = new Set<string>(DATE_PRESET_OPTIONS.map((o) => o.value));
const DESC_MODES = new Set<string>(["any", "nonempty", "empty"]);
const ISO_RE = /^\d{4}-\d{2}-\d{2}$/;

/** Returns true if a specific column currently has an active filter. */
export function isColumnFilterActive(filters: ColumnFilters, key: ColumnKey): boolean {
  switch (key) {
    case "name":
      return !!filters.name?.trim();
    case "size":
      return !!filters.size?.length;
    case "status":
      return !!filters.status?.length;
    case "progress":
      return !!filters.progress?.length;
    case "speed":
      return !!filters.speed?.length;
    case "eta":
      return !!filters.eta?.length;
    case "lastTry":
      return isDateFilterActive(filters.lastTry);
    case "added":
      return isDateFilterActive(filters.added);
    case "saveDir":
      return !!filters.saveDir?.length;
    case "category":
      return !!filters.category?.length;
    case "description":
      return !!filters.description?.text?.trim() || (!!filters.description?.mode && filters.description.mode !== "any");
  }
}

function isDateFilterActive(df?: DateFilter): boolean {
  return !!df && (!!df.preset || !!df.from || !!df.to);
}

/** Returns true when at least one column filter is active. */
export function hasColumnFilters(filters: ColumnFilters | undefined | null): boolean {
  if (!filters) return false;
  return activeFilterKeys(filters).length > 0;
}

const FILTER_ORDER: ColumnKey[] = [
  "name",
  "size",
  "status",
  "progress",
  "speed",
  "eta",
  "lastTry",
  "added",
  "saveDir",
  "category",
  "description",
];

/** Ordered list of columns with an active filter. */
export function activeFilterKeys(filters: ColumnFilters): ColumnKey[] {
  return FILTER_ORDER.filter((k) => isColumnFilterActive(filters, k));
}

function matchesName(item: DownloadItem, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const name = item.fileName.toLowerCase();
  if (q.startsWith(".") && !q.includes(" ")) {
    const ext = q.slice(1);
    return fileExtension(name) === ext || name.includes(q);
  }
  return name.includes(q);
}

function sizeBucketOf(bytes?: number | null): SizeBucket {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "unknown";
  if (bytes < 10 * MB) return "lt10m";
  if (bytes < 100 * MB) return "10m_100m";
  if (bytes < GB) return "100m_1g";
  return "gt1g";
}

function progressBucketOf(item: DownloadItem, progress?: Progress | null): ProgressBucket {
  const { pct } = progressOf(item, progress);
  if (pct == null || !Number.isFinite(pct)) return "unknown";
  if (pct >= 100 || item.status === "completed") return "100";
  if (pct <= 0) return "0";
  if (pct < 50) return "1_50";
  return "50_99";
}

function speedBucketOf(progress?: Progress | null): SpeedBucket {
  const bps = progress?.speed ?? 0;
  if (!bps || bps <= 0) return "idle";
  if (bps < MB) return "lt1m";
  if (bps < 10 * MB) return "1m_10m";
  return "gt10m";
}

function etaBucketOf(progress?: Progress | null): EtaBucket {
  const secs = progress?.etaSecs;
  if (secs == null || !Number.isFinite(secs) || secs < 0) return "unknown";
  if (secs < 60) return "lt1m";
  if (secs < 600) return "1m_10m";
  if (secs < 3600) return "10m_60m";
  return "gt1h";
}

function startOfLocalDay(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

function parseIsoDayBounds(iso: string): [number, number] | null {
  if (!ISO_RE.test(iso)) return null;
  const [y, m, d] = iso.split("-").map(Number);
  const start = new Date(y!, m! - 1, d!).getTime();
  const end = new Date(y!, m! - 1, d!, 23, 59, 59, 999).getTime();
  if (!Number.isFinite(start)) return null;
  return [start, end];
}

function matchesDate(ms: number | null | undefined, df: DateFilter, now: number): boolean {
  if (df.preset === "never") return !ms;
  if (!ms) return false;
  if (df.preset === "today") {
    const start = startOfLocalDay(now);
    return ms >= start && ms < start + DAY_MS;
  }
  if (df.preset === "7d") {
    const start = startOfLocalDay(now) - 6 * DAY_MS;
    return ms >= start;
  }
  if (df.preset === "30d") {
    const start = startOfLocalDay(now) - 29 * DAY_MS;
    return ms >= start;
  }
  if (df.from) {
    const bounds = parseIsoDayBounds(df.from);
    if (bounds && ms < bounds[0]) return false;
  }
  if (df.to) {
    const bounds = parseIsoDayBounds(df.to);
    if (bounds && ms > bounds[1]) return false;
  }
  return true;
}

/**
 * Returns true if `item` (with optional live `progress`) matches every active column filter.
 * Multiple columns combine with AND; multiple choices within a single column combine with OR.
 */
export function matchesColumnFilters(
  item: DownloadItem,
  progress: Progress | null | undefined,
  filters: ColumnFilters,
  now = Date.now(),
): boolean {
  if (filters.name?.trim() && !matchesName(item, filters.name)) return false;
  if (filters.size?.length) {
    const size = progress?.size ?? item.size;
    if (!filters.size.includes(sizeBucketOf(size))) return false;
  }
  if (filters.status?.length) {
    const status = progress?.status ?? item.status;
    if (!filters.status.includes(status)) return false;
  }
  if (filters.progress?.length) {
    if (!filters.progress.includes(progressBucketOf(item, progress))) return false;
  }
  if (filters.speed?.length) {
    if (!filters.speed.includes(speedBucketOf(progress))) return false;
  }
  if (filters.eta?.length) {
    if (!filters.eta.includes(etaBucketOf(progress))) return false;
  }
  if (filters.lastTry && isDateFilterActive(filters.lastTry)) {
    if (!matchesDate(item.lastTryAt, filters.lastTry, now)) return false;
  }
  if (filters.added && isDateFilterActive(filters.added)) {
    if (!matchesDate(item.addedAt, filters.added, now)) return false;
  }
  if (filters.saveDir?.length) {
    if (!filters.saveDir.includes(item.saveDir)) return false;
  }
  if (filters.category?.length) {
    if (!filters.category.includes(item.category)) return false;
  }
  if (filters.description) {
    const desc = (item.description ?? "").trim();
    if (filters.description.mode === "nonempty" && !desc) return false;
    if (filters.description.mode === "empty" && desc) return false;
    const q = filters.description.text?.trim().toLowerCase();
    if (q && !desc.toLowerCase().includes(q)) return false;
  }
  return true;
}

/** Validates untrusted JSON loaded from localStorage so old/corrupt shapes never crash the UI. */
export function sanitizeColumnFilters(raw: unknown): ColumnFilters {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const r = raw as Record<string, unknown>;
  const out: ColumnFilters = {};
  const pickList = <T extends string>(v: unknown, allow?: Set<string>): T[] | undefined => {
    if (!Array.isArray(v)) return undefined;
    const list = v.filter((x): x is T => typeof x === "string" && (!allow || allow.has(x)));
    return list.length ? [...new Set(list)] : undefined;
  };
  const pickDate = (v: unknown): DateFilter | undefined => {
    if (!v || typeof v !== "object" || Array.isArray(v)) return undefined;
    const d = v as Record<string, unknown>;
    const df: DateFilter = {};
    if (typeof d.preset === "string" && DATE_PRESET_SET.has(d.preset)) df.preset = d.preset as DatePreset;
    if (typeof d.from === "string" && ISO_RE.test(d.from)) df.from = d.from;
    if (typeof d.to === "string" && ISO_RE.test(d.to)) df.to = d.to;
    return isDateFilterActive(df) ? df : undefined;
  };
  if (typeof r.name === "string" && r.name.trim()) out.name = r.name;
  const size = pickList<SizeBucket>(r.size, SIZE_SET);
  if (size) out.size = size;
  const status = pickList<Status>(r.status, STATUS_SET);
  if (status) out.status = status;
  const progress = pickList<ProgressBucket>(r.progress, PROGRESS_SET);
  if (progress) out.progress = progress;
  const speed = pickList<SpeedBucket>(r.speed, SPEED_SET);
  if (speed) out.speed = speed;
  const eta = pickList<EtaBucket>(r.eta, ETA_SET);
  if (eta) out.eta = eta;
  const lastTry = pickDate(r.lastTry);
  if (lastTry) out.lastTry = lastTry;
  const added = pickDate(r.added);
  if (added) out.added = added;
  const saveDir = pickList<string>(r.saveDir);
  if (saveDir) out.saveDir = saveDir;
  const category = pickList<string>(r.category);
  if (category) out.category = category;
  if (r.description && typeof r.description === "object" && !Array.isArray(r.description)) {
    const d = r.description as Record<string, unknown>;
    const text = typeof d.text === "string" && d.text.trim() ? d.text : undefined;
    const mode = typeof d.mode === "string" && DESC_MODES.has(d.mode) && d.mode !== "any" ? (d.mode as DescriptionMode) : undefined;
    if (text || mode) out.description = { ...(text ? { text } : {}), ...(mode ? { mode } : {}) };
  }
  return out;
}

function describeDate(df: DateFilter): string {
  if (df.preset) {
    const opt = DATE_PRESET_OPTIONS.find((o) => o.value === df.preset);
    if (opt) return t(opt.label);
  }
  if (df.from && df.to) return `${formatDateKey(df.from)} – ${formatDateKey(df.to)}`;
  if (df.from) return `≥ ${formatDateKey(df.from)}`;
  if (df.to) return `≤ ${formatDateKey(df.to)}`;
  return "";
}

function summarizeList<T extends string>(values: readonly T[], options: readonly { value: T; label: string }[]): string {
  if (values.length === 1) {
    const opt = options.find((o) => o.value === values[0]);
    return opt ? t(opt.label) : values[0]!;
  }
  return t("{count} selected", { count: values.length });
}

/** Short localized summary for the active-filter chip of column `key`. */
export function describeColumnFilter(key: ColumnKey, filters: ColumnFilters, categories: readonly Category[]): string {
  switch (key) {
    case "name":
      return filters.name?.trim() ?? "";
    case "size":
      return filters.size ? summarizeList(filters.size, SIZE_OPTIONS) : "";
    case "status":
      return filters.status ? summarizeList(filters.status, STATUS_FILTER_OPTIONS) : "";
    case "progress":
      return filters.progress ? summarizeList(filters.progress, PROGRESS_OPTIONS) : "";
    case "speed":
      return filters.speed ? summarizeList(filters.speed, SPEED_OPTIONS) : "";
    case "eta":
      return filters.eta ? summarizeList(filters.eta, ETA_OPTIONS) : "";
    case "lastTry":
      return filters.lastTry ? describeDate(filters.lastTry) : "";
    case "added":
      return filters.added ? describeDate(filters.added) : "";
    case "saveDir": {
      const dirs = filters.saveDir ?? [];
      if (dirs.length === 1) {
        const parts = dirs[0]!.split(/[\\/]/).filter(Boolean);
        return parts[parts.length - 1] ?? dirs[0]!;
      }
      return t("{count} selected", { count: dirs.length });
    }
    case "category": {
      const cats = filters.category ?? [];
      if (cats.length === 1) {
        const cat = categories.find((c) => c.id === cats[0]);
        return cat ? displayName(cat.name) : cats[0]!;
      }
      return t("{count} selected", { count: cats.length });
    }
    case "description": {
      const d = filters.description;
      if (!d) return "";
      if (d.text?.trim()) return d.text.trim();
      if (d.mode === "nonempty") return t("Has description");
      if (d.mode === "empty") return t("No description");
      return "";
    }
  }
}
