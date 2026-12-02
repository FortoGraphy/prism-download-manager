/**
 * Preview request headers (Referer / Origin) injected for sniffed assets whose player sent them.
 *
 * Mechanism and its limits, stated loudly because they are the fragile part of this feature:
 * - Chromium: declarativeNetRequest **dynamic** rules (`updateDynamicRules`) — legal at the manifest's
 *   `minimum_chrome_version: 116`. Session-scoped rule APIs landed in Chrome 128 and stay unused.
 *   Dynamic rules PERSIST across service-worker restarts, so a worker killed mid-preview would keep
 *   mutating requests forever: every worker start runs teardown first, the popup unload sends
 *   `previewsGone`, tab close releases that tab's rules, and the table caps at MAX_HEADER_RULES = 20
 *   live rules with LRU eviction (well inside Chrome's dynamic-rule budgets, which count add/remove
 *   operations over sliding windows). Nothing about these rules is persisted anywhere.
 * - Firefox: same effect on `webRequestBlocking`'s `onBeforeSendHeaders` from an in-memory host map,
 *   cleared the same ways; event-page death wipes it too, which is exactly what we want.
 * - A rule exists only when the sniffer recorded a Referer/Origin for that stream (`sniffer.ts`);
 *   image tiles ride on ordinary referrer policy. `ensurePreviewHeader` is idempotent per asset host +
 *   header pair: repeat calls return the live rule id instead of adding another one.
 */
import { IS_FIREFOX, api } from '../shared/api';

export const MAX_HEADER_RULES = 20;
const RULE_TYPES = ['image', 'media', 'xmlhttprequest', 'object'] as chrome.declarativeNetRequest.ResourceType[];

const escapeRe = (host: string): string => host.replace(/\./g, '\\.');

/** Pure builder: modifyHeaders rule scoped to one asset host via regexFilter + requestDomains. */
export function buildModifyHeadersRule(id: number, url: string, referer: string, origin?: string): chrome.declarativeNetRequest.Rule {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    throw new Error(`bad preview asset url for header rule ${id}`);
  }
  if (!/^https?:$/i.test(u.protocol)) throw new Error(`bad preview asset url for header rule ${id}`);
  const headers: chrome.declarativeNetRequest.ModifyHeaderInfo[] = [{ header: 'Referer', operation: 'set', value: referer }];
  if (origin) headers.push({ header: 'Origin', operation: 'set', value: origin });
  return {
    id,
    priority: 1,
    action: { type: 'modifyHeaders', requestHeaders: headers },
    condition: {
      regexFilter: `^https?://${escapeRe(u.hostname)}/.*`,
      requestDomains: [u.hostname],
      resourceTypes: RULE_TYPES,
    },
  };
}

// ---- table primitives (unit-tested without extension APIs) -----------------------

export function lruPlace(ids: number[], id: number, cap: number = MAX_HEADER_RULES): { ids: number[]; evict: number | null } {
  const at = ids.indexOf(id);
  if (at >= 0) return { ids: [...ids.slice(0, at), ...ids.slice(at + 1), id], evict: null };
  if (ids.length < cap) return { ids: [...ids, id], evict: null };
  return { ids: [...ids.slice(1), id], evict: ids[0]! };
}

export function tableDrop(order: number[], live: Set<number>, id: number): { order: number[]; live: Set<number> } {
  return { order: order.filter((x) => x !== id), live: new Set([...live].filter((x) => x !== id)) };
}

export function tableClear(): { order: number[]; live: Set<number> } {
  return { order: [], live: new Set<number>() };
}

interface Entry {
  key: string;
  host: string;
  referer: string;
  origin?: string;
  tabIds: Set<number>;
}

/** Runtime manager: DNR dynamic rules on Chromium, blocking webRequest mutation on Firefox. */
class PreviewHeaderManager {
  private order: number[] = [];
  private live = new Map<number, Entry>();
  private nextId = 1;
  private ffRegistered = false;

  /** Returns the live rule id, or 0 when no override is needed/possible. Idempotent per asset+headers. */
  async ensure(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
    const referer = headers?.Referer ?? headers?.referer;
    if (!referer) return 0;
    let u: URL;
    try {
      u = new URL(url);
    } catch {
      return 0;
    }
    const origin = headers?.Origin ?? headers?.origin;
    const key = `${u.host}|${referer}|${origin ?? ''}`;
    for (const [id, e] of this.live) {
      if (e.key === key) {
        if (tabId !== undefined) e.tabIds.add(tabId);
        this.order = lruPlace(this.order, id).ids;
        return id;
      }
    }
    let id = 0;
    while (this.live.has(this.nextId)) this.nextId = (this.nextId % MAX_HEADER_RULES) + 1;
    id = this.nextId;
    this.nextId = (id % MAX_HEADER_RULES) + 1;

    const placed = lruPlace(this.order, id);
    if (placed.evict !== null) await this.remove(placed.evict);
    this.order = placed.ids;
    const entry: Entry = { key, host: u.host, referer, ...(origin ? { origin } : {}), tabIds: new Set(tabId !== undefined ? [tabId] : []) };
    this.live.set(id, entry);
    await this.install(id, url, referer, origin);
    return id;
  }

  async release(id: number): Promise<void> {
    if (!this.live.has(id)) return;
    await this.remove(id);
  }

  async releaseTab(tabId: number): Promise<void> {
    for (const [id, e] of [...this.live]) {
      if (e.tabIds.delete(tabId) && e.tabIds.size === 0) await this.remove(id);
    }
  }

  async clearAll(): Promise<void> {
    const ids = [...this.live.keys()];
    this.live.clear();
    this.order = [];
    if (!IS_FIREFOX && ids.length) {
      await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: ids }).catch(() => {});
    }
  }

  /** Worker start cleanup: dynamic rules outlive the worker, so drop every one this extension owns. */
  async clearStaleOnStartup(): Promise<void> {
    if (IS_FIREFOX) return;
    try {
      const ids = (await api.declarativeNetRequest.getDynamicRules()).map((r) => r.id);
      if (ids.length) await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: ids });
    } catch {
      /* best effort */
    }
    this.live.clear();
    this.order = [];
  }

  private async install(id: number, url: string, referer: string, origin?: string): Promise<void> {
    if (IS_FIREFOX) {
      this.registerFirefox();
      return;
    }
    const rule = buildModifyHeadersRule(id, url, referer, origin);
    await api.declarativeNetRequest.updateDynamicRules({ addRules: [rule] }).catch(() => {});
  }

  private async remove(id: number): Promise<void> {
    this.live.delete(id);
    this.order = tableDrop(this.order, new Set(this.liveKeysSnapshot()), id).order;
    if (!IS_FIREFOX) await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: [id] }).catch(() => {});
  }

  private liveKeysSnapshot(): number[] {
    return [...this.live.keys()];
  }

  private registerFirefox(): void {
    if (this.ffRegistered || !api.webRequest?.onBeforeSendHeaders) return;
    this.ffRegistered = true;
    api.webRequest.onBeforeSendHeaders.addListener(
      (d) => {
        let host = '';
        try {
          host = new URL(d.url).host;
        } catch {
          return;
        }
        for (const e of this.live.values()) {
          if (e.host !== host) continue;
          const headers = (d.requestHeaders ??= []);
          const set = (name: string, value: string) => {
            const at = headers.findIndex((h) => h.name.toLowerCase() === name);
            if (at >= 0) headers[at]!.value = value;
            else headers.push({ name, value });
          };
          set('referer', e.referer);
          if (e.origin) set('origin', e.origin);
          return;
        }
      },
      { urls: ['<all_urls>'], types: ['image', 'media', 'xmlhttprequest', 'object'] },
      ['requestHeaders', 'extraHeaders'],
    );
  }
}

export const previewHeaders = new PreviewHeaderManager();
export function ensurePreviewHeader(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
  return previewHeaders.ensure(tabId, url, headers);
}
export function releasePreviewHeader(id: number): Promise<void> {
  return previewHeaders.release(id);
}
export function clearAllPreviewHeaders(): Promise<void> {
  return previewHeaders.clearAll();
}
export function clearStalePreviewHeaders(): Promise<void> {
  return previewHeaders.clearStaleOnStartup();
}
export function releasePreviewTab(tabId: number): Promise<void> {
  return previewHeaders.releaseTab(tabId);
}

/** Registers tab-lifetime teardown; called from background wiring beside `initPreviews()`. */
export function initPreviewHeaders(): void {
  api.tabs.onRemoved.addListener((tabId) => void releasePreviewTab(tabId));
}
