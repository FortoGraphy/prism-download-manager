import Foundation
import PrismCore

// What Prism Browser reads from a page. The script lives in a world of its own: the page neither
// sees it nor can change it, and it only looks. What it sends is a stranger's text all the same,
// so `PageReport` takes nothing it doesn't know, and only so much of it.

/// What one frame of a page has. A frame always sends its whole list.
nonisolated struct PageReport: Equatable, Sendable {
    /// Made by the frame itself; a new document has a new one.
    var frame: String
    var top: Bool
    var url: String
    var links: [PageLink]
    /// A video plays there and its address can't be read (it comes in pieces).
    var hidden: Bool

    static let most = 400

    init(frame: String, top: Bool = true, url: String = "", links: [PageLink] = [], hidden: Bool = false) {
        self.frame = frame
        self.top = top
        self.url = url
        self.links = links
        self.hidden = hidden
    }

    init?(_ body: Any) {
        guard let b = body as? [String: Any], let frame = b["frame"] as? String, (1...64).contains(frame.count) else { return nil }
        self.init(frame: frame, top: b["top"] as? Bool ?? false, url: Self.text(b["url"], 8192) ?? "", hidden: b["hidden"] as? Bool ?? false)
        for one in (b["links"] as? [[String: Any]] ?? []).prefix(Self.most) {
            guard let url = Self.text(one["url"], 8192), let tag = Self.text(one["tag"], 16) else { continue }
            links.append(PageLink(
                url: url, text: Self.text(one["text"], 300), tag: tag, mime: Self.text(one["mime"], 100),
                size: (one["size"] as? NSNumber).flatMap { $0.doubleValue > 0 && $0.doubleValue < 1e15 ? $0.uint64Value : nil },
                duration: (one["duration"] as? NSNumber).flatMap { $0.doubleValue.isFinite && $0.doubleValue > 0 ? $0.doubleValue : nil }
            ))
        }
    }

    /// An address longer than `most` is cut to nothing: half of an address leads elsewhere.
    private static func text(_ v: Any?, _ most: Int) -> String? {
        guard let s = v as? String, !s.isEmpty, s.utf8.count <= most * 4 else { return nil }
        return s.count <= most ? s : most > 1000 ? nil : String(s.prefix(most))
    }
}

/// What is under the finger, for the menu that comes when it stays there.
nonisolated struct TouchedElement: Equatable, Sendable {
    var link: String?
    var text: String?
    var picture: String?
    var media: String?

    init(link: String? = nil, text: String? = nil, picture: String? = nil, media: String? = nil) {
        self.link = link
        self.text = text
        self.picture = picture
        self.media = media
    }

    init?(_ body: Any) {
        guard let b = body as? [String: Any], let t = b["touched"] as? [String: Any] else { return nil }
        func text(_ key: String) -> String? { (t[key] as? String).flatMap { $0.isEmpty || $0.utf8.count > 16384 ? nil : $0 } }
        self.init(link: text("link"), text: text("text").map { String($0.prefix(200)) }, picture: text("picture"), media: text("media"))
    }
}

nonisolated enum PageScript {
    static let world = "prism"
    static let handler = "prism"

    /// Runs in every frame, at the start of its document.
    ///
    /// - It looks at the elements after the page has changed, at most once in 900 ms, and only as
    ///   long as something is new.
    /// - What the page loads by itself (also through a service worker) comes from the browser's own
    ///   list of requests, so nothing of the page is replaced and no site can tell.
    static let source = """
    (() => {
      if (window.__prism) return;
      window.__prism = true;
      // Where people write their Google password Prism doesn't look at anything.
      if (location.hostname === 'accounts.google.com') return;
      const port = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.\(handler);
      if (!port) return;
      const frame = Math.random().toString(36).slice(2) + Math.random().toString(36).slice(2);
      const top = window.top === window;
      const MOST = \(PageReport.most);
      const PAGES = /^(html?|xhtml|php\\d?|aspx?|jspx?|cgi|do|action|cfm|shtml)$/i;
      const MEDIA = /\\.(m3u8|mpd|mp4|m4v|webm|mkv|mov|flv|avi|ogv|3gp|wmv|mp3|m4a|aac|ogg|oga|opus|flac|wav|wma)$/i;
      const seen = new Map(), rows = new Map();
      let href = location.href, since = 0, last = '', timer = 0, ran = 0, pause = 900;

      const absolute = (u) => { try { return new URL(u, document.baseURI).href; } catch { return ''; } };
      const path = (u) => { try { return new URL(u).pathname; } catch { return ''; } };
      const clean = (s, n) => (s || '').replace(/\\s+/g, ' ').trim().slice(0, n);

      const largest = (set) => {
        let best = '', size = 0;
        for (const part of (set || '').split(/,\\s+/)) {
          const [u, d] = part.trim().split(/\\s+/);
          const n = parseFloat(d) || 1;
          if (u && n > size) { best = u; size = n; }
        }
        return best;
      };

      const requests = (list) => {
        for (const e of list) {
          if (e.startTime < since || seen.size > 3000) continue;
          const media = MEDIA.test(path(e.name)) || /^(video|audio)\\//.test(e.contentType || '') || /mpegurl|dash\\+xml/.test(e.contentType || '');
          if (!media || !/^https?:/.test(e.name)) continue;
          // Many requests that differ only in numbers are pieces of one stream.
          const row = e.name.split('?')[0].replace(/\\d+/g, '#');
          if (!seen.has(e.name)) rows.set(row, (rows.get(row) || 0) + 1);
          if (rows.get(row) === 6) for (const [u, l] of seen) if (l.row === row) seen.delete(u);
          if (rows.get(row) >= 6) continue;
          // Only a whole answer tells the size of the file.
          const whole = e.responseStatus === 200 && e.encodedBodySize > 0;
          if (!seen.has(e.name)) { seen.set(e.name, { row, url: e.name, tag: 'request', mime: e.contentType || undefined, size: whole ? e.encodedBodySize : undefined }); later(); }
        }
      };

      const collect = () => {
        const out = [], had = new Set();
        let hidden = false;
        const add = (l) => {
          if (!l.url || out.length >= MOST || had.has(l.url) || !/^(https?|magnet):/i.test(l.url)) return;
          had.add(l.url);
          out.push(l);
        };
        for (const m of document.querySelectorAll('video, audio')) {
          const kind = m.tagName.toLowerCase();
          const now = m.currentSrc || m.src || '';
          const about = { tag: kind, mime: undefined, duration: Number.isFinite(m.duration) && m.duration > 0 ? m.duration : undefined, text: m.videoHeight ? m.videoHeight + 'p' : undefined };
          const list = [...m.querySelectorAll('source[src]')];
          const type = (u) => (list.find((s) => absolute(s.getAttribute('src')) === u) || {}).type || (kind === 'audio' ? 'audio/*' : 'video/*');
          if (now) { const u = absolute(now); add({ ...about, url: u, mime: type(u) }); }
          for (const s of list) { const u = absolute(s.getAttribute('src')); add({ url: u, tag: 'source', mime: type(u), duration: about.duration }); }
          if (/^blob:/.test(now) && kind === 'video' && (m.videoWidth > 200 || m.duration > 5)) hidden = true;
        }
        for (const l of seen.values()) add({ url: l.url, tag: l.tag, mime: l.mime, size: l.size });
        const links = document.links;
        for (let i = 0; i < links.length && i < 20000 && out.length < MOST; i++) {
          const a = links[i];
          if (/^magnet:/i.test(a.protocol)) { add({ url: a.href, tag: 'a', text: clean(a.textContent, 120) }); continue; }
          if (!/^https?:$/.test(a.protocol)) continue;
          const ext = /\\.([a-z0-9]{1,8})$/i.exec(a.pathname);
          if ((ext && !PAGES.test(ext[1])) || a.hasAttribute('download')) add({ url: a.href, tag: 'a', text: clean(a.textContent || a.title, 120) });
        }
        for (const i of document.images) {
          if (out.length >= MOST) break;
          // Icons, faces and points that only count visitors aren't pictures to download.
          if (Math.max(i.naturalWidth, i.width) < 160 || Math.max(i.naturalHeight, i.height) < 120) continue;
          add({ url: absolute(largest(i.srcset) || i.currentSrc || i.src), tag: 'img', mime: 'image/*', text: clean(i.alt, 60) });
        }
        return { out, hidden };
      };

      const send = () => {
        timer = 0;
        ran = Date.now();
        if (location.href !== href) {
          // The page has changed itself into another one without loading.
          if (location.href.split('#')[0] !== href.split('#')[0]) { seen.clear(); rows.clear(); since = performance.now() - 1500; }
          href = location.href;
        }
        const { out, hidden } = collect();
        // A page with a great many links is looked at less often.
        pause = Math.max(900, (Date.now() - ran) * 40);
        const text = JSON.stringify([out, hidden, href]);
        if (text === last) return;
        last = text;
        port.postMessage({ frame, top, url: href, links: out, hidden });
      };
      // Right after such a change more often: the button waits for what the new page has.
      let noticed = location.href, quick = 0;
      const later = () => {
        if (document.visibilityState === 'hidden') return;
        if (location.href !== noticed) { noticed = location.href; quick = Date.now() + 2500; clearTimeout(timer); timer = 0; }
        const gap = Date.now() < quick ? Math.max(350, pause / 3) : pause;
        if (!timer) timer = setTimeout(send, Math.max(250, ran + gap - Date.now()));
      };

      try { new PerformanceObserver((l) => requests(l.getEntries())).observe({ type: 'resource', buffered: true }); } catch {}
      const watch = () => {
        new MutationObserver(later).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ['src', 'href', 'srcset'] });
        later();
      };
      if (document.documentElement) watch(); else document.addEventListener('readystatechange', watch, { once: true });
      for (const e of ['DOMContentLoaded', 'visibilitychange']) document.addEventListener(e, later);
      for (const e of ['load', 'popstate', 'hashchange']) window.addEventListener(e, later);
      // Back in a page the browser had kept: Prism has forgotten what it said.
      window.addEventListener('pageshow', () => { last = ''; later(); });
      for (const e of ['loadedmetadata', 'playing', 'durationchange']) document.addEventListener(e, later, true);
      window.addEventListener('pagehide', () => port.postMessage({ gone: frame }));

      const touched = (e) => {
        const t = e.composedPath ? e.composedPath()[0] : e.target;
        if (!t || !t.closest) return;
        const p = (e.touches && e.touches[0]) || e;
        const a = t.closest('a[href]');
        const under = document.elementsFromPoint(p.clientX, p.clientY);
        const picture = under.find((x) => x.tagName === 'IMG');
        const media = under.find((x) => x.tagName === 'VIDEO' || x.tagName === 'AUDIO');
        port.postMessage({ real: e.isTrusted, touched: {
          link: a ? a.href : '', text: a ? clean(a.textContent || a.title, 200) : '',
          picture: picture ? absolute(largest(picture.srcset) || picture.currentSrc || picture.src) : '',
          media: media ? absolute(media.currentSrc || media.src) : '',
        } });
      };
      document.addEventListener('touchstart', touched, { capture: true, passive: true });
      document.addEventListener('mousedown', touched, { capture: true, passive: true });
      // A tap on a link or a button, not a finger that only scrolls over them.
      document.addEventListener('click', (e) => {
        const t = e.composedPath ? e.composedPath()[0] : e.target;
        if (t && t.closest && t.closest('a[href], button, input, summary, label, [role=button], [role=link], [onclick]')) port.postMessage({ picked: e.isTrusted });
      }, { capture: true, passive: true });
      // A link opened with the keyboard is the user's wish too; an event made by the page isn't.
      document.addEventListener('keydown', (e) => { if (e.isTrusted && (e.key === 'Enter' || e.key === ' ')) port.postMessage({ real: true }); }, { capture: true, passive: true });
    })();
    """
}
