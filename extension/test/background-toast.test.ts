import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DownloadToastMessage } from '../src/shared/toast';

const tabs = {
  sendMessage: vi.fn(async (_tabId: number, _msg: unknown, _opts: unknown) => {}),
  query: vi.fn(async (_q: unknown) => [] as Array<{ id?: number; incognito?: boolean }>),
};

(globalThis as unknown as { browser: unknown }).browser = {
  runtime: { id: 'ext-test', getManifest: () => ({ version: '0.0.0' }) },
  tabs,
};

const { sendToast } = await import('../src/background/toast');

const msg: DownloadToastMessage = {
  kind: 'downloadToast',
  outcome: 'completed',
  files: [{ fileName: 'a.zip', size: 10 }],
  count: 1,
};

describe('sendToast routing', () => {
  beforeEach(() => {
    tabs.sendMessage.mockReset();
    tabs.query.mockReset();
    tabs.sendMessage.mockResolvedValue(undefined);
    tabs.query.mockResolvedValue([]);
  });

  it('sends to the handoff tab top frame without querying another tab', async () => {
    await sendToast({ tabId: 3, incognito: false }, msg);
    expect(tabs.sendMessage).toHaveBeenCalledTimes(1);
    expect(tabs.sendMessage).toHaveBeenCalledWith(3, msg, { frameId: 0 });
    expect(tabs.query).not.toHaveBeenCalled();
  });

  it('falls back to the active last-focused tab when the handoff tab is gone', async () => {
    tabs.sendMessage.mockRejectedValueOnce(new Error('no tab')).mockResolvedValueOnce(undefined);
    tabs.query.mockResolvedValueOnce([{ id: 4, incognito: false }]);
    await sendToast({ tabId: 3, incognito: false }, msg);
    expect(tabs.sendMessage).toHaveBeenNthCalledWith(1, 3, msg, { frameId: 0 });
    expect(tabs.sendMessage).toHaveBeenNthCalledWith(2, 4, msg, { frameId: 0 });
  });

  it('does not fall back to an active tab in another incognito mode', async () => {
    tabs.sendMessage.mockRejectedValueOnce(new Error('no tab'));
    tabs.query.mockResolvedValueOnce([{ id: 4, incognito: true }]);
    await sendToast({ tabId: 3, incognito: false }, msg);
    expect(tabs.sendMessage).toHaveBeenCalledTimes(1);
  });

  it('uses the active tab when there is no handoff tab, matching incognito', async () => {
    tabs.query.mockResolvedValueOnce([{ id: 5, incognito: true }]);
    await sendToast({ incognito: true }, msg);
    expect(tabs.query).toHaveBeenCalledWith({ active: true, lastFocusedWindow: true });
    expect(tabs.sendMessage).toHaveBeenCalledWith(5, msg, { frameId: 0 });
  });

  it('swallows delivery failures when there is no page to show the toast on', async () => {
    tabs.sendMessage.mockRejectedValue(new Error('closed'));
    tabs.query.mockResolvedValue([{ id: 6, incognito: false }]);
    await expect(sendToast({ tabId: 3, incognito: false }, msg)).resolves.toBeUndefined();
    expect(tabs.sendMessage).toHaveBeenCalledTimes(2);
  });
});
