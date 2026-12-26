/** Finished-download toast: local setting, watcher rules and message shapes (no DOM/API). */
import type { ProgressItem } from './protocol';

/** Extension-local setting: show a toast in the page when a download finishes or fails. On by default. */
export const TOAST_KEY = 'prism.finishedToast';
/** Session storage key for the watch state, so a restarted MV3 worker resumes watching. */
export const WATCH_KEY = 'prism.finishWatch';
export const TOAST_MS = 6_000;
export const TOAST_GRACE_MS = 120_000;
export const TOAST_POLL_MS = 2_000;
const FINISHED_SKEW_MS = 1_500;
const MAX_ANNOUNCED = 200;

export function toastEnabled(value: unknown): boolean {
  return value !== false;
}

/** Replies to a handoff request count only with an explicit `accepted: true`. */
export function handoffAccepted(reply: { accepted?: unknown } | null | undefined): boolean {
  return reply?.accepted === true;
}

export type ToastOutcome = 'completed' | 'failed';

export interface ToastFile {
  fileName: string;
  size: number | null;
  /** Why the download failed (failed toasts only). */
  error?: string | null;
}

/** Content script message (background → content, top frame). */
export interface DownloadToastMessage {
  kind: 'downloadToast';
  outcome: ToastOutcome;
  files: ToastFile[];
  /** How many downloads finished; more than `files.length` → "+N more" on the toast. */
  count: number;
}

export interface ToastAction {
  label: string;
  run: () => void;
}

export interface WatchTarget {
  tabId?: number;
  incognito: boolean;
}

/** What the watcher persists between MV3 worker starts. */
export interface WatchSnapshot {
  target: WatchTarget;
  since: number;
  handoffAt: number;
  announced: string[];
}

/** What the watcher needs from its host (delegates, so the rules stay testable). */
export interface FinishDelegate {
  /** Whether the user still wants toasts. */
  enabled(): Promise<boolean>;
  /** The app's progress items; `undefined` on an app without them (old app). */
  status(): Promise<ProgressItem[] | undefined>;
  /** Deliver one toast for the handoff's tab. */
  toast(target: WatchTarget, message: DownloadToastMessage): void;
  /** Stored watch state from a previous worker start (untrusted: validated on restore). */
  load?(): Promise<unknown>;
  /** Persist the watch state, or clear it with `undefined`. */
  save?(snapshot: WatchSnapshot | undefined): Promise<void>;
}

export interface FinishWatcherOptions {
  intervalMs?: number;
  graceMs?: number;
  maxMs?: number;
  now?: () => number;
}

const ONGOING = new Set(['queued', 'connecting', 'downloading', 'retrying', 'paused', 'processing']);

/** Completions and failures that belong to a handoff and weren't announced yet. */
export function newlyFinished(items: ProgressItem[], since: number, announced: Set<string>): ProgressItem[] {
  return items.filter(
    (i) =>
      (i.status === 'completed' || i.status === 'failed') &&
      typeof i.finishedAt === 'number' &&
      i.finishedAt >= since - FINISHED_SKEW_MS &&
      !announced.has(i.id),
  );
}

/** Validated stored state; damaged or missing storage is ignored like an empty watch. */
function parseSnapshot(raw: unknown): WatchSnapshot | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const r = raw as Record<string, unknown>;
  if (typeof r.since !== 'number' || !Number.isFinite(r.since) || r.since < 0) return undefined;
  if (typeof r.handoffAt !== 'number' || !Number.isFinite(r.handoffAt) || r.handoffAt < 0) return undefined;
  if (!r.target || typeof r.target !== 'object') return undefined;
  const t = r.target as Record<string, unknown>;
  if (typeof t.incognito !== 'boolean') return undefined;
  const tabId = t.tabId;
  if (tabId !== undefined && (typeof tabId !== 'number' || !Number.isInteger(tabId) || tabId < 0)) return undefined;
  return {
    target: { ...(tabId !== undefined ? { tabId } : {}), incognito: t.incognito },
    since: r.since,
    handoffAt: r.handoffAt,
    announced: Array.isArray(r.announced) ? r.announced.filter((id): id is string => typeof id === 'string').slice(-MAX_ANNOUNCED) : [],
  };
}

/**
 * Polls `status` for a while after a browser handoff and calls the toast delegate once per
 * finished download. Runs only while the setting is on and a handoff is in flight (or a dialog
 * is still open, within the grace period). One loop for all handoffs. State is saved to the
 * delegate (extension `storage.session`) and restored by a restarted worker.
 */
export class FinishWatcher {
  private timer: ReturnType<typeof setTimeout> | undefined;
  private polling = false;
  private active = false;
  private target: WatchTarget = { incognito: false };
  /** Handoff time of the handoffs currently watched (earliest). */
  private since = 0;
  /** Latest handoff time; keeps the dialog grace running. */
  private handoffAt = 0;
  private readonly announced = new Set<string>();
  private run = 0;
  private saving: Promise<void> = Promise.resolve();
  private readonly intervalMs: number;
  private readonly graceMs: number;
  private readonly maxMs: number;
  private readonly now: () => number;

  constructor(
    private readonly delegate: FinishDelegate,
    opts: FinishWatcherOptions = {},
  ) {
    this.intervalMs = opts.intervalMs ?? TOAST_POLL_MS;
    this.graceMs = opts.graceMs ?? TOAST_GRACE_MS;
    this.maxMs = opts.maxMs ?? 12 * 60 * 60 * 1000;
    this.now = opts.now ?? (() => Date.now());
  }

  /** A handoff was accepted: watch for its download to finish. `since` is when the request began. */
  watch(target: WatchTarget, since = this.now()): void {
    const t = this.now();
    if (!this.active) {
      this.active = true;
      this.run += 1;
      this.since = since;
      this.handoffAt = Math.max(since, t);
      this.announced.clear();
    } else {
      this.since = Math.min(this.since, since);
      this.handoffAt = Math.max(this.handoffAt, since, t);
    }
    this.target = { ...(target.tabId !== undefined && target.tabId >= 0 ? { tabId: target.tabId } : {}), incognito: target.incognito };
    this.persist();
    if (!this.polling && !this.timer) void this.poll(this.run);
  }

  /** Resume a watch that was stored before the MV3 worker restarted. */
  async restore(): Promise<void> {
    const load = this.delegate.load;
    if (!load || this.active || this.polling || this.timer) return;
    const run = this.run;
    let raw: unknown;
    try {
      raw = await load();
    } catch {
      return;
    }
    if (this.run !== run || this.active || this.polling || this.timer) return;
    const snapshot = parseSnapshot(raw);
    if (!snapshot) {
      if (raw !== undefined) this.persist(); // clear damaged state instead of retrying it forever
      return;
    }
    this.active = true;
    this.run += 1;
    this.target = snapshot.target;
    this.since = snapshot.since;
    this.handoffAt = snapshot.handoffAt;
    this.announced.clear();
    for (const id of snapshot.announced) this.announced.add(id);
    void this.poll(this.run);
  }

  stop(): void {
    const wasActive = this.active;
    this.run += 1;
    this.active = false;
    this.polling = false;
    this.announced.clear();
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    if (wasActive) this.persist();
  }

  private persist(): void {
    const save = this.delegate.save;
    if (!save) return;
    const snapshot: WatchSnapshot | undefined = this.active
      ? {
          target: { ...this.target },
          since: this.since,
          handoffAt: this.handoffAt,
          announced: [...this.announced],
        }
      : undefined;
    this.saving = this.saving.then(() => save(snapshot)).catch(() => {});
  }

  private async poll(run: number): Promise<void> {
    if (!this.active || run !== this.run) return;
    this.polling = true;
    this.timer = undefined;
    try {
      let enabled: boolean;
      try {
        enabled = await this.delegate.enabled();
      } catch {
        if (run === this.run) this.stop();
        return;
      }
      if (run !== this.run || !this.active) return;
      if (!enabled) {
        this.stop();
        return;
      }
      let items: ProgressItem[] | undefined;
      try {
        items = await this.delegate.status();
      } catch {
        if (run === this.run) this.stop();
        return;
      }
      if (run !== this.run || !this.active) return;
      if (!Array.isArray(items)) {
        this.stop(); // old app (no items) or a malformed reply
        return;
      }
      const rows = items.filter((i) => !!i && typeof i === 'object' && typeof i.id === 'string' && typeof i.status === 'string');
      const done = newlyFinished(rows, this.since, this.announced);
      if (done.length) {
        for (const item of done) this.announced.add(item.id);
        while (this.announced.size > MAX_ANNOUNCED) {
          const first = this.announced.values().next().value;
          if (first === undefined) break;
          this.announced.delete(first);
        }
        this.persist();
        const completed = done.filter((i) => i.status === 'completed');
        const failed = done.filter((i) => i.status === 'failed');
        for (const group of [
          { outcome: 'completed' as const, items: completed },
          { outcome: 'failed' as const, items: failed },
        ]) {
          if (!group.items.length) continue;
          try {
            this.delegate.toast(this.target, {
              kind: 'downloadToast',
              outcome: group.outcome,
              files: group.items.map((i) => ({
                fileName: i.fileName,
                size: i.size,
                ...(group.outcome === 'failed' ? { error: i.error } : {}),
              })),
              count: group.items.length,
            });
          } catch {
            /* a closed tab is not a reason to stop watching */
          }
        }
      }
      const now = this.now();
      const ongoing = rows.some((i) => ONGOING.has(i.status));
      const inGrace = now - this.handoffAt < this.graceMs;
      const alive = now - this.since < this.maxMs;
      if (alive && (ongoing || inGrace)) {
        this.timer = setTimeout(() => {
          this.timer = undefined;
          void this.poll(run);
        }, this.intervalMs);
      } else {
        this.stop();
      }
    } finally {
      if (run === this.run) this.polling = false;
    }
  }
}
