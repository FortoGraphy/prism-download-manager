import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ProgressItem } from '../src/shared/protocol';
import { FinishWatcher, TOAST_KEY, type DownloadToastMessage, type FinishDelegate, type WatchTarget, newlyFinished, toastEnabled } from '../src/shared/toast';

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

function harness(statuses: Array<ProgressItem[] | undefined | Error>, enabled = true) {
  const calls = { enabled: 0, status: 0, toasts: [] as Array<{ target: WatchTarget; message: DownloadToastMessage }> };
  let i = 0;
  const delegate: FinishDelegate = {
    enabled: async () => {
      calls.enabled++;
      return enabled;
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
  };
  return { calls, delegate };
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
});
