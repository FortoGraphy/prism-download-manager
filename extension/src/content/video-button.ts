import { getLanguage, isRtl, t } from '../shared/i18n';
/**
 * Floating "Download" pill shown over videos on hover (Shadow DOM isolated).
 * Clicking it lists qualities: app-resolved formats (probeVideo) on known
 * video sites, sniffed streams elsewhere.
 */
import { sendInternal } from '../shared/api';
import { type ButtonSpot, areaOn, clampToViewport, placeAt, sameSpot, snapSpot, spotAt } from '../shared/button-position';
import { type DeclaredVideoCandidate, parseDeclaredVideos } from '../shared/declared';
import type { SubtitleItem } from '../shared/subtitles';
import { icons, prismMark } from '../shared/icons';
import { type ElementSource, elementSources, linkedinCommentaryPath, linkedinPostPath, postUrl } from '../shared/media';
import { adVideoUrl } from '../shared/media-guards';
import { isPageDark } from '../shared/page-theme';
import { isVideoSite } from '../shared/rules';
import { collectMediaDeep, mediaFromComposedPath } from '../shared/shadow-media';
import { bestTitle } from '../shared/titles';
import type { ActionResult, VideoOption, VideoOptionsResult } from '../shared/messages';
import type { VideoButtonStyle } from '../shared/protocol';
import { FullscreenState } from './fullscreen';
import { VIDEO_BUTTON_CSS } from './styles';

const MIN_W = 200;
const MIN_H = 120;
const MIN_AUDIO_H = 24;
const SOUND_UP = 4;
const MAX_SOUND_H = 480;
const soundTargets = new WeakMap<Element, HTMLVideoElement>();
const HIDE_DELAY = 900;
/** Pointer travel in px before a press on the button becomes a move instead of a click. */
const DRAG_SLOP = 4;
const IS_YOUTUBE = /(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname);
const IS_DRIVE = /(^|\.)(?:drive|docs)\.google\.com$/.test(location.hostname);
const DRIVE_IFRAME_SEL = "iframe.drive-viewer-video-iframe, iframe.drive-viewer-iframe, iframe.h3t5Od, iframe[src*='/viewer/main'], iframe[src*='youtube.googleapis.com'], iframe[src*='driveid='], iframe[src*='docid=']";

function isInMiniplayer(el: Element): boolean {
  for (let n: Element | null = el, i = 0; n && i < 24; i++) {
    if (n.localName === 'ytd-miniplayer' || n.classList?.contains('ytp-player-minimized')) return true;
    const root = n.getRootNode?.();
    n = n.parentElement ?? (root instanceof ShadowRoot ? root.host : null);
  }
  return false;
}

function detectPageDark(el: Element): boolean {
  try {
    const meta = document.querySelector('meta[name="color-scheme"]')?.getAttribute('content') ?? undefined;
    const schemes = [
      getComputedStyle(document.documentElement).colorScheme,
      document.body ? getComputedStyle(document.body).colorScheme : undefined,
      meta,
    ];
    const r = el.getBoundingClientRect();
    const ancestors: Array<{ backgroundColor?: string; color?: string }> = [];
    for (let n: Element | null = el.parentElement ?? (el.getRootNode?.() instanceof ShadowRoot ? (el.getRootNode() as ShadowRoot).host : null); n; ) {
      const isPage = n === document.documentElement || n === document.body;
      const q = n.getBoundingClientRect();
      if (isPage || q.width > r.width + 24 || q.height > r.height + 24) {
        const s = getComputedStyle(n);
        ancestors.push({ backgroundColor: s.backgroundColor, color: s.color });
      }
      const root = n.getRootNode?.();
      n = n.parentElement ?? (root instanceof ShadowRoot ? root.host : null);
    }
    const sysDark = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)').matches : true;
    return isPageDark(schemes, ancestors, sysDark);
  } catch {
    return true;
  }
}

/** yt-dlp's title unless it is only "Facebook video #<id>" or the like (#321), else the page's. */
function titleOf(res: VideoOptionsResult | undefined, pageTitle: string): string {
  return bestTitle(res?.title, pageTitle) || res?.title || pageTitle;
}

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

/** The element whose box the pill attaches to (YouTube: the player, not the raw <video>). */
function soundBoxFor(a: HTMLMediaElement): Element | null {
  if (a.tagName !== 'AUDIO' || !a.isConnected || !/^(?:https?|blob):/i.test(a.currentSrc || '')) return null;
  if (!a.controls && a.paused && !(a.played && a.played.length)) return null;
  const own = a.getBoundingClientRect();
  if (own.width >= MIN_W && own.height >= MIN_AUDIO_H) return null;
  for (let n = a.parentElement, i = 0; n && i < SOUND_UP; n = n.parentElement, i++) {
    if (n === document.body || n === document.documentElement) return null;
    const r = n.getBoundingClientRect();
    if (r.width < MIN_W || r.height < MIN_AUDIO_H) continue;
    return r.height <= MAX_SOUND_H && n.querySelectorAll('audio, video').length === 1 ? n : null;
  }
  return null;
}

function targetOf(v: HTMLVideoElement): Element | null {
  if (IS_YOUTUBE) {
    // Only the main/Shorts players — not the muted hover previews on feeds.
    return v.closest('#movie_player, #shorts-player, ytd-reel-video-renderer .html5-video-player') ?? null;
  }
  if (v.tagName === 'AUDIO') {
    const box = soundBoxFor(v);
    if (box) {
      soundTargets.set(box, v);
      return box;
    }
  }
  return v;
}

function paintedOver(v: Element, r: DOMRect): boolean {
  const near = (a: number, b: number) => Math.abs(a - b) <= 4;
  const box = v.parentElement;
  if (!box) return false;
  for (const c of box.querySelectorAll('canvas')) {
    const q = c.getBoundingClientRect();
    if (!near(q.left, r.left) || !near(q.top, r.top) || !near(q.width, r.width) || !near(q.height, r.height)) continue;
    const s = getComputedStyle(c);
    if (s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05) return true;
  }
  return false;
}

function collectDeclared(): DeclaredVideoCandidate[] {
  const metaTags: Array<{ key: string; content: string }> = [];
  document.querySelectorAll('meta[property], meta[name]').forEach((el) => {
    const key = el.getAttribute('property') || el.getAttribute('name') || '';
    const content = el.getAttribute('content') || '';
    if (key && content) metaTags.push({ key, content });
  });
  const jsonLd: string[] = [];
  document.querySelectorAll('script[type="application/ld+json"]').forEach((el) => {
    if (el.textContent && el.textContent.length < 200_000) jsonLd.push(el.textContent);
  });
  return parseDeclaredVideos({ metaTags, jsonLd }, location.href);
}

function collectDomSubtitles(v: HTMLMediaElement | null): SubtitleItem[] {
  if (!v) return [];
  const out: SubtitleItem[] = [];
  v.querySelectorAll('track').forEach((tr) => {
    const kind = (tr.getAttribute('kind') || 'subtitles').toLowerCase();
    if (kind !== 'subtitles' && kind !== 'captions') return;
    const raw = tr.getAttribute('src');
    if (!raw) return;
    try {
      const url = new URL(raw, document.baseURI).href;
      if (!/^https?:/i.test(url)) return;
      const lang = tr.getAttribute('srclang') || undefined;
      const label = tr.getAttribute('label') || undefined;
      out.push({ url, ext: 'vtt', ...(lang ? { lang } : {}), ...(label ? { label } : {}) });
    } catch {
      // Ignore malformed track URLs.
    }
  });
  return out;
}

function eligible(v: HTMLVideoElement, r: DOMRect, target?: Element | null): boolean {
  if (IS_DRIVE && v.tagName === 'IFRAME') {
    return r.width >= MIN_W && r.height >= MIN_H;
  }
  if (isInMiniplayer(v)) return false;
  const mediaSrc = v.currentSrc || v.getAttribute('src') || undefined;
  if (adVideoUrl(mediaSrc, location.href)) return false;
  const isAudio = v.tagName === 'AUDIO';
  const customSound = isAudio && !!target && target !== v;
  const box = customSound ? target.getBoundingClientRect() : r;
  if (isAudio) {
    if ((!v.controls && !customSound) || box.width < 120 || box.height < MIN_AUDIO_H) return false;
  } else if (r.width < MIN_W || r.height < MIN_H) {
    return false;
  }
  // Small muted autoplay loops without controls are decorative, unless the page/post names this video.
  if (!isAudio && v.muted && v.autoplay && v.loop && !v.controls && (r.width < 400 || r.height < 225)) {
    const named = Boolean(postUrlOf(v, location.href) ?? postUrl(location.href, location.href));
    if (!named) return false;
  }
  if (customSound) {
    const s = getComputedStyle(target);
    return s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05;
  }
  // Hidden/transparent videos stay hidden unless a visible sibling <canvas> paints the frame (TikTok).
  const s = getComputedStyle(v);
  if (s.visibility === 'hidden' || s.display === 'none') return false;
  if (Number(s.opacity) <= 0.05 && !paintedOver(v, r)) return false;
  return true;
}

/** `closest()` that also climbs out of (open) shadow roots. */
function composedClosest(el: Element, selector: string): Element | null {
  for (let n: Element | null = el; n; ) {
    const hit = n.closest(selector);
    if (hit) return hit;
    const root = n.getRootNode();
    n = root instanceof ShadowRoot ? root.host : null;
  }
  return null;
}

/**
 * On a feed, profile or listing (X, Instagram, Facebook, Reddit, TikTok…) the post the video
 * belongs to: the first single-post link of its <article>, so the app reads that post and not the
 * page. Undefined when the page itself is the post, or the video isn't inside a post.
 */
function postUrlOf(v: HTMLVideoElement, pageUrl: string): string | undefined {
  if (postUrl(pageUrl, pageUrl)) return undefined;
  // A grid tile that links to its post (Instagram Explore, profile grids).
  const tile = postUrl((composedClosest(v, 'a[href]') as HTMLAnchorElement | null)?.href, pageUrl);
  if (tile) return tile;
  // LinkedIn: feed posts carry their id in attributes (data-urn, data-id, composite ids), not
  // a link to themselves. The nearest container with one is the post (for a reshare: the
  // original); stop before a container that holds another video (that's the feed around it).
  if (/(^|\.)linkedin\.com$/.test(location.hostname)) {
    for (let n: Element | null = v, i = 0; n && i < 30; i++) {
      if (n !== v && n.querySelectorAll('video').length > 1) break;
      const path = linkedinPostPath([...n.attributes].map((a) => a.value));
      if (path) return postUrl(path, pageUrl);
      const root = n.getRootNode();
      n = n.parentElement ?? (root instanceof ShadowRoot ? root.host : null);
    }
    const path = linkedinCardPost(v);
    if (path) return postUrl(path, pageUrl);
  }
  const post = composedClosest(v, 'article, [role="article"], shreddit-post');
  if (!post) return undefined;
  const links = [post.getAttribute('permalink'), ...[...post.querySelectorAll<HTMLAnchorElement>('a[href]')].map((a) => a.href)];
  for (const href of links) {
    const u = postUrl(href, pageUrl);
    if (u) return u;
  }
  return undefined;
}

/**
 * LinkedIn's newer UI: no link or id around the video; the post's text block next to it (not
 * above it) carries the id in its `componentkey`. Only within the post's card (`role=listitem`):
 * the list around it holds the neighbouring posts. Several ids in the card (a repost with its
 * own text): the one closest to the video. Without a card, the nearest container with exactly
 * one id, and not past one that holds another video.
 */
function linkedinCardPost(v: HTMLVideoElement): string | undefined {
  const keyed = (scope: Element) =>
    [...scope.querySelectorAll('[componentkey*="Urn("]')]
      .map((el) => ({ el, path: linkedinCommentaryPath(el.getAttribute('componentkey')) }))
      .filter((k): k is { el: Element; path: string } => !!k.path);
  const card = composedClosest(v, '[role="listitem"]');
  if (card) {
    const keys = keyed(card);
    if (keys.length < 2) return keys[0]?.path;
    const up: Element[] = [];
    for (let n: Element | null = v; n && n !== card.parentElement; n = n.parentElement) up.push(n);
    const depth = (el: Element) => {
      for (let n: Element | null = el; n; n = n.parentElement) {
        const i = up.indexOf(n);
        if (i >= 0) return i;
      }
      return up.length;
    };
    return keys.reduce((best, k) => (depth(k.el) < depth(best.el) ? k : best)).path;
  }
  for (let n = v.parentElement, i = 0; n && i < 30; n = n.parentElement, i++) {
    if (n.querySelectorAll('video').length > 1) return undefined;
    const keys = keyed(n);
    if (keys.length) return keys.length === 1 ? keys[0]?.path : undefined;
  }
  return undefined;
}

function inside(r: DOMRect, x: number, y: number, pad = 0): boolean {
  return x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad;
}

function videoIdentity(v: HTMLVideoElement): string | undefined {
  const page = location.href;
  const post = postUrlOf(v, page) ?? postUrl(page, page);
  if (post) return `post:${post}`;
  const source = v.getAttribute('src') ? v.src : v.currentSrc;
  return source ? `source:${source}` : undefined;
}

/** Where Facebook and Douyin put a post's text (#321): their tabs are titled after the site. */
const POST_TEXT: Array<[RegExp, string]> = [
  [/(^|\.)facebook\.com$/, '[data-ad-preview="message"], [data-ad-comet-preview="message"], [data-ad-rendering-role="story_message"]'],
  [/(^|\.)douyin\.com$/, '[data-e2e="video-desc"], [data-e2e="detail-video-info"] h1'],
];
const POST_TEXT_HERE = POST_TEXT.find(([host]) => host.test(location.hostname))?.[1];

/** The text of the post `v` is in, on the sites above: the nearest one, never the feed's next post. */
function postText(v: HTMLVideoElement): string | undefined {
  if (!POST_TEXT_HERE) return undefined;
  let n: Element | null = v.parentElement;
  for (let depth = 0; n && depth < 30 && n !== document.body && n.getAttribute('role') !== 'feed'; depth++, n = n.parentElement) {
    const hit = n.querySelector<HTMLElement>(POST_TEXT_HERE);
    if (hit) return hit.innerText || hit.textContent || undefined;
  }
  return undefined;
}

export class VideoButton {
  private host: HTMLDivElement | null = null;
  private wrap!: HTMLDivElement;
  private controls!: HTMLDivElement;
  private pill!: HTMLButtonElement;
  private menu!: HTMLDivElement;
  private videos = new Set<HTMLVideoElement>();
  /** Videos currently intersecting the viewport (only these are hit-tested). */
  private visible = new Set<HTMLVideoElement>();
  private io: IntersectionObserver | null = null;
  private current: HTMLVideoElement | null = null;
  private currentIdentity: string | undefined;
  private readonly dismissedVideos = new Set<string>();
  private readonly dismissedPlayers = new WeakSet<HTMLVideoElement>();
  private readonly fullscreen = new FullscreenState(() => {
    if (this.fullscreen.active) this.hide(true);
  });
  private hideTimer: ReturnType<typeof setTimeout> | undefined;
  /** Takes the button out of the page once it has faded out (#369). */
  private detachTimer: ReturnType<typeof setTimeout> | undefined;
  /** Follows the player while the button shows: theater / cinema mode, a resized window. */
  private resize: ResizeObserver | null = null;
  private rafPending = false;
  private lastX = -1;
  private lastY = -1;
  private overUi = false;
  private menuOpen = false;
  private menuSession = 0;
  private contextOnly = false;
  private enabled = false;
  private compact = false;
  private videoSites: string[] = [];
  private observer: MutationObserver | null = null;
  private observedRoots = new WeakSet<ShadowRoot>();
  private shadowTimer: ReturnType<typeof setInterval> | undefined;
  private cache = new Map<string, { at: number; res: Promise<VideoOptionsResult | undefined> }>();
  private scanQueued = false;
  /** The video under the last right-click (for the context menu's "Download with Prism"). */
  private contextVideo: { v: HTMLVideoElement; at: number } | null = null;
  /** "Let me move the video button" (#366, off by default). */
  private movable = false;
  /** Where the user put the button on this site; null = the usual place. */
  private spot: ButtonSpot | null = null;
  private drag: { id: number; px: number; py: number; x: number; y: number; moved: boolean } | null = null;
  private dragging = false;
  private suppressClick = false;
  /** Where `position()` last put the button (viewport px): where a move starts. */
  private placed = { x: 0, y: 0 };
  private moved: ((spot: ButtonSpot) => void) | null = null;

  setVideoSites(sites: string[]): void {
    this.videoSites = sites;
  }

  /** The "Download" pill, or a small round Prism button that covers less of the video (#215). */
  setStyle(style: VideoButtonStyle): void {
    this.compact = style === 'compact';
    this.wrap?.classList.toggle('compact', this.compact);
  }

  /**
   * "Let me move the video button" and this site's stored place. Off: no grip, a press is a plain
   * click, the button stays where it always was.
   */
  setMovable(on: boolean, spot: ButtonSpot | null): void {
    if (!on) this.cancelDrag();
    const was = this.movable;
    this.movable = on;
    this.wrap?.classList.toggle('movable', on);
    // While the user is moving it, a stored place (another tab of the site) mustn't pull it away.
    const next = on ? spot : null;
    if (this.dragging || (was === on && sameSpot(next, this.spot))) return;
    this.spot = next;
    if (this.current) this.position();
  }

  /** Called with the new place each time the user has moved the button. */
  onMoved(cb: (spot: ButtonSpot) => void): void {
    this.moved = cb;
  }

  refreshLanguage(): void {
    if (!this.wrap || !this.pill) return;
    this.wrap.lang = getLanguage();
    this.wrap.dir = isRtl() ? 'rtl' : 'ltr';
    const dl = t('downloadThisVideo');
    this.pill.setAttribute('aria-label', dl);
    this.pill.title = dl;
    const label = this.pill.querySelector('.label');
    if (label) label.textContent = t('download');
    const dismiss = this.wrap.querySelector<HTMLButtonElement>('.dismiss');
    if (dismiss) {
      dismiss.setAttribute('aria-label', t('hidePrismForVideo'));
      dismiss.title = t('hidePrismUntilReload');
    }
    const grip = this.wrap.querySelector<HTMLElement>('.grip');
    if (grip) grip.title = t('dragToMove');
  }

  setEnabled(on: boolean): void {
    if (on === this.enabled) return;
    this.enabled = on;
    if (on) this.start();
    else this.stop();
  }

  private start(): void {
    this.io = new IntersectionObserver((entries) => {
      for (const e of entries) {
        const v = e.target as HTMLVideoElement;
        if (e.isIntersecting) this.visible.add(v);
        else this.visible.delete(v);
      }
    });
    this.scan(document);
    this.observer = new MutationObserver((records) => {
      for (const r of records) {
        for (const n of r.addedNodes) {
          if (n.nodeType === 1) {
            const el = n as Element;
            if (el.tagName === 'VIDEO' || el.tagName === 'AUDIO' || el.localName.includes('-') || el.firstElementChild) {
              this.queueScan();
              return;
            }
          }
        }
      }
    });
    this.observer.observe(document.documentElement, { childList: true, subtree: true });
    // Shadow roots created after element upgrade do not emit light-DOM mutations.
    this.shadowTimer = setInterval(() => { if (this.enabled) this.scan(document); }, 1500);
    window.addEventListener('pointermove', this.onMove, { capture: true, passive: true });
    window.addEventListener('scroll', this.onScroll, { capture: true, passive: true });
    window.addEventListener('resize', this.onScroll, { passive: true });
    this.fullscreen.start();
    document.addEventListener('pointerdown', this.onDocDown, true);
    document.addEventListener('keydown', this.onKey, true);
    document.addEventListener('contextmenu', this.onContextMenu, true);
    // SPA navigation (YouTube fires yt-navigate-finish; others: history/navigation API).
    document.addEventListener('yt-navigate-finish', this.onNavigate);
    window.addEventListener('popstate', this.onNavigate);
    const nav = (window as unknown as { navigation?: EventTarget }).navigation;
    nav?.addEventListener('navigatesuccess', this.onNavigate);
  }

  private stop(): void {
    clearInterval(this.shadowTimer);
    this.shadowTimer = undefined;
    this.observer?.disconnect();
    this.observer = null;
    this.observedRoots = new WeakSet<ShadowRoot>();
    this.io?.disconnect();
    this.io = null;
    this.visible.clear();
    window.removeEventListener('pointermove', this.onMove, true);
    window.removeEventListener('scroll', this.onScroll, true);
    window.removeEventListener('resize', this.onScroll);
    this.fullscreen.stop();
    document.removeEventListener('pointerdown', this.onDocDown, true);
    document.removeEventListener('keydown', this.onKey, true);
    document.removeEventListener('contextmenu', this.onContextMenu, true);
    document.removeEventListener('yt-navigate-finish', this.onNavigate);
    window.removeEventListener('popstate', this.onNavigate);
    const nav = (window as unknown as { navigation?: EventTarget }).navigation;
    nav?.removeEventListener('navigatesuccess', this.onNavigate);
    this.hide(true);
    clearTimeout(this.detachTimer);
    this.resize?.disconnect();
    this.resize = null;
    this.host?.remove();
    this.host = null;
    this.videos.clear();
  }

  private queueScan(): void {
    if (this.scanQueued) return;
    this.scanQueued = true;
    requestAnimationFrame(() => {
      this.scanQueued = false;
      if (this.enabled) this.scan(document);
    });
  }

  private trackMedia(v: HTMLVideoElement): void {
    if (this.videos.has(v)) return;
    this.videos.add(v);
    this.io?.observe(v);
  }

  private scan(root: Document | ShadowRoot): void {
    const { media, roots } = collectMediaDeep(root);
    for (const v of media) this.trackMedia(v);
    if (IS_DRIVE && typeof root.querySelectorAll === 'function') {
      root.querySelectorAll<HTMLVideoElement>(DRIVE_IFRAME_SEL).forEach((fr) => this.trackMedia(fr));
    }
    // Also discover hidden custom-player <audio> elements (e.g. Freesound waveform boxes).
    for (const scope of [root, ...roots]) {
      if (typeof scope.querySelectorAll !== 'function') continue;
      scope.querySelectorAll<HTMLVideoElement>('audio').forEach((a) => {
        if (soundBoxFor(a)) this.trackMedia(a);
      });
    }
    if (this.observer) {
      for (const sr of roots) {
        if (this.observedRoots.has(sr)) continue;
        this.observedRoots.add(sr);
        this.observer.observe(sr, { childList: true, subtree: true });
      }
    }
    for (const v of this.videos) {
      if (v.isConnected) continue;
      this.videos.delete(v);
      this.visible.delete(v);
      this.io?.unobserve(v);
    }
  }

  // ---- DOM -----------------------------------------------------------------

  private ensureHost(): void {
    if (this.host) return;
    const host = document.createElement('div');
    host.setAttribute('data-prism-video-button', '');
    const st = host.style;
    st.setProperty('all', 'initial', 'important');
    st.setProperty('position', 'fixed', 'important');
    st.setProperty('top', '0', 'important');
    st.setProperty('left', '0', 'important');
    st.setProperty('width', '0', 'important');
    st.setProperty('height', '0', 'important');
    st.setProperty('z-index', '2147483647', 'important');
    st.setProperty('pointer-events', 'none', 'important');
    const root = host.attachShadow({ mode: 'open' });
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(VIDEO_BUTTON_CSS);
      root.adoptedStyleSheets = [sheet];
    } catch {
      const style = document.createElement('style');
      style.textContent = VIDEO_BUTTON_CSS;
      root.append(style);
    }
    this.wrap = document.createElement('div');
    this.wrap.className = this.compact ? 'wrap compact' : 'wrap';
    this.wrap.classList.toggle('movable', this.movable);
    this.wrap.lang = getLanguage();
    this.wrap.dir = isRtl() ? 'rtl' : 'ltr';
    this.wrap.inert = true;
    this.wrap.innerHTML = `
      <div class="controls">
        <span class="grip glass" aria-hidden="true" title="${t('dragToMove')}"></span>
        <button class="pill glass" type="button" aria-haspopup="menu" aria-expanded="false" aria-label="${t('downloadThisVideo')}" title="${t('downloadThisVideo')}">
          ${prismMark(18)}<span class="label">${t('download')}</span><span class="chev">${icons.chevronDown(14)}</span>
        </button>
        <button class="dismiss glass" type="button" aria-label="${t('hidePrismForVideo')}" title="${t('hidePrismUntilReload')}">
          ${icons.close(16)}
        </button>
      </div>
      <div class="menu glass" role="menu"></div>`;
    root.append(this.wrap);
    this.controls = this.wrap.querySelector('.controls')!;
    this.pill = this.wrap.querySelector('.pill')!;
    this.menu = this.wrap.querySelector('.menu')!;
    // Only the user's own clicks (isTrusted): the shadow root is open, and a page script must not
    // open the menu or start a download with the page's cookies through synthetic events.
    this.pill.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (!e.isTrusted) return;
      void this.toggleMenu();
    });
    this.wrap.querySelector('.dismiss')!.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (!e.isTrusted || !this.current) return;
      if (this.currentIdentity) this.dismissedVideos.add(this.currentIdentity);
      else this.dismissedPlayers.add(this.current);
      this.hide(true);
    });
    // The click that ends a move belongs to the move: it neither opens the menu nor dismisses.
    this.controls.addEventListener(
      'click',
      (e) => {
        if (!this.suppressClick) return;
        this.suppressClick = false;
        e.preventDefault();
        e.stopPropagation();
      },
      true,
    );
    this.controls.addEventListener('pointerdown', this.onDragStart);
    this.controls.addEventListener('lostpointercapture', this.onDragEnd);
    for (const el of [this.controls, this.menu]) {
      el.addEventListener('pointerenter', () => {
        this.overUi = true;
        clearTimeout(this.hideTimer);
        this.hideTimer = undefined;
      });
      el.addEventListener('pointerleave', () => {
        this.overUi = false;
        this.scheduleHide();
      });
    }
    this.host = host;
  }

  /**
   * The button is in the page only while it shows (#369): Chromium can keep a video in the GPU's
   * overlay (RTX Video Super Resolution and HDR need it) when what is drawn over it is plain, and
   * a page with nothing of Prism's in it leaves no doubt.
   */
  private attach(): void {
    clearTimeout(this.detachTimer);
    this.detachTimer = undefined;
    if (this.host && !this.host.isConnected) document.documentElement.append(this.host);
  }

  private detachSoon(): void {
    clearTimeout(this.detachTimer);
    this.detachTimer = setTimeout(() => {
      this.detachTimer = undefined;
      if (!this.current) this.host?.remove();
    }, 250);
  }

  // ---- moving (#366) --------------------------------------------------------------

  private onDragStart = (e: PointerEvent): void => {
    // isTrusted: a page script must not move the button.
    if (!this.movable || !e.isTrusted || !e.isPrimary || e.button !== 0 || !this.current || this.drag) return;
    this.drag = { id: e.pointerId, px: e.clientX, py: e.clientY, x: this.placed.x, y: this.placed.y, moved: false };
    // On the window: a quick move leaves the button before it counts as a move (and is captured).
    window.addEventListener('pointermove', this.onDragMove, true);
    window.addEventListener('pointerup', this.onDragEnd, true);
    window.addEventListener('pointercancel', this.onDragEnd, true);
  };

  private onDragMove = (e: PointerEvent): void => {
    const d = this.drag;
    if (!e.isTrusted || !d || e.pointerId !== d.id) return;
    const mx = e.clientX - d.px;
    const my = e.clientY - d.py;
    if (!d.moved) {
      if (Math.hypot(mx, my) < DRAG_SLOP) return;
      d.moved = true;
      this.dragging = true;
      clearTimeout(this.hideTimer);
      this.hideTimer = undefined;
      this.resetMenu();
      this.wrap.classList.add('dragging');
      // Captured only once it is a move: capturing on the press would take a plain click's target.
      try {
        this.controls.setPointerCapture(d.id);
      } catch {
        /* the pointer is gone already */
      }
    }
    this.dragTo(d.x + mx, d.y + my);
  };

  private onDragEnd = (e: PointerEvent): void => {
    const d = this.drag;
    if (!d || e.pointerId !== d.id) return;
    this.cancelDrag(false);
    if (!d.moved) return;
    this.suppressClick = true;
    setTimeout(() => {
      this.suppressClick = false;
    }, 60);
    if (this.spot && this.current) {
      const t = targetOf(this.current);
      if (t) {
        const area = areaOn(t.getBoundingClientRect(), this.controls.offsetWidth, this.controls.offsetHeight);
        this.spot = snapSpot(this.spot, area);
        this.position();
      }
      this.moved?.(this.spot);
    }
  };

  /** Ends a move without keeping it as finished (the browser releases the capture after pointerup). */
  private cancelDrag(release = true): void {
    const d = this.drag;
    this.drag = null;
    this.dragging = false;
    this.wrap?.classList.remove('dragging');
    window.removeEventListener('pointermove', this.onDragMove, true);
    window.removeEventListener('pointerup', this.onDragEnd, true);
    window.removeEventListener('pointercancel', this.onDragEnd, true);
    if (release && d?.moved) {
      try {
        this.controls.releasePointerCapture(d.id);
      } catch {
        /* not captured any more */
      }
    }
  }

  /** Puts the button at viewport x, y, kept on its video and in the viewport. */
  private dragTo(x: number, y: number): void {
    const v = this.current;
    const target = v && targetOf(v);
    if (!target) return;
    const r = target.getBoundingClientRect();
    const pw = this.controls.offsetWidth;
    const ph = this.controls.offsetHeight;
    const vw = document.documentElement.clientWidth || innerWidth;
    const vh = document.documentElement.clientHeight || innerHeight;
    const p = clampToViewport(x, y, pw, ph, vw, vh);
    this.spot = spotAt(p.x, p.y, areaOn(r, pw, ph));
    this.position();
  }

  // ---- show / hide / position -------------------------------------------------

  private onMove = (e: PointerEvent): void => {
    if (!e.isTrusted || e.pointerType === 'touch') return;
    const hit = mediaFromComposedPath(e.composedPath?.());
    if (hit) {
      this.trackMedia(hit);
      this.visible.add(hit);
    }
    this.lastX = e.clientX;
    this.lastY = e.clientY;
    if (this.rafPending) return;
    this.rafPending = true;
    requestAnimationFrame(() => {
      this.rafPending = false;
      this.hitTest();
    });
  };

  private onScroll = (): void => {
    if (this.current) requestAnimationFrame(() => this.position());
  };

  private hitTest(): void {
    if (!this.enabled || this.fullscreen.active || this.menuOpen || this.overUi || this.dragging) return;
    const x = this.lastX;
    const y = this.lastY;
    let found: HTMLVideoElement | null = null;
    let identity: string | undefined;
    // Prefer the current video while the pointer is still on it; fall back to all tracked
    // media in case IntersectionObserver has not yet fired for a newly mounted Shadow DOM player.
    const pool = this.visible.size ? new Set([...this.visible, ...this.videos]) : this.videos;
    const ordered = this.current ? [this.current, ...pool] : pool;
    for (const v of ordered) {
      if (!v.isConnected) continue;
      const t = targetOf(v);
      if (!t) continue;
      const r = t.getBoundingClientRect();
      if (!inside(r, x, y)) continue;
      if (!eligible(v, v.getBoundingClientRect(), t)) continue;
      const key = videoIdentity(v);
      if (this.isDismissed(v, key)) continue;
      found = v;
      identity = key;
      break;
    }
    if (!found && IS_YOUTUBE && location.pathname.startsWith('/embed/')) {
      const player = document.querySelector('#movie_player');
      const vid = player?.querySelector('video') as HTMLVideoElement | null;
      if (player && vid && vid.isConnected && inside(player.getBoundingClientRect(), x, y)) {
        const key = videoIdentity(vid);
        if (!this.isDismissed(vid, key)) {
          found = vid;
          identity = key;
        }
      }
    }
    if (found) {
      clearTimeout(this.hideTimer);
      this.hideTimer = undefined;
      if (found !== this.current || identity !== this.currentIdentity) this.show(found, identity);
    } else if (this.current) {
      this.scheduleHide();
    }
  }

  private isDismissed(v: HTMLVideoElement, key: string | undefined): boolean {
    return key ? this.dismissedVideos.has(key) : this.dismissedPlayers.has(v);
  }

  private show(v: HTMLVideoElement, identity: string | undefined): void {
    this.ensureHost();
    this.attach();
    this.current = v;
    this.currentIdentity = identity;
    this.follow(v);
    // No reading of qualities until the menu is opened: a probe carries the user's cookies to
    // yt-dlp, and a session used outside the browser while merely hovering got accounts locked.
    this.resetPill();
    const dark = detectPageDark(targetOf(v) ?? v);
    this.wrap.classList.toggle('theme-dark', dark);
    this.wrap.classList.toggle('theme-light', !dark);
    this.position();
  }

  private scheduleHide(): void {
    if (!this.current || this.hideTimer || this.menuOpen) return;
    this.hideTimer = setTimeout(() => {
      this.hideTimer = undefined;
      if (!this.overUi && !this.menuOpen) this.hide();
    }, HIDE_DELAY);
  }

  private hide(force = false): void {
    if (!this.host) return;
    if (!force && (this.menuOpen || this.overUi)) return;
    clearTimeout(this.hideTimer);
    this.hideTimer = undefined;
    this.cancelDrag();
    this.resetMenu();
    this.wrap.classList.remove('show');
    this.wrap.inert = true;
    this.current = null;
    this.currentIdentity = undefined;
    this.contextOnly = false;
    this.overUi = false;
    this.resize?.disconnect();
    this.detachSoon();
  }

  private follow(v: HTMLVideoElement): void {
    if (typeof ResizeObserver === 'undefined') return;
    this.resize ??= new ResizeObserver(() => this.position());
    this.resize.disconnect();
    const target = targetOf(v);
    if (target) this.resize.observe(target);
  }

  private position(): void {
    const v = this.current;
    if (!v || !this.host) return;
    const t = targetOf(v);
    if (this.fullscreen.active || !v.isConnected || !t || videoIdentity(v) !== this.currentIdentity) return this.hide(true);
    const r = t.getBoundingClientRect();
    const vw = document.documentElement.clientWidth || innerWidth;
    const vh = document.documentElement.clientHeight || innerHeight;
    if (r.bottom < 40 || r.top > vh - 40 || r.right < 60 || r.left > vw - 60) {
      return this.hide(true);
    }
    const pw = this.controls.offsetWidth;
    const ph = this.controls.offsetHeight;
    let x = Math.max(8, Math.min(r.right, vw) - pw - 10);
    // Above the player's top-right edge when there is room, else just inside it.
    let y = r.top >= ph + 14 ? r.top - ph - 6 : Math.max(r.top, 0) + 10;
    if (this.movable && this.spot) {
      const p = placeAt(this.spot, areaOn(r, pw, ph));
      ({ x, y } = clampToViewport(p.x, p.y, pw, ph, vw, vh));
    }
    this.placed = { x, y };
    this.wrap.style.setProperty('--x', `${x}px`);
    this.wrap.style.setProperty('--y', `${y}px`);
    const width = Math.max(0, Math.min(300, vw - 16));
    const left = Math.max(8, Math.min(x + pw - width, vw - width - 8));
    const above = y - 14;
    const below = vh - y - ph - 14;
    const openUp = below < 340 && above > below;
    this.menu.style.setProperty('--menu-x', `${left - x}px`);
    this.menu.style.setProperty('--menu-width', `${width}px`);
    this.menu.style.setProperty('--menu-height', `${Math.max(0, Math.min(340, openUp ? above : below))}px`);
    this.menu.classList.toggle('up', openUp);
    this.wrap.classList.add('show');
    this.wrap.inert = false;
  }

  private onNavigate = (): void => {
    this.cache.clear();
    this.hide(true);
    this.queueScan();
  };

  // Remember the right-clicked video: the element itself, or (players put overlays and
  // controls on top) the visible video under the pointer.
  private onContextMenu = (e: MouseEvent): void => {
    if (!e.isTrusted) return;
    const own = e.composedPath().find((n): n is HTMLVideoElement => n instanceof HTMLVideoElement || n instanceof HTMLAudioElement);
    const pool = this.visible.size ? new Set([...this.visible, ...this.videos]) : this.videos;
    const under = [...pool].find((v) => v.isConnected && targetOf(v) && inside(targetOf(v)!.getBoundingClientRect(), e.clientX, e.clientY));
    const v = own ?? under;
    this.contextVideo = v ? { v, at: Date.now() } : null;
  };

  /** Opens the Prism menu over the right-clicked video; false when there is none (any more). */
  openForContextMenu(): boolean {
    const c = this.contextVideo;
    this.contextVideo = null;
    if (!this.enabled || !c || Date.now() - c.at > 60_000 || !c.v.isConnected || !targetOf(c.v)) return false;
    if (this.fullscreen.active) return false;
    this.hide(true);
    const identity = videoIdentity(c.v);
    this.contextOnly = this.isDismissed(c.v, identity);
    this.show(c.v, identity);
    if (!this.current) return false;
    void this.toggleMenu();
    return true;
  }

  private onDocDown = (e: Event): void => {
    if (!this.menuOpen || !this.host) return;
    if (e.composedPath().includes(this.host)) return;
    this.closeMenu();
    this.scheduleHide();
  };

  private onKey = (e: KeyboardEvent): void => {
    if (e.key === 'Escape' && this.menuOpen) {
      this.closeMenu();
      if (this.current) this.pill.focus();
    }
  };

  // ---- menu ----------------------------------------------------------------------

  private context(): {
    pageUrl: string;
    title: string;
    sources: ElementSource[];
    postUrl?: string;
    declared?: DeclaredVideoCandidate[];
    subs?: SubtitleItem[];
    duration?: number;
    height?: number;
    isAudio?: boolean;
    key: string;
  } {
    const v = this.current;
    const src = v?.currentSrc || v?.src || '';
    // The post's text or the tab's title without the site's name; as before when neither says more.
    const title = (v && bestTitle(postText(v), document.title)) || document.title || location.hostname;
    const pageUrl = location.href;
    // What this very <video> plays, so the menu can put it before the tab's other streams.
    const sources = v
      ? elementSources(
          {
            currentSrc: v.currentSrc,
            src: v.getAttribute('src') ?? '',
            sources: [...v.querySelectorAll('source')].map((s) => ({ url: s.getAttribute('src') ?? '', type: s.type })),
            dataSources: v.getAttribute('data-sources'),
          },
          document.baseURI,
        )
      : [];
    const post = v ? postUrlOf(v, pageUrl) : undefined;
    const declared = collectDeclared();
    const subs = collectDomSubtitles(v);
    const duration = v && Number.isFinite(v.duration) && v.duration > 0 ? v.duration : undefined;
    const height = v && v.tagName !== 'AUDIO' && v.videoHeight > 0 ? v.videoHeight : undefined;
    const isAudio = v?.tagName === 'AUDIO' || undefined;
    return {
      pageUrl,
      title,
      sources,
      ...(post ? { postUrl: post } : {}),
      ...(declared.length ? { declared } : {}),
      ...(subs.length ? { subs } : {}),
      ...(duration ? { duration } : {}),
      ...(height ? { height } : {}),
      ...(isAudio ? { isAudio } : {}),
      key: `${pageUrl}|${post ?? ''}|${src}`,
    };
  }

  private options(): Promise<VideoOptionsResult | undefined> {
    const c = this.context();
    const hit = this.cache.get(c.key);
    if (hit && Date.now() - hit.at < 600_000) return hit.res;
    const res = sendInternal<VideoOptionsResult>({
      kind: 'videoOptions',
      pageUrl: c.pageUrl,
      title: c.title,
      sources: c.sources,
      ...(c.postUrl ? { postUrl: c.postUrl } : {}),
      ...(c.declared ? { declared: c.declared } : {}),
      ...(c.subs ? { subs: c.subs } : {}),
      ...(c.duration ? { duration: c.duration } : {}),
      ...(c.height ? { height: c.height } : {}),
      ...(c.isAudio ? { isAudio: c.isAudio } : {}),
    });
    this.cache.set(c.key, { at: Date.now(), res });
    // Don't cache failures/empties for long.
    void res.then((r) => {
      if ((!r || !r.options.length) && this.cache.get(c.key)?.res === res) this.cache.delete(c.key);
    });
    return res;
  }

  private closeMenu(): void {
    if (this.contextOnly) this.hide(true);
    else this.resetMenu();
  }

  private resetMenu(): void {
    if (!this.host) return;
    this.menuOpen = false;
    this.menuSession++;
    this.menu.classList.remove('open');
    this.pill.setAttribute('aria-expanded', 'false');
  }

  private async toggleMenu(): Promise<void> {
    if (this.menuOpen) {
      this.closeMenu();
      return;
    }
    if (!this.current || this.fullscreen.active) return;
    this.menuOpen = true;
    this.pill.setAttribute('aria-expanded', 'true');
    this.menu.classList.add('open');
    this.position();
    if (!this.menuOpen) return;
    const session = ++this.menuSession;
    const ctx = this.context();
    this.menu.innerHTML = `<div class="loading"><span class="spin"></span>${t('findingQualities')}</div>`;
    // On a video site's single post / video page "Best quality" works right away: the app picks
    // the best format (within the preferred quality) once it has read the page.
    const best = this.bestTarget(ctx);
    if (best) {
      this.menu.insertAdjacentHTML(
        'beforeend',
        `<button class="item" role="menuitem" data-id="best"><span class="ic">${icons.film(18)}</span><span class="tx"><span class="l">${t('bestQuality')}</span><span class="d">${t('downloadBeforeList')}</span></span><span class="go">${icons.download(16)}</span></button>`,
      );
      this.menu.querySelector<HTMLButtonElement>('.item[data-id="best"]')!.addEventListener('click', (e) => {
        e.stopPropagation();
        if (!e.isTrusted) return;
        void this.choose({ id: 'fmt:best', label: t('bestQuality'), group: 'video', formatId: 'best' }, ctx.title, ctx.key, best);
      });
    }
    const res = await this.options();
    if (session !== this.menuSession) return;
    if (ctx.key !== this.context().key) return this.closeMenu();
    this.renderMenu(ctx.title, ctx.key, res);
  }

  private renderMenu(title: string, key: string, res: VideoOptionsResult | undefined): void {
    const head = `<div class="head">${prismMark(16)}<span class="t">${esc(titleOf(res, title))}</span><span class="src">${res?.source === 'probe' ? 'Prism' : t('detected')}</span></div>`;
    if (!res) {
      this.menu.innerHTML = `${head}<div class="note">${t('overlayRestarting')}</div>`;
      return;
    }
    const own = res.options.some((o) => o.group === 'element');
    const groups: Array<[VideoOption['group'], string]> = [
      ['element', t('thisVideo')],
      ['video', t('video')],
      ['audio', t('audioOnly')],
      ['stream', own ? t('otherStreams') : t('streamsOnPage')],
    ];
    const hasVideo = res.options.some((o) => o.group === 'video' || o.group === 'element');
    const hasAudio = res.options.some((o) => o.group === 'audio');
    const heights = [...new Set(res.options.map((o) => (/(\d{3,4}p)/i.exec(o.label)?.[1] ?? '').toLowerCase()).filter(Boolean))];
    const showFilters = (hasVideo && hasAudio) || heights.length >= 2;
    let html = head;
    if (showFilters) {
      html += '<div class="filters" role="tablist">';
      html += `<button class="fbtn on" data-fg="all">All</button>`;
      if (hasVideo) html += `<button class="fbtn" data-fg="video">${t('video')}</button>`;
      if (hasAudio) html += `<button class="fbtn" data-fg="audio">${t('audioOnly')}</button>`;
      for (const h of heights.slice(0, 5)) html += `<button class="fbtn" data-fh="${esc(h)}">${esc(h)}</button>`;
      html += '</div>';
    }
    if (res.notice) html += `<div class="note">${esc(res.notice)}</div>`;
    if (!res.options.length) {
      html += `<div class="empty">${t('noStreams')}</div>`;
    }
    const rendered: VideoOption[] = [];
    for (const [g, label] of groups) {
      const items = res.options.filter((o) => o.group === g);
      if (!items.length) continue;
      if (res.source === 'probe' || g === 'stream' || g === 'element') html += `<div class="group" data-group="${g}">${label}</div>`;
      for (const o of items) {
        const ic = g === 'audio' ? icons.audio(18) : g === 'stream' ? icons.stream(18) : icons.film(18);
        const hTag = (/(\d{3,4}p)/i.exec(o.label)?.[1] ?? '').toLowerCase();
        rendered.push(o);
        const drmAttr = o.drm ? ' disabled aria-disabled="true"' : '';
        html += `<button class="item" role="menuitem" data-group="${g}" data-h="${esc(hTag)}"${drmAttr}><span class="ic">${ic}</span><span class="tx"><span class="l">${esc(o.label)}${o.drm ? ' (DRM)' : ''}</span>${o.detail ? `<span class="d">${esc(o.detail)}</span>` : ''}</span><span class="go">${icons.download(16)}</span></button>`;
      }
    }
    const subs = res.subtitles ?? [];
    if (subs.length) {
      html += `<div class="group">${t('subtitles')}</div>`;
      for (const s of subs) {
        const label = [s.label || s.lang || s.ext.toUpperCase(), s.ext.toUpperCase()].filter(Boolean).join(' · ');
        html += `<button class="item sub-item" role="menuitem"><span class="ic">${icons.link(16)}</span><span class="tx"><span class="l">${esc(label)}</span></span><span class="go">${icons.download(16)}</span></button>`;
      }
    }
    this.menu.innerHTML = html;
    if (showFilters) {
      let activeGroup = 'all';
      let activeHeight = '';
      const applyFilter = () => {
        this.menu.querySelectorAll<HTMLButtonElement>('.item:not(.sub-item)').forEach((b) => {
          const g = b.dataset.group ?? '';
          const h = b.dataset.h ?? '';
          const gOk = activeGroup === 'all' || (activeGroup === 'video' ? g === 'video' || g === 'element' || g === 'stream' : g === activeGroup);
          const hOk = !activeHeight || h === activeHeight;
          b.hidden = !(gOk && hOk);
        });
        this.menu.querySelectorAll<HTMLElement>('.group[data-group]').forEach((hdr) => {
          const g = hdr.dataset.group;
          hdr.hidden = ![...this.menu.querySelectorAll<HTMLButtonElement>(`.item[data-group="${g}"]`)].some((b) => !b.hidden);
        });
      };
      this.menu.querySelectorAll<HTMLButtonElement>('.fbtn').forEach((fb) => {
        fb.addEventListener('click', (e) => {
          e.stopPropagation();
          if (fb.dataset.fg) {
            activeGroup = fb.dataset.fg;
            activeHeight = '';
          } else if (fb.dataset.fh) {
            activeHeight = activeHeight === fb.dataset.fh ? '' : fb.dataset.fh;
          }
          this.menu.querySelectorAll<HTMLButtonElement>('.fbtn').forEach((x) => {
            x.classList.toggle('on', (x.dataset.fg && x.dataset.fg === activeGroup) || (Boolean(x.dataset.fh) && x.dataset.fh === activeHeight));
          });
          applyFilter();
        });
      });
    }
    this.menu.querySelectorAll<HTMLButtonElement>('.item:not(.sub-item)').forEach((btn, idx) => {
      const opt = rendered[idx];
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        if (!e.isTrusted || !opt) return;
        void this.choose(opt, titleOf(res, title), key, opt.formatId ? res.pageUrl : undefined);
      });
    });
    this.menu.querySelectorAll<HTMLButtonElement>('.sub-item').forEach((btn, idx) => {
      const sub = subs[idx];
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        if (!e.isTrusted || !sub) return;
        this.closeMenu();
        void sendInternal<ActionResult>({ kind: 'downloadSubtitle', pageUrl: res.pageUrl ?? this.context().pageUrl, title: titleOf(res, title), subtitle: sub }).then((r) => {
          if (r?.ok) {
            const lbl = this.pill.querySelector('.label');
            if (lbl) lbl.textContent = t('sentToPrism');
            setTimeout(() => this.resetPill(), 1800);
          }
        });
      });
    });
  }

  /** Where "Best quality" can go before the list is in: a video site's single post or video page. */
  private bestTarget(c: { pageUrl: string; postUrl?: string }): string | undefined {
    const page = c.postUrl ?? (postUrl(c.pageUrl, c.pageUrl) ? c.pageUrl : undefined);
    return isVideoSite(page, this.videoSites) ? page : undefined;
  }

  /** `pageUrl`: the page the app read this format from (the post on a feed), else this page. */
  private async choose(option: VideoOption, title: string, key: string, pageUrl?: string): Promise<void> {
    if (!this.menuOpen || this.fullscreen.active) return;
    const ctx = this.context();
    this.closeMenu();
    if (key !== ctx.key) return;
    const session = this.menuSession;
    const label = this.pill.querySelector('.label')!;
    if (this.current) label.textContent = t('sending');
    const r = await sendInternal<ActionResult>({ kind: 'videoDownload', pageUrl: pageUrl ?? ctx.pageUrl, title, option });
    if (!this.current || session !== this.menuSession || ctx.key !== this.context().key) return;
    if (r?.ok) {
      this.pill.classList.add('done');
      label.textContent = t('sentToPrism');
      this.pill.querySelector('.chev')!.innerHTML = icons.check(14);
    } else {
      this.pill.classList.add('err');
      label.textContent = r?.error ? t('prismUnavailable') : t('failed');
      this.pill.title = r?.error ?? t('couldNotReachPrism');
    }
    setTimeout(() => {
      if (session === this.menuSession && ctx.key === this.context().key) this.resetPill();
    }, 2200);
  }

  private resetPill(): void {
    if (!this.host) return;
    this.pill.classList.remove('done', 'err');
    this.pill.title = t('downloadThisVideo');
    this.pill.querySelector('.label')!.textContent = t('download');
    this.pill.querySelector('.chev')!.innerHTML = icons.chevronDown(14);
  }
}
