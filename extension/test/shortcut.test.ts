import { expect, it, vi } from 'vitest';

const sendMessage = vi.fn();
const frames = [{ frameId: 0 }, { frameId: 4 }, { frameId: 9 }];
vi.stubGlobal('chrome', {
  webNavigation: { getAllFrames: async () => frames },
  tabs: { query: async () => [{ id: 3 }], sendMessage },
});
const { downloadPlayingVideo } = await import('../src/background/shortcut');

it('opens the menu in the frame where a video plays', async () => {
  const scores: Record<number, number> = { 0: 0, 4: 5000 };
  sendMessage.mockImplementation(async (_tab: number, msg: { kind: string }, { frameId }: { frameId: number }) => {
    if (!(frameId in scores)) throw new Error('no receiver');
    return msg.kind === 'playingVideo' ? scores[frameId] : { ok: true };
  });
  expect(await downloadPlayingVideo(undefined)).toBe(true);
  expect(sendMessage.mock.calls.filter((c) => c[1].kind === 'downloadPlaying').map((c) => [c[0], c[2].frameId])).toEqual([[3, 4]]);
});

it('does nothing on a page where no video was started', async () => {
  sendMessage.mockReset().mockResolvedValue(0);
  expect(await downloadPlayingVideo({ id: 3 } as chrome.tabs.Tab)).toBe(false);
  expect(sendMessage.mock.calls.every((c) => c[1].kind === 'playingVideo')).toBe(true);
});
