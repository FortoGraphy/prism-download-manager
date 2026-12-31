import { afterEach, describe, expect, it } from 'vitest';
import { collectMediaDeep, getAnyShadowRoot, mediaFromComposedPath } from '../src/shared/shadow-media';

interface FakeNode {
  tagName?: string;
  localName?: string;
  shadowRoot?: FakeRoot | null;
  attrs?: Record<string, string>;
  controls?: boolean;
  children?: FakeNode[];
  hasAttribute?: (name: string) => boolean;
}

interface FakeRoot {
  documentElement?: FakeNode;
  querySelectorAll: (sel: string) => FakeNode[];
  children: FakeNode[];
}

function makeEl(
  localName: string,
  opts: { shadowRoot?: FakeRoot | null; attrs?: Record<string, string>; controls?: boolean; children?: FakeNode[] } = {},
): FakeNode {
  const attrs = opts.attrs ?? {};
  return {
    tagName: localName.toUpperCase(),
    localName,
    shadowRoot: opts.shadowRoot ?? null,
    controls: opts.controls ?? ('controls' in attrs),
    children: opts.children ?? [],
    hasAttribute: (name: string) => name in attrs,
  };
}

function makeRoot(children: FakeNode[], isDoc = false): FakeRoot {
  const collectMedia = (nodes: FakeNode[], out: FakeNode[] = []): FakeNode[] => {
    for (const n of nodes) {
      if (n.tagName === 'VIDEO' || (n.tagName === 'AUDIO' && n.controls)) out.push(n);
      if (n.children) collectMedia(n.children, out);
    }
    return out;
  };
  const root: FakeRoot = {
    children,
    querySelectorAll: () => collectMedia(children),
  };
  if (isDoc) root.documentElement = makeEl('html', { children });
  return root;
}

function installFakeDomGlobals() {
  const origDoc = (globalThis as { document?: unknown }).document;
  const origFilter = (globalThis as { NodeFilter?: unknown }).NodeFilter;
  (globalThis as { NodeFilter?: unknown }).NodeFilter = { SHOW_ELEMENT: 1 };
  (globalThis as { document?: unknown }).document = {
    createTreeWalker: (start: FakeNode | FakeRoot) => {
      const queue: FakeNode[] = [];
      const push = (n: FakeNode) => {
        queue.push(n);
        for (const c of n.children ?? []) push(c);
      };
      if ('children' in start && Array.isArray(start.children)) {
        for (const c of start.children) push(c);
      }
      let i = 0;
      return {
        nextNode: () => (i < queue.length ? queue[i++] : null),
      };
    },
  };
  return () => {
    if (origDoc === undefined) delete (globalThis as { document?: unknown }).document;
    else (globalThis as { document?: unknown }).document = origDoc;
    if (origFilter === undefined) delete (globalThis as { NodeFilter?: unknown }).NodeFilter;
    else (globalThis as { NodeFilter?: unknown }).NodeFilter = origFilter;
  };
}

describe('shadow-media', () => {
  let restore: (() => void) | undefined;

  afterEach(() => {
    restore?.();
    restore = undefined;
  });

  it('returns open shadow root directly and queries closed lookup only for custom elements', () => {
    const openRoot = makeRoot([]);
    const openHost = makeEl('div', { shadowRoot: openRoot });
    let calls = 0;
    const lookup = () => {
      calls += 1;
      return makeRoot([]) as unknown as ShadowRoot;
    };
    expect(getAnyShadowRoot(openHost as unknown as Element, lookup)).toBe(openRoot);
    expect(calls).toBe(0);

    const plain = makeEl('div');
    expect(getAnyShadowRoot(plain as unknown as Element, lookup)).toBeNull();
    expect(calls).toBe(0);

    const custom = makeEl('shreddit-player');
    expect(getAnyShadowRoot(custom as unknown as Element, lookup)).not.toBeNull();
    expect(calls).toBe(1);
  });

  it('collects media across nested open and closed shadow roots while skipping prism host', () => {
    restore = installFakeDomGlobals();
    const innerVideo = makeEl('video');
    const innerRoot = makeRoot([innerVideo]);
    const innerPlayer = makeEl('x-video-surface', { shadowRoot: innerRoot });
    const outerRoot = makeRoot([innerPlayer]);
    const redditPlayer = makeEl('shreddit-player'); // closed root supplied via lookup
    const prismVideo = makeEl('video');
    const prismHost = makeEl('div', { attrs: { 'data-prism-video-button': '' }, shadowRoot: makeRoot([prismVideo]) });
    const audio = makeEl('audio', { controls: true });
    const doc = makeRoot([redditPlayer, prismHost, audio], true);

    const closedMap = new WeakMap<object, FakeRoot>([[redditPlayer, outerRoot]]);
    const res = collectMediaDeep(doc as unknown as Document, {
      closedLookup: (el) => (closedMap.get(el) as unknown as ShadowRoot) ?? null,
    });

    expect(res.media).toEqual([audio, innerVideo] as unknown as HTMLVideoElement[]);
    expect(res.roots).toEqual([outerRoot, innerRoot] as unknown as ShadowRoot[]);
  });

  it('respects maxDepth', () => {
    restore = installFakeDomGlobals();
    const deepVideo = makeEl('video');
    const l2 = makeEl('x-l2', { shadowRoot: makeRoot([deepVideo]) });
    const l1 = makeEl('x-l1', { shadowRoot: makeRoot([l2]) });
    const doc = makeRoot([l1], true);

    const shallow = collectMediaDeep(doc as unknown as Document, { maxDepth: 1 });
    expect(shallow.media).toEqual([]);
    const deep = collectMediaDeep(doc as unknown as Document, { maxDepth: 2 });
    expect(deep.media).toEqual([deepVideo] as unknown as HTMLVideoElement[]);
  });

  it('finds target media element from composedPath', () => {
    const video = makeEl('video');
    const audioNoControls = makeEl('audio');
    const audioWithControls = makeEl('audio', { controls: true });
    const div = makeEl('div');

    expect(mediaFromComposedPath(undefined)).toBeNull();
    expect(mediaFromComposedPath([div, audioNoControls] as unknown as EventTarget[])).toBeNull();
    expect(mediaFromComposedPath([div, video] as unknown as EventTarget[])).toBe(video);
    expect(mediaFromComposedPath([div, audioWithControls] as unknown as EventTarget[])).toBe(audioWithControls);
  });
});
