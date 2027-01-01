package app.prism.mobile.feature.browser

import app.prism.mobile.core.ffi.PageLink
import org.json.JSONArray
import org.json.JSONObject
import kotlin.random.Random

/** The scripts Prism runs in pages. They only read the page and never touch what is typed in it. */
internal object PageScript {
    /**
     * The name of the way out of the page, other in every run: a page can't look for it, and the
     * script takes it away before the page's own scripts start.
     */
    val BRIDGE = "p" + Random.nextLong().toULong().toString(36)

    /** Adds what the page links to and plays to `out`. `seen` keeps what was told already. */
    private const val COLLECT = """
function collect(seen, most) {
  var out = [], FILE = /[^\/]\.(?!html?$|xhtml$|shtml$|php\d?$|aspx?$|jspx?$|cgi$|com$|org$|net$)[a-z0-9]{1,5}$/i;
  function add(url, tag, text, mime, duration) {
    if (!url || url.length > 8000 || out.length >= most || !/^(https?|magnet):/i.test(url)) return;
    var told = (duration ? 2 : 0) + (mime ? 1 : 0) + 1;
    if ((seen[tag + url] || 0) >= told) return;
    seen[tag + url] = told;
    out.push([url, tag, (text || '').replace(/\s+/g, ' ').trim().slice(0, 90), mime || '', duration || 0]);
  }
  var i, el, media = document.querySelectorAll('video,audio');
  for (i = 0; i < media.length; i++) {
    el = media[i];
    var long = isFinite(el.duration) && el.duration > 0 ? el.duration : 0;
    var kind = el.videoWidth > 0 || el.tagName === 'VIDEO' ? 'video' : 'audio';
    var from = el.currentSrc || el.src;
    if (from) add(from, kind, el.title || el.getAttribute('aria-label'), FILE.test(from.split(/[?#]/)[0]) ? '' : kind + '/*', long);
    else for (var s = 0, all = el.querySelectorAll('source'); s < all.length; s++) add(all[s].src, 'source', '', all[s].type, 0);
  }
  var links = document.links;
  for (i = 0; i < links.length && out.length < most; i++) {
    el = links[i];
    if (el.protocol === 'magnet:' || FILE.test(el.pathname || '') || el.hasAttribute('download')) add(el.href, 'a', el.textContent, '', 0);
  }
  var pictures = document.images;
  for (i = 0; i < pictures.length && out.length < most; i++) {
    el = pictures[i];
    if (el.complete && el.naturalWidth >= 200 && el.naturalHeight >= 150) add(el.currentSrc || el.src, 'img', el.alt, 'image/*', 0);
  }
  return out;
}"""

    /**
     * Runs in every frame before the page's scripts. It tells what is new after the page changed,
     * how big a video is that fills the screen, and gives the app files the page made itself
     * (`blob:`), which nobody else can download.
     */
    val START = """(function () {
  'use strict';
  var bridge = window['$BRIDGE'];
  if (!bridge) return;
  try { delete window['$BRIDGE']; } catch (e) {}
  // Where people write their Google password Prism doesn't look at anything.
  if (location.hostname === '${Google.SIGN_IN_HOST}') return;
  function tell(o) { try { bridge.postMessage(JSON.stringify(o)); } catch (e) {} }
  tell({ t: 'here' });
  // The page came back as it was, without loading.
  window.addEventListener('pageshow', function (e) { if (e.persisted) { tell({ t: 'here' }); seen = {}; soon(); } });
$COLLECT
  var seen = {}, at = location.href, page = at.split('#')[0], timer = 0, rest = 600, quick = 0;
  // Another address without loading: what is there is told again, and for a while sooner, for a new player is on its way.
  function turned() {
    at = location.href;
    var now = at.split('#')[0], t = performance.now();
    if (now === page) return;
    page = now;
    seen = {};
    if (timer && t >= quick) { clearTimeout(timer); timer = 0; }
    quick = t + 2500;
  }
  function look() {
    timer = 0;
    if (location.href !== at) turned();
    var t = performance.now(), found = collect(seen, 400);
    // A page with a hundred thousand links must stay smooth: the longer it takes, the rarer it is.
    rest = Math.max(600, (performance.now() - t) * 40);
    if (found.length) tell({ t: 'links', l: found });
    if (found.length >= 400) soon();
  }
  function soon() {
    if (location.href !== at) turned();
    if (!timer) timer = setTimeout(look, performance.now() < quick ? Math.max(350, rest / 3) : rest);
  }
  function begin() {
    soon();
    new MutationObserver(soon).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ['href', 'src', 'srcset'] });
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', begin); else begin();
  ['load', 'loadedmetadata', 'durationchange', 'play'].forEach(function (n) { document.addEventListener(n, soon, true); });
  window.addEventListener('popstate', soon);
  if (window.navigation && navigation.addEventListener) navigation.addEventListener('currententrychange', soon);

  document.addEventListener('fullscreenchange', function () {
    var el = document.fullscreenElement;
    if (!el) return;
    var v = el.tagName === 'VIDEO' ? el : el.querySelector('video');
    if (v) tell({ t: 'full', w: v.videoWidth, h: v.videoHeight });
  });

  var made = {}, names = {};
  var create = URL.createObjectURL, revoke = URL.revokeObjectURL, press = HTMLAnchorElement.prototype.click;
  URL.createObjectURL = function (o) {
    var url = create.apply(URL, arguments);
    if (o instanceof Blob) made[url] = o;
    return url;
  };
  // Pages take a file back the moment they offered it; the app needs a while to ask for it.
  URL.revokeObjectURL = function (url) {
    if (!made[url]) return revoke.apply(URL, arguments);
    setTimeout(function () { delete made[url]; delete names[url]; }, 60000);
    // The web view forgets a download whose address is gone before it gets to it.
    if (names[url]) setTimeout(function () { revoke.call(URL, url); }, 3000); else revoke.call(URL, url);
  };
  function named(a) { if (a && a.download && /^(blob|data):/.test(a.href)) names[a.href.slice(0, 200)] = a.download; }
  HTMLAnchorElement.prototype.click = function () { named(this); return press.apply(this, arguments); };
  // Whether the finger was on something that does something: not on the ground of the page, however much of it a script listens to.
  function acts(el) {
    var on = el.closest('a[href],button,input,select,label,summary,area,[role=button],[role=link],[onclick]') || (getComputedStyle(el).cursor === 'pointer' ? el : null);
    if (!on || on === document.body || on === document.documentElement) return false;
    var r = on.getBoundingClientRect();
    return r.width * r.height < innerWidth * innerHeight * 0.6;
  }
  document.addEventListener('click', function (e) {
    var el = e.target && e.target.closest ? e.target : null;
    if (!el) return;
    if (e.isTrusted && acts(el)) tell({ t: 'tap' });
    named(el.closest('a[download]'));
  }, true);

  var sending = {};
  bridge.onmessage = function (e) {
    var m;
    try { m = JSON.parse(e.data); } catch (x) { return; }
    if (m.t === 'name') return tell({ t: 'name', id: m.id, name: names[m.url.slice(0, 200)] || '' });
    if (m.t === 'stop') { delete sending[m.id]; return; }
    if (m.t === 'blob') {
      var b = made[m.url];
      if (b) { sending[m.id] = { b: b, at: 0 }; tell({ t: 'file', id: m.id, name: names[m.url] || '', type: b.type, size: b.size }); }
      else tell({ t: 'none', id: m.id });
      return;
    }
    if (m.t !== 'more' || !sending[m.id]) return;
    var s = sending[m.id], reader = new FileReader(), part = s.b.slice(s.at, s.at + 393216);
    s.at += part.size;
    reader.onload = function () { tell({ t: 'part', id: m.id, b: String(reader.result).split(',')[1] || '', end: s.at >= s.b.size }); if (s.at >= s.b.size) delete sending[m.id]; };
    reader.onerror = function () { tell({ t: 'none', id: m.id }); };
    reader.readAsDataURL(part);
  };
})();"""

    /** For an old web view that can't run [START]: asked from time to time, only the page itself. */
    val ASK = "(function(){$COLLECT\nreturn JSON.stringify(collect({}, 600));})()"

    /**
     * "Desktop site": pages laid out for the width of a phone are asked for the width of a
     * computer's window. The page sets it by a tag, which may come at any time.
     */
    val WIDE = """(function () {
  if (window !== window.top || location.hostname === '${Google.SIGN_IN_HOST}') return;
  // The scale is written too, or the page keeps the one of the phone version and only a corner shows.
  var room = window.outerWidth || screen.width, want = room >= 1100 ? 'width=' + room : 'width=1100, initial-scale=' + (room / 1100).toFixed(3);
  function wide(m) { if (m.name && m.name.toLowerCase() === 'viewport' && m.content !== want) m.content = want; }
  function all() { document.querySelectorAll('meta[name]').forEach(wide); }
  new MutationObserver(all).observe(document, { childList: true, subtree: true });
  document.addEventListener('DOMContentLoaded', function () {
    all();
    if (!document.querySelector('meta[name="viewport" i]') && document.head) {
      var m = document.createElement('meta'); m.name = 'viewport'; m.content = want; document.head.appendChild(m);
    }
  });
})();"""

    /** What a page told, or `null` when it isn't from [START]. Everything in it is untrusted. */
    fun read(text: String): JSONObject? = if (text.length > MOST) null else runCatching { JSONObject(text) }.getOrNull()

    /** More than one part of a file takes in base64. */
    private const val MOST = 700_000

    fun links(all: JSONArray): List<PageLink> = buildList {
        for (i in 0 until minOf(all.length(), 600)) {
            val l = all.optJSONArray(i) ?: continue
            val url = l.optString(0)
            val tag = l.optString(1)
            if (url.isEmpty() || tag !in TAGS) continue
            add(PageLink(url, l.optString(2).ifEmpty { null }, tag, l.optString(3).ifEmpty { null }, null, l.optDouble(4).takeIf { it > 0 }))
        }
    }

    private val TAGS = setOf("a", "img", "video", "audio", "source")
}
