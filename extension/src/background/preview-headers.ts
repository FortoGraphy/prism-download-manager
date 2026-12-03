/**
 * Preview request headers (Referer / Origin) injected for sniffed assets whose player sent them.
 *
 * Mechanism and its limits, stated loudly because they are the fragile part of this feature:
 * - declarativeNetRequest **dynamic** rules (`updateDynamicRules`) — legal at the manifest's
 *   `minimum_chrome_version: 116`. Dynamic rules PERSIST across service-worker restarts, so a worker killed
 *   mid-preview would keep mutating requests forever: every worker start runs teardown first, the popup
 *   unload sends `previewsGone`, tab close releases that tab's rules, and the table caps at
 *   MAX_HEADER_RULES = 20 live rules with LRU eviction. Nothing about these rules is persisted anywhere.
 *   (Session-scoped rules would auto-clear on worker restart, but a request's `tabIds` condition is
 *   session-rules-only and can't scope the popup document cleanly, so this stays on the dynamic ruleset.)
 * - Scope is **one exact asset URL**: scheme + host + path + query, anchored end-to-end. Preview bytes load
 *   inside the popup document, so their initiator is this extension, never the page — a rule scoped by
 *   `initiatorDomains` of the page would apply only to page traffic, i.e. everything except our previews.
 *   Only the asset we are previewing gets its Referer rewritten; signed query strings make collisions rare.
 * - Both engines use this identical path (Firefox supports DNR dynamic rules above its `strict_min_version: 140`);
 *   no blocking-webRequest mutation is built, so Chromium automation exercises the code Firefox runs.
 * - Id allocation is bounded: ids come from `nextRuleId`, which returns `null` when the cap is full and the
 *   manager evicts explicitly. A cyclic counter here once hung the whole MV3 worker thread.
 */
import { api } from '../shared/api';

export const MAX_HEADER_RULES = 20;
const RULE_TYPES = ['image', 'media', 'xmlhttprequest', 'object'] as chrome.declarativeNetRequest.ResourceType[];

/** RE2-safe escaping for the url-filter part of a rule condition (hosts, paths, signed queries). */
export const reEscape = (s: string): string => s.replace(/[^\w\-/]/g, (c) => `\\${c}`);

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

/**
 * Pure builder: a modifyHeaders rule pinned to **one exact asset URL**.
 *
 * Why not initiator-scoped: preview bytes load inside the popup document, so their initiator is this
 * extension (`chrome-extension://…`), never the page's domain. A rule carrying `initiatorDomains` of the
 * page would apply only to page-initiated traffic - i.e. to everything except our previews - silently
 * rewriting live page requests while doing nothing for the feature. Exact-URL pinning keeps blast radius
 * to the single asset we are previewing (signed query strings make collisions practically impossible).
 */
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
      regexFilter: `^https?://${reEscape(`${u.host}${u.pathname}${u.search}`)}$`,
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
  // Worker-start sweep must finish before any rule is installed: dynamic rules survive restarts, and a rule
  // added during the sweep window would be deleted by it (silent missing override that looks like a CDN 403).
  private ready: Promise<void> = Promise.resolve();
  // Rule allocation is serialized: ids are picked, evicted and installed across awaits, so two previews starting
  // at once would otherwise choose the same id and one install would be rejected - that row loses its replay
  // silently and falls back to a glyph on exactly the CDNs this feature exists for.
  private chain: Promise<void> = Promise.resolve();

  beginStartupSweep(): Promise<void> {
    this.ready = this.clearStaleOnStartup();
    return this.ready;
  }

  /** Returns the live rule id, or 0 when no override is needed/possible. Idempotent per asset+headers. */
  async ensure(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
    const run = this.chain.then(() => this.ensureNow(tabId, url, headers));
    this.chain = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }

  private async ensureNow(tabId: number | undefined, url: string, headers: Record<string, string> | undefined): Promise<number> {
    await this.ready.catch(() => {});
    const referer = headers?.Referer ?? headers?.referer;
    if (!referer) return 0;
    let u: URL;
    try {
      u = new URL(url);
      new URL(referer);
    } catch {
      return 0;
    }
    const origin = headers?.Origin ?? headers?.origin;
    const key = `${u.host}${u.pathname}${u.search}|${referer}|${origin ?? ''}`;
    for (const [id, e] of this.live) {
      if (e.key === key) {
        if (tabId !== undefined) e.tabIds.add(tabId);
        this.order = lruPlace(this.order, id).ids;
        return id;
      }
    }

    // Bounded allocation: free id first, otherwise evict the least recently used one and reuse its id.
    const pickFreeId = (): number | null => nextRuleId([...this.live.keys()]);
    let id = pickFreeId();
    if (id === null) {
      const victim = this.order[0];
      if (victim === undefined) {
        // Should be unreachable (live entries always have an order id), but never leak: untracking live rules
        // without removing them would leave dynamic rules mutating requests after this worker is gone.
        const stranded = [...this.live.keys()];
        this.order = [];
        this.live.clear();
        if (stranded.length) await api.declarativeNetRequest.updateDynamicRules({ removeRuleIds: stranded }).catch(() => {});
        id = 1;
      } else {
        await this.remove(victim);
        // Every await here lets another click's arm() run to completion, so the table has to be read again:
        // reusing `victim` blind can hand out an id someone else just installed, and the add gets rejected.
        id = pickFreeId() ?? victim;
      }
    }

    let rule: chrome.declarativeNetRequest.Rule;
    try {
      rule = buildModifyHeadersRule(id, url, referer, origin);
    } catch {
      return 0;
    }
    // A failed add must NOT look like a live rule: record nothing, load plainly, fall back to the glyph.
    try {
      await api.declarativeNetRequest.updateDynamicRules({ addRules: [rule] });
    } catch (e) {
      await this.remove(id);
      console.debug('[prism] preview header rule rejected:', u.pathname, e instanceof Error ? e.message : e);
      return 0;
    }
    this.order = lruPlace(this.order, id).ids;
    this.live.set(id, { key, referer, ...(origin ? { origin } : {}), tabIds: new Set(tabId !== undefined ? [tabId] : []) });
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
/** Worker start: sweep persisted dynamic rules and gate rule installs until the sweep is done. */
export function beginPreviewHeaderSweep(): Promise<void> {
  return previewHeaders.beginStartupSweep();
}
export function releasePreviewTab(tabId: number): Promise<void> {
  return previewHeaders.releaseTab(tabId);
}

/** Registers tab-lifetime teardown; called from background wiring beside `initPreviews()`. */
export function initPreviewHeaders(): void {
  api.tabs.onRemoved.addListener((tabId) => void releasePreviewTab(tabId));
  // A route change means those streams belong to a view nobody is previewing any more.
  api.webNavigation?.onHistoryStateUpdated.addListener((d) => {
    if (d.frameId === 0) void releasePreviewTab(d.tabId);
  });
}
