import { api } from '../shared/api';
import { native } from './native';
import { tabInfo } from './context';
import type { RequestInfo } from './requests';

interface RefreshTab {
  token: string;
  browserClaim: string;
  armedAt: number;
  expires: number;
}

const tabs = new Map<number, RefreshTab>();
const STORAGE_KEY = 'addressRefreshTabs';
let restored: Promise<void> | undefined;

async function persist(): Promise<void> {
  await api.storage?.session?.set({ [STORAGE_KEY]: [...tabs] }).catch(() => {});
}

export function refreshToken(url: string): string | undefined {
  try {
    const parsed = new URL(url);
    if (parsed.protocol === 'http:' && parsed.hostname === '127.0.0.1' && parsed.port
      && parsed.pathname === '/v1/address-refresh' && !parsed.search
      && !parsed.username && !parsed.password && /^#[a-f0-9]{32}$/.test(parsed.hash)) {
      return parsed.hash.slice(1);
    }
  } catch {
    // A browser-internal URL need not be parseable.
  }
  return undefined;
}

export function initAddressRefresh(): void {
  restored = api.storage?.session?.get(STORAGE_KEY).then((stored) => {
    for (const [tabId, session] of (stored[STORAGE_KEY] ?? []) as [number, RefreshTab][]) {
      if (session.expires > Date.now()) tabs.set(tabId, session);
    }
  }).catch(() => {});
  api.webNavigation.onCommitted.addListener(({ url, tabId, frameId }) => {
    const token = frameId === 0 ? refreshToken(url) : undefined;
    if (!token) return;
    void (async () => {
      await restored;
      const tab = await tabInfo(tabId);
      if (!tab || tab.incognito || tab.url !== url) return;
      const browserClaim = crypto.randomUUID();
      const reply = await native.request({ type: 'refreshOpen', token, browserClaim, incognito: false }, { noLaunch: true });
      if (!reply.pageUrl || !/^https?:\/\//i.test(reply.pageUrl)) return;
      const session = { token, browserClaim, armedAt: Date.now(), expires: Date.now() + 300_000 };
      if ((await tabInfo(tabId))?.url !== url) {
        cancel(session);
        return;
      }
      tabs.set(tabId, session);
      await persist();
      try {
        await api.tabs.update(tabId, { url: reply.pageUrl });
      } catch {
        tabs.delete(tabId);
        void persist();
        cancel(session);
      }
    })().catch(() => {});
  });
  api.tabs.onRemoved.addListener((tabId) => {
    void Promise.resolve(restored).then(() => {
      const session = tabs.get(tabId);
      if (!session) return;
      tabs.delete(tabId);
      void persist();
      cancel(session);
    });
  });
}

function cancel({ token, browserClaim }: RefreshTab): void {
  void native.request({ type: 'refreshCancel', token, browserClaim, incognito: false }, { noLaunch: true }).catch(() => {});
}

export async function refreshContext(req: RequestInfo | undefined, referer: string | undefined, exact: boolean) {
  await restored;
  const now = Date.now();
  for (const [id, session] of tabs) {
    if (session.expires <= now) tabs.delete(id);
  }
  const session = req && tabs.get(req.tabId);
  if (session && req && (req.startedAt ?? req.ts) >= session.armedAt
    && (exact || (!req.ambiguous && referer && req.referer === referer))) {
    return { session, uncertain: false };
  }
  if (session || (tabs.size > 0 && (!req || req.ambiguous || req.tabId < 0))) {
    return { uncertain: true };
  }
  return { uncertain: false };
}
