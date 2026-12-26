import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProgressItem } from '../src/shared/protocol';
import { FinishWatcher, TOAST_KEY, WATCH_KEY, type DownloadToastMessage, type FinishDelegate, type WatchSnapshot, type WatchTarget, handoffAccepted, newlyFinished, toastEnabled } from '../src/shared/toast';

const item = (over: Partial<ProgressItem>): ProgressItem => ({
  id: 'a',
  fileName: 'file.zip',
  status: 'downloading',
  percent: 10,
  downloaded: 100,
  size: 1000,
  speed: 50,
  etaSeconds: 18,
  detail: null,
  queue: null,
  error: null,
  finishedAt: null,
  ...over,
});

function harness(statuses: Array<ProgressItem[] | undefined | Error>, enabled: boolean | (() => boolean) = true, store?: ReturnType<typeof memoryStore>) {
  const calls = { enabled: 0, status: 0, toasts: [] as Array<{ target: WatchTarget; message: DownloadToastMessage }> };
  let i = 0;
  const delegate: FinishDelegate = {
    enabled: async () => {
      calls.enabled++;
      return typeof enabled === 'function' ? enabled() : enabled;
    },
    status: async () => {
      calls.status++;
      const next = statuses[Math.min(i++, statuses.length - 1)];
      if (next instanceof Error) throw next;
      return next;
    },
    toast: (target, message) => {
      calls.toasts.push({ target, message });
    },
    ...(store ? { load: async () => store.get(), save: async (snapshot: WatchSnapshot | undefined) => store.set(snapshot) } : {}),
  };
  return { calls, delegate };
}

function memoryStore(initial?: unknown) {
  let value: unknown = initial;
  return {
    get: () => value,
    set: (snapshot: WatchSnapshot | undefined) => {
      value = snapshot === undefined ? undefined : structuredClone(snapshot);
    },
  };
}

describe('finished-download toast rules', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000_000);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('is on unless turned off', () => {
    expect(TOAST_KEY).toBe('prism.finishedToast');
    expect(toastEnabled(undefined)).toBe(true);
    expect(toastEnabled(true)).toBe(true);
    expect(toastEnabled(false)).toBe(false);
  });

  it('picks only new completions and failures that finished after the handoff', () => {
    const announced = new Set<string>(['seen']);
    const items = [
      item({ id: 'old', status: 'completed', finishedAt: 900_000 }),
      item({ id: 'seen', status: 'completed', finishedAt: 1_000_000 }),
      item({ id: 'live', status: 'downloading', finishedAt: null }),
      item({ id: 'new', status: 'completed', finishedAt: 999_000 }),
      item({ id: 'failed', status: 'failed', finishedAt: 1_000_000 }),
    ];
    expect(newlyFinished(items, 1_000_000, announced).map((i) => i.id)).toEqual(['new', 'failed']);
  });

  it('does not poll when the setting is off', async () => {
    const { calls, delegate } = harness([[item({ status: 'downloading' })]], false);
    const w = new FinishWatcher(delegate, { intervalMs: 100 });
    w.watch({ tabId: 7, incognito: false }, Date.now());
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.enabled).toBe(1);
    expect(calls.status).toBe(0);
    expect(calls.toasts).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(500);
    expect(calls.status).toBe(0);
  });

  it('toasts each new completion once and stops after the download ends', async () => {
    const done = item({ id: 'a', fileName: 'ubuntu.iso', status: 'completed', size: 3_000, finishedAt: 1_001_500 });
    const { calls, delegate } = harness([
      [item({ id: 'a', status: 'downloading' })],
      [done],
      [done],
      [],
    ]);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 50, now: () => Date.now() });
    w.watch({ tabId: 3, incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.toasts).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(100); // poll 2: completed
    expect(calls.toasts).toHaveLength(1);
    expect(calls.toasts[0]).toEqual({
      target: { tabId: 3, incognito: false },
      message: { kind: 'downloadToast', outcome: 'completed', files: [{ fileName: 'ubuntu.iso', size: 3_000 }], count: 1 },
    });
    await vi.advanceTimersByTimeAsync(100); // poll 3: still recent, no second toast
    expect(calls.toasts).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(100); // poll 4: empty, past grace → stop
    const polls = calls.status;
    await vi.advanceTimersByTimeAsync(500);
    expect(calls.status).toBe(polls);
    expect(calls.toasts).toHaveLength(1);
  });

  it('coalesces completions from one poll and keeps the latest handoff tab', async () => {
    const { calls, delegate } = harness([
      [item({ id: 'a', status: 'completed', finishedAt: 1_000_000 }), item({ id: 'b', status: 'completed', finishedAt: 1_000_000 })],
    ]);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 1000, now: () => Date.now() });
    w.watch({ tabId: 1, incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.toasts).toHaveLength(1);
    expect(calls.toasts[0]!.message.outcome).toBe('completed');
    expect(calls.toasts[0]!.message.count).toBe(2);
    expect(calls.toasts[0]!.message.files.map((f) => f.fileName)).toEqual(['file.zip', 'file.zip']);
  });

  it('toasts failed downloads once with the error, and keeps successes apart', async () => {
    const failed = item({ id: 'f1', fileName: 'broken.iso', status: 'failed', size: 500, error: 'HTTP 404', finishedAt: 1_000_000 });
    const done = item({ id: 'c1', fileName: 'ok.iso', status: 'completed', size: 800, finishedAt: 1_000_000 });
    const { calls, delegate } = harness([[failed, done], [failed, done]]);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 50, now: () => Date.now() });
    w.watch({ tabId: 2, incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.toasts.map((t) => t.message)).toEqual([
      { kind: 'downloadToast', outcome: 'completed', files: [{ fileName: 'ok.iso', size: 800 }], count: 1 },
      { kind: 'downloadToast', outcome: 'failed', files: [{ fileName: 'broken.iso', size: 500, error: 'HTTP 404' }], count: 1 },
    ]);
    await vi.advanceTimersByTimeAsync(100); // same two items: announced, no repeats
    expect(calls.toasts).toHaveLength(2);
  });

  it('stops for old apps and request errors', async () => {
    const old = harness([undefined]);
    const w1 = new FinishWatcher(old.delegate, { intervalMs: 100 });
    w1.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(500);
    expect(old.calls.status).toBe(1);
    expect(old.calls.toasts).toHaveLength(0);

    const broken = harness([new Error('no app')]);
    const w2 = new FinishWatcher(broken.delegate, { intervalMs: 100 });
    w2.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(500);
    expect(broken.calls.status).toBe(1);
    expect(broken.calls.toasts).toHaveLength(0);
  });

  it('keeps watching while the confirmation dialog is open, then stops', async () => {
    const { calls, delegate } = harness([[]]);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 250, now: () => Date.now() });
    w.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(200); // still in grace
    expect(calls.status).toBe(3);
    await vi.advanceTimersByTimeAsync(100); // poll at 300 ms: grace over → stop
    expect(calls.status).toBe(4);
    await vi.advanceTimersByTimeAsync(500);
    expect(calls.status).toBe(4);
  });

  it('accepts a handoff only with an explicit accepted: true', () => {
    expect(handoffAccepted({ accepted: true })).toBe(true);
    expect(handoffAccepted({ accepted: false })).toBe(false);
    expect(handoffAccepted({})).toBe(false);
    expect(handoffAccepted({ accepted: 'true' })).toBe(false);
    expect(handoffAccepted({ accepted: 1 })).toBe(false);
    expect(handoffAccepted(undefined)).toBe(false);
    expect(handoffAccepted(null)).toBe(false);
    expect(WATCH_KEY).toBe('prism.finishWatch');
  });

  it('resumes the watch after an MV3 worker restart and keeps announced downloads across another restart', async () => {
    const store = memoryStore();
    const started = Date.now();
    const ongoing = item({ id: 'dl1', status: 'downloading' });
    const done = item({ id: 'dl1', fileName: 'ubuntu.iso', status: 'completed', size: 3_000, finishedAt: started + 1_500 });
    const other = item({ id: 'dl2', status: 'downloading' });

    // First worker: handoff accepted, one ongoing poll, then it is suspended (its timer is lost).
    const first = harness([[ongoing]], true, store);
    const w1 = new FinishWatcher(first.delegate, { intervalMs: 100, now: () => Date.now() });
    w1.watch({ tabId: 9, incognito: false }, started);
    await vi.advanceTimersByTimeAsync(0);
    expect(first.calls.status).toBe(1);
    expect(store.get()).toMatchObject({ target: { tabId: 9, incognito: false }, since: started, handoffAt: started, announced: [] });
    vi.clearAllTimers();

    // Second worker restores from session storage after the download finished.
    vi.setSystemTime(started + 2_000);
    const second = harness([[done, other], [done, other]], true, store);
    const w2 = new FinishWatcher(second.delegate, { intervalMs: 100, graceMs: 50, now: () => Date.now() });
    await w2.restore();
    await vi.advanceTimersByTimeAsync(0);
    expect(second.calls.status).toBe(1);
    expect(second.calls.toasts).toEqual([
      {
        target: { tabId: 9, incognito: false },
        message: { kind: 'downloadToast', outcome: 'completed', files: [{ fileName: 'ubuntu.iso', size: 3_000 }], count: 1 },
      },
    ]);
    // Still ongoing → the watch stays active and persists the announced id.
    expect(store.get()).toMatchObject({ announced: ['dl1'] });
    vi.clearAllTimers();

    // Third worker: the persisted announced id prevents a duplicate toast.
    const third = harness([[done, other]], true, store);
    const w3 = new FinishWatcher(third.delegate, { intervalMs: 100, now: () => Date.now() });
    await w3.restore();
    await vi.advanceTimersByTimeAsync(0);
    expect(third.calls.status).toBe(1);
    expect(third.calls.toasts).toHaveLength(0);
    w3.stop();
    expect(store.get()).toBeUndefined();
  });

  it('ignores damaged saved state instead of restoring it', async () => {
    const invalid = [
      undefined,
      null,
      'broken',
      {},
      { since: 1, handoffAt: 1 },
      { since: NaN, handoffAt: 1, target: { incognito: false } },
      { since: 1, handoffAt: 1, target: null },
      { since: 1, handoffAt: 1, target: { incognito: 'no' } },
      { since: 1, handoffAt: 1, target: { incognito: false, tabId: -1 } },
    ];
    for (const raw of invalid) {
      const store = memoryStore(raw);
      const { calls, delegate } = harness([[]], true, store);
      const w = new FinishWatcher(delegate, { intervalMs: 100 });
      await w.restore();
      await vi.advanceTimersByTimeAsync(0);
      expect(calls.status, JSON.stringify(raw)).toBe(0);
      expect(calls.toasts).toHaveLength(0);
    }
  });

  it('clears the stored watch when it ends naturally or the setting is turned off mid-flight', async () => {
    const store = memoryStore();
    const { calls, delegate } = harness([[]], true, store);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 250, now: () => Date.now() });
    w.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(store.get()).toMatchObject({ since: 1_000_000 });
    await vi.advanceTimersByTimeAsync(300); // grace over → stops and clears
    expect(store.get()).toBeUndefined();
    const polls = calls.status;

    const store2 = memoryStore();
    let enabled = true;
    const second = harness([[item({ id: 'dl', status: 'downloading' })], [item({ id: 'dl', status: 'completed', finishedAt: Date.now() })]], () => enabled, store2);
    const w2 = new FinishWatcher(second.delegate, { intervalMs: 100, graceMs: 1000, now: () => Date.now() });
    w2.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    enabled = false;
    await vi.advanceTimersByTimeAsync(100); // next poll sees the setting off → stops and clears
    expect(second.calls.status).toBe(1);
    expect(store2.get()).toBeUndefined();
    enabled = true;
    await vi.advanceTimersByTimeAsync(500); // re-enabling alone does not recreate the lost watch
    expect(second.calls.status).toBe(1);
    expect(second.calls.toasts).toHaveLength(0);
    expect(calls.status).toBe(polls);
    w2.stop();
  });

  it('clears saved state when the setting is off at restore time', async () => {
    const store = memoryStore({ target: { incognito: false }, since: 1_000_000, handoffAt: 1_000_000, announced: [] });
    const { calls, delegate } = harness([[]], false, store);
    const w = new FinishWatcher(delegate, { intervalMs: 100 });
    await w.restore();
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.status).toBe(0);
    expect(store.get()).toBeUndefined();
  });

  it('matches finished downloads by time window only (any item finishing in it toasts)', async () => {
    const before = item({ id: 'old', fileName: 'old.zip', status: 'completed', finishedAt: 1_000_000 - 1_501 });
    const skewIn = item({ id: 'app-started', fileName: 'new.zip', status: 'completed', finishedAt: 1_000_000 - 1_500 });
    const { calls, delegate } = harness([[before, skewIn]]);
    const w = new FinishWatcher(delegate, { intervalMs: 100, graceMs: 50, now: () => Date.now() });
    w.watch({ incognito: false }, 1_000_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(calls.toasts).toHaveLength(1);
    expect(calls.toasts[0]!.message.files).toEqual([{ fileName: 'new.zip', size: 1000 }]);
    expect(calls.toasts[0]!.message.count).toBe(1);
  });
});
