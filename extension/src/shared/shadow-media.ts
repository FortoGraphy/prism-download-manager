/**
 * Shadow DOM media discovery helpers (clean-room).
 * Modern players (Reddit's <shreddit-player>, custom web components, embedded
 * players) render <video>/<audio> inside open or closed Shadow DOM roots that
 * `document.querySelectorAll('video')` and light-DOM MutationObservers miss.
 */

export interface DeepMediaScan {
  media: HTMLVideoElement[];
  roots: ShadowRoot[];
}

export type ClosedShadowLookup = (el: Element) => ShadowRoot | null;

function defaultClosedShadowLookup(): ClosedShadowLookup {
  const g = globalThis as unknown as {
    chrome?: { dom?: { openOrClosedShadowRoot?: (el: HTMLElement) => ShadowRoot | null } };
    browser?: { dom?: { openOrClosedShadowRoot?: (el: HTMLElement) => ShadowRoot | null } };
  };
  const dom = g.chrome?.dom;
  const browserDom = g.browser?.dom;
  const fn = browserDom?.openOrClosedShadowRoot ?? dom?.openOrClosedShadowRoot;
  return (el: Element) => {
    try {
      if (typeof fn === 'function') return fn(el as HTMLElement) ?? null;
      return (el as Element & { openOrClosedShadowRoot?: ShadowRoot | null }).openOrClosedShadowRoot ?? null;
    } catch {
      return null;
    }
  };
}

/** Return an element's shadow root (open, or closed for custom elements). */
export function getAnyShadowRoot(el: Element, lookup: ClosedShadowLookup = defaultClosedShadowLookup()): ShadowRoot | null {
  if (el.shadowRoot) return el.shadowRoot;
  // Query closed roots only on custom elements (hyphenated tag names) to avoid cost on normal nodes.
  if (el.localName && el.localName.includes('-')) return lookup(el);
  return null;
}

/** Whether an element is a downloadable `<video>` or `<audio controls>` element. */
export function isTargetMediaElement(el: unknown): el is HTMLVideoElement {
  if (!el || typeof el !== 'object') return false;
  const node = el as Element & { controls?: boolean };
  const tag = node.tagName;
  if (tag === 'VIDEO') return true;
  if (tag === 'AUDIO') return Boolean(node.controls || node.hasAttribute?.('controls'));
  return false;
}

/**
 * Walk `root` (Document or ShadowRoot) and any nested open/closed Shadow DOMs
 * to find all `<video>` and `<audio controls>` elements.
 * Skips Prism's own `[data-prism-video-button]` host element.
 */
export function collectMediaDeep(
  root: Document | ShadowRoot,
  opts: {
    maxDepth?: number;
    maxNodes?: number;
    closedLookup?: ClosedShadowLookup;
  } = {},
): DeepMediaScan {
  const maxDepth = opts.maxDepth ?? 5;
  const maxNodes = opts.maxNodes ?? 20_000;
  const closedLookup = opts.closedLookup ?? defaultClosedShadowLookup();

  const media: HTMLVideoElement[] = [];
  const roots: ShadowRoot[] = [];
  const seenMedia = new Set<HTMLVideoElement>();
  const seenRoots = new Set<ShadowRoot>();
  let visited = 0;

  const visit = (scope: Document | ShadowRoot, depth: number): void => {
    if (depth > maxDepth || visited >= maxNodes) return;

    if (typeof scope.querySelectorAll === 'function') {
      scope.querySelectorAll<HTMLVideoElement>('video, audio[controls]').forEach((el) => {
        if (!seenMedia.has(el)) {
          seenMedia.add(el);
          media.push(el);
        }
      });
    }

    const startNode: Node | null = 'documentElement' in scope ? scope.documentElement : scope;
    if (!startNode || typeof document === 'undefined' || typeof document.createTreeWalker !== 'function') return;

    const walker = document.createTreeWalker(startNode, NodeFilter.SHOW_ELEMENT);
    let node = walker.nextNode() as Element | null;
    while (node && visited < maxNodes) {
      visited += 1;
      if (node.hasAttribute?.('data-prism-video-button')) {
        node = walker.nextNode() as Element | null;
        continue;
      }
      const sr = getAnyShadowRoot(node, closedLookup);
      if (sr && !seenRoots.has(sr)) {
        seenRoots.add(sr);
        roots.push(sr);
        visit(sr, depth + 1);
      }
      node = walker.nextNode() as Element | null;
    }
  };

  visit(root, 0);
  return { media, roots };
}

/** Find the first `<video>` or `<audio controls>` element in a pointer event's composed path. */
export function mediaFromComposedPath(path: EventTarget[] | undefined): HTMLVideoElement | null {
  if (!path) return null;
  for (const target of path) {
    if (isTargetMediaElement(target)) return target;
  }
  return null;
}
