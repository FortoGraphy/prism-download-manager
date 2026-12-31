/** Which videos were already sent to Prism, in this browser only. */
import { api } from '../shared/api';
import type { SentRef } from '../shared/messages';

const SENT_KEY = 'prism.sent';
const MAX_SENT = 2000;

// One write at a time: two videos sent together must not drop each other's entry.
let writing: Promise<unknown> = Promise.resolve();

async function readAll(): Promise<Record<string, number>> {
  const v = (await api.storage.local.get(SENT_KEY))[SENT_KEY];
  return v && typeof v === 'object' ? (v as Record<string, number>) : {};
}

/** A hash, not the address: the list says nothing about what was watched. Signed queries are left out. */
async function sentKey(ref: SentRef): Promise<string> {
  const page = ref.page.split('#')[0]!;
  let source = ref.title;
  if (ref.src && /^https?:/i.test(ref.src)) {
    const u = new URL(ref.src);
    source = u.origin + u.pathname;
  }
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`${page}\n${source}`));
  return [...new Uint8Array(hash).subarray(0, 12)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

export async function rememberSent(ref: SentRef): Promise<void> {
  const key = await sentKey(ref);
  const run = writing.then(async () => {
    const all = { ...(await readAll()), [key]: Date.now() };
    const kept = Object.entries(all).sort((a, b) => b[1] - a[1]).slice(0, MAX_SENT);
    await api.storage.local.set({ [SENT_KEY]: Object.fromEntries(kept) });
  });
  writing = run.catch(() => {});
  await run.catch((e) => console.debug('[prism] not remembered:', e));
}

/** When this video was last sent to Prism (epoch ms). */
export async function sentAt(ref: SentRef): Promise<number | undefined> {
  return (await readAll())[await sentKey(ref)];
}

export async function forgetSent(): Promise<void> {
  await writing;
  await api.storage.local.remove(SENT_KEY);
}
