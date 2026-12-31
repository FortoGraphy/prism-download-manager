import { beforeEach, expect, it } from 'vitest';

let store: Record<string, unknown> = {};
(globalThis as unknown as { chrome: unknown }).chrome = {
  storage: {
    local: {
      get: async (k: string) => structuredClone({ [k]: store[k] }),
      set: async (v: object) => { await Promise.resolve(); Object.assign(store, structuredClone(v)); },
      remove: async (k: string) => { delete store[k]; },
    },
  },
};
const { forgetSent, rememberSent, sentAt } = await import('../src/background/sent');
beforeEach(() => { store = {}; });

it('recognizes a sent video by page and source without storing either', async () => {
  const ref = { page: 'https://a.example/watch?v=1#t=5', title: 'A walk', src: 'https://a.example/get_video/42/?sig=1' };
  await rememberSent(ref);
  expect(await sentAt({ ...ref, page: 'https://a.example/watch?v=1', src: 'https://a.example/get_video/42/?sig=2' })).toBeTypeOf('number');
  expect(await sentAt({ ...ref, src: 'https://a.example/get_video/43/' })).toBeUndefined();
  expect(await sentAt({ ...ref, page: 'https://a.example/watch?v=2' })).toBeUndefined();
  expect(await sentAt({ ...ref, src: 'blob:https://a.example/1' })).toBeUndefined();
  expect(JSON.stringify(store)).not.toMatch(/example|walk/);
  await forgetSent();
  expect(await sentAt(ref)).toBeUndefined();
});

it('keeps both of two videos sent at the same time', async () => {
  const one = { page: 'https://a.example/1', title: 'One' };
  const two = { page: 'https://a.example/2', title: 'Two' };
  await Promise.all([rememberSent(one), rememberSent(two)]);
  expect(await sentAt(one)).toBeTypeOf('number');
  expect(await sentAt(two)).toBeTypeOf('number');
});
