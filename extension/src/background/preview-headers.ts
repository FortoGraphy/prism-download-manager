/**
 * Preview request headers (Referer / Origin) injected for sniffed assets whose player sent them.
 *
 * Mechanism and its limits, stated loudly because they are the fragile part of this feature:
 * - declarativeNetRequest **dynamic** rules (`updateDynamicRules`) — legal at the manifest's
 *   `minimum_chrome_version: 116`. Session-scoped rule APIs landed in Chrome 128 and stay unused.
 *   Dynamic rules PERSIST across service-worker restarts, so a worker killed mid-preview would keep
 *   mutating requests forever: every worker start runs teardown first, the popup unload sends
 *   `previewsGone`, tab close releases that tab's rules, and the table caps at MAX_HEADER_RULES = 20
 *   live rules with LRU eviction. Nothing about these rules is persisted anywhere.
 * - Scope is deliberately narrow: `requestDomains` (the asset host) **and** `initiatorDomains` (the page
 *   that plays it), so an unrelated tab loading anything from the same CDN never has its Referer rewritten.
 *   A rule without a parsable initiator gets no rule at all (previews fall back to the plain load).
 * - Both engines use this identical path (Firefox supports DNR dynamic rules above its `strict_min_version: 140`);
 *   no blocking-webRequest mutation is built, so Chromium automation exercises the code Firefox runs.
 * - Id allocation is bounded: ids come from `nextRuleId`, which returns `null` when the cap is full and the
 *   manager evicts explicitly. A cyclic counter here once hung the whole MV3 worker thread.
 */
import { api } from '../shared/api';

export const MAX_HEADER_RULES = 20;
const RULE_TYPES = ['image', 'media', 'xmlhttprequest', 'object'] as chrome.declarativeNetRequest.ResourceType[];

const escapeRe = (host: string): string => host.replace(/\./g, '\\.');

/** Lowest free id inside the cap, or `null` when all are taken (caller must evict, never spin). */
export function nextRuleId(liveIds: number[], cap: number = MAX_HEADER_RULES): number | null {
  const taken = new Set(liveIds);
  for (let id = 1; id <= cap; id++) if (!taken.has(id)) return id;
  return null;
}

const hostOf = (url: string): string => {
  try {
    return new URL(url).hostname;
  } catch {
    throw new Error('bad preview referer for header rule');
  }
};

/** Pure builder: modifyHeaders rule scoped to one asset host + the playing page's domain. */
export function buildModifyHeadersRule(id: number, url: string, referer: string, origin?: string): chrome.declarativeNetRequest.Rule {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    throw new Error(`bad preview asset url for header rule ${id}`);
  }
  if (!/^https?:$/i.test(u.protocol)) throw new Error(`bad preview asset url for header rule ${id}`);
  const initiatorDomain = hostOf(referer); // no scoping is worse than no rule
  const headers: chrome.declarativeNetRequest.ModifyHeaderInfo[] = [{ header: 'Referer', operation: 'set', value: referer }];
  if (origin) headers.push({ header: 'Origin', operation: 'set', value: origin });
  return {
    id,
    priority: 1,
    action: { type: 'modifyHeaders', requestHeaders: headers },
    condition: {
      regexFilter: `^https?://${escapeRe(u.hostname)}/.*`,
      requestDomains: [u.hostname],
      initiatorDomains: [initiatorDomain],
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

interface Entry {
  key: string;
  referer: string;
  origin?: string;
  tabIds: Set<number>;
}

/** Runtime manager: declarativeNetRequest dynamic rules, mirrored in memory so release/teardown are exact. */
class PreviewHeaderManager {
  private order: number[] = [];
  private live = new Map<number, Entry>();

  /** Returns the live rule id, or 0 when no override is needed/possible. Idempotent per asset+headers. */
  async ensure(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
    const referer = headers?.Referer ?? headers?.referer;
    if (!referer) return 0;
    let u: URL;
    try {
      u = new URL(url);
      new URL(referer); // unscoped rules are worse than no rule: validate the initiator before installing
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

    // Bounded allocation: free id first, otherwise evict the least recently used one and reuse its id.
    const liveIds = [...this.live.keys()];
    let id = nextRuleId(liveIds);
    if (id === null) {
      const victim = this.order[0];
      if (victim === undefined) {
        this.order = [];
        this.live.clear();
        id = 1;
      } else {
        await this.remove(victim);
        id = victim;
      }
    }

    this.order = lruPlace(this.order, id).ids;
    this.live.set(id, { key, referer, ...(origin ? { origin } : {}), tabIds: new Set(tabId !== undefined ? [tabId] : []) });
    try {
      const rule = buildModifyHeadersRule(id, url, referer, origin);
      await api.declarativeNetRequest.updateDynamicRules({ addRules: [rule] }).catch(() => {});
    } catch {
      await this.remove(id);
      return 0;
    }
    return id;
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
    if (ids.length) await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: ids }).catch(() => {});
  }

  /** Worker start cleanup: dynamic rules outlive the worker, so drop every one this extension owns. */
  async clearStaleOnStartup(): Promise<void> {
    try {
      const ids = (await api.declarativeNetRequest.getDynamicRules()).map((r) => r.id);
      if (ids.length) await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: ids });
    } catch {
      /* best effort */
    }
    this.live.clear();
    this.order = [];
  }

  private async remove(id: number): Promise<void> {
    const dropped = tableDrop(this.order, new Set(this.live.keys()), id);
    this.order = dropped.order;
    this.live.delete(id);
    await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: [id] }).catch(() => {});
  }
}

export const previewHeaders = new PreviewHeaderManager();
export function ensurePreviewHeader(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
  return previewHeaders.ensure(tabId, url, headers);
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
