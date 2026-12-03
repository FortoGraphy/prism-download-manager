// Local test site: a page with a downloadable .zip link, a <video>, images and links, and a
// LinkedIn-like feed (/feed.html) where an autoplaying ad sits above the post's own video.
import { createServer } from 'node:http';
import { deflateSync } from 'node:zlib';

const ZIP_SIZE = 2 * 1024 * 1024;
// The ad is the biggest file on the feed page, so "largest sniffed stream first" picks it.
const MP4_SIZES = { 'clip.mp4': 300 * 1024, 'ad.mp4': 900 * 1024, 'post-720p.mp4': 500 * 1024, 'post-640p.mp4': 400 * 1024, 'post-360p.mp4': 200 * 1024 };

// Image fixtures are real decodable PNGs sized on purpose: everything that should survive popup tile
// culling is a square of ≥80px (the floor in `shared/media-preview.ts`), `/img/avatar.png` stays under it, and
// `/img/gone.png` exists only as a *referenced* address (the handler 404s it) so failure paths run against real
// responses. Posters sit in their stream's own directory so poster matching (`background/posters.ts`, tier 1) has
// an exact target.
const IMAGES = {
  '/img/a.png': [120, 120, '#5a7d9a'],
  '/img/b.png': [120, 120, '#6b8f5a'],
  '/img/p1.png': [200, 200, '#c9713c'],
  '/img/p2.png': [200, 200, '#3ca37a'],
  '/img/p3.png': [200, 200, '#8a6db1'],
  '/img/p4.png': [200, 200, '#b1454f'],
  '/img/p5.png': [200, 200, '#4f6fb1'],
  '/img/avatar.png': [40, 40, '#3f3f46'],
  '/media/poster-clip.png': [640, 360, '#22364a'],
  '/media/poster-post.png': [640, 360, '#2f4a22'],
  '/media/poster-ad.png': [640, 360, '#4a2f22'],
};

/** Byte-range support per audio fixture: the popup enables its seek slider only where the server advertises ranges. */
const AUDIO = { '/audio/track.wav': true, '/audio/norange.wav': false };
const WAV_SIZE = 96 * 1024; // above `MIN_DIRECT_MEDIA_BYTES`, so the row is listed at all

const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();
function crc32(buf) {
  let c = 0xffffffff;
  for (const b of buf) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'latin1'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
}
const PNG_CACHE = new Map();
/** A solid-colour PNG of exact natural size: tiles decode for real, so culling depends on size alone. */
function pngImage(width, height, hex) {
  const cacheKey = `${width}x${height}${hex}`;
  const hit = PNG_CACHE.get(cacheKey);
  if (hit) return hit;
  const rgb = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // 8-bit
  ihdr[9] = 2; // truecolour RGB
  const row = Buffer.alloc(1 + width * 3); // filter byte 0, then every pixel
  for (let x = 0; x < width; x++) row.set(rgb, 1 + x * 3);
  const idat = deflateSync(Buffer.concat(Array.from({ length: height }, () => row)));
  const out = Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), pngChunk('IHDR', ihdr), pngChunk('IDAT', idat), pngChunk('IEND', Buffer.alloc(0))]);
  PNG_CACHE.set(cacheKey, out);
  return out;
}
/**
 * Per-path request counts, read directly by the driver (same process as the server): the preview scenarios use
 * these to prove "each asset is tried once" across status refreshes — culled and dead assets must not be re-fetched.
 * `lastHeaders` records what the client actually sent, which is how the harness proves previews carry no
 * cookie and never advertise the extension origin.
 */
const HITS = new Map();
/** @type {Map<string, Record<string, string>>} */
const HEADERS = new Map();
export function hitCount(pathname) {
  return HITS.get(pathname) ?? 0;
}
/** Last request headers seen for a path, so scenarios can assert what previews actually send. */
export function lastHeaders(pathname) {
  return HEADERS.get(pathname);
}

/** A real WAV container with silent PCM samples: Chromium decodes it and reports a duration, which is what the popup's audio row and seek slider need. */
function wavBody() {
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(WAV_SIZE - 8, 4);
  head.write('WAVE', 8);
  head.write('fmt ', 12);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20); // PCM
  head.writeUInt16LE(1, 22); // mono
  head.writeUInt32LE(8000, 24); // 8 kHz
  head.writeUInt32LE(16000, 28); // byte rate
  head.writeUInt16LE(2, 32); // block align
  head.writeUInt16LE(16, 34); // 16 bit
  head.write('data', 36);
  head.writeUInt32LE(WAV_SIZE - 44, 40);
  return Buffer.concat([head, Buffer.alloc(WAV_SIZE - 44)]);
}

const page = (origin) => `<!doctype html>
<html><head><meta charset="utf-8"><title>Prism e2e page</title>
<style>body{font:15px system-ui;margin:24px;background:#fafafa} video{display:block;background:#123;margin:40px 0}</style></head>
<body>
  <h1>Prism e2e</h1>
  <p id="sel">Selection: <a id="sel-link" href="/files/selected.7z">selected archive</a> and text link ${origin}/files/plain-text.iso here.</p>
  <p><a id="zip" href="/files/test.zip">Download test.zip</a> · <a id="pdf-page" href="/about.html">About page</a> · <a href="https://example.org/ext.rar">external rar</a></p>
  <p><img src="/img/a.png" alt="first" width="120" height="120"> <img src="/img/b.png" alt="second" width="120" height="120"></p>
  <video id="vid" src="/media/clip.mp4" poster="/media/poster-clip.png" width="640" height="360" controls preload="auto" muted></video>
  <p style="height:600px">filler</p>
</body></html>`;

// Like a LinkedIn feed: video.js players (`video.vjs-tech`), the post lists its qualities in
// `data-sources` and plays one of them; a promoted post autoplays muted above it. Posters are declared the
// way such pages declare them — a `<video poster>` per player plus a page-level `og:image` — so popup rows
// get real thumbnails from metadata only.
const feed = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Feed | Prism e2e</title>
<meta property="og:image" content="/media/poster-post.png">
<style>body{font:15px system-ui;margin:24px;background:#f4f2ee} .post{background:#fff;margin:0 0 40px;padding:12px;width:640px} video{display:block;background:#123}</style></head>
<body>
  <div class="post" data-urn="urn:li:fsd_update:(urn:li:activity:7000000000000000001,MAIN_FEED,EMPTY,DEFAULT,false)"><p>Promoted</p>
    <video id="ad" class="vjs-tech" src="/media/ad.mp4" poster="/media/poster-ad.png" width="640" height="360" muted autoplay loop playsinline preload="auto"></video></div>
  <div class="post" data-urn="urn:li:activity:7000000000000000002"><p>A post with a video</p>
    <video id="post" class="vjs-tech" src="/media/post-640p.mp4" poster="/media/poster-post.png" width="640" height="360" muted playsinline preload="auto"
      data-sources='[{"src":"/media/post-360p.mp4","type":"video/mp4"},{"src":"/media/post-720p.mp4","type":"video/mp4"},{"src":"/media/post-640p.mp4","type":"video/mp4"}]'></video></div>
  <p style="height:600px">filler</p>
</body></html>`;

// Like LinkedIn's newer UI (search, company and feed pages): the page scrolls inside
// main#workspace; a post is a [role=listitem] card with no link or id around its video; the id
// is only in the componentkey of the post's text block, a sibling branch of the video. Card 2 is
// a repost with its own text around the original post; card 3 has no text (no id at all).
const commentary = (kind, id) =>
  `translatable-commentary-FeTranslationUrn(contentUrnCommentUrn=null, contentUrnGroupPostUrn=null, contentUrnShareUrn=${kind === 'share' ? `ContentUrnShareUrn(shareUrn=ShareUrn(shareId=${id}))` : 'null'}, contentUrnUgcPostUrn=${kind === 'ugc' ? `ContentUrnUgcPostUrn(userGeneratedContentPostUrn=UserGeneratedContentPostUrn(userGeneratedContentId=${id}))` : 'null'}, detectedLocale=, targetLocale=en)`;
const cards = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Search | Prism e2e</title>
<style>body{margin:0;font:15px system-ui} main{position:fixed;inset:0;overflow:auto;padding:24px} [role=listitem]{background:#fff;margin:0 0 40px;padding:12px;width:640px} video{display:block;background:#123}</style></head>
<body><main id="workspace"><div role="list">
  <div role="listitem" componentkey="update-card-focusa1FeedType_FLAGSHIP_SEARCH">
    <div><div><a href="/company/example-one/">Company one</a></div><div><span componentkey="${commentary('ugc', '7500000000000000011')}">Post text</span></div></div>
    <div><div><video id="nv1" src="/media/clip.mp4" width="640" height="360" muted playsinline preload="auto"></video></div></div>
  </div>
  <div role="listitem" componentkey="update-card-focusb2FeedType_FLAGSHIP_SEARCH">
    <div><a href="/in/example-two/">Person two</a></div>
    <div><span componentkey="${commentary('ugc', '7500000000000000022')}">Repost text</span></div>
    <div class="shared"><div><span componentkey="${commentary('share', '7500000000000000033')}">Original text</span></div>
      <div><div><video id="nv2" src="/media/post-360p.mp4" width="640" height="360" muted playsinline preload="auto"></video></div></div></div>
  </div>
  <div role="listitem" componentkey="update-card-focusc3FeedType_FLAGSHIP_SEARCH">
    <div><a href="/company/example-three/">Company three</a></div>
    <div><div><video id="nv3" src="/media/post-640p.mp4" width="640" height="360" muted playsinline preload="auto"></video></div></div>
  </div>
</div><p style="height:600px">filler</p></main></body></html>`;

// Like an X timeline (a "video site" in step 2c): each post is an <article> with links to the
// author's profile and to the post itself; the page URL names no single video.
const timeline = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Home | Prism e2e</title>
<style>body{font:15px system-ui;margin:24px} article{margin:0 0 40px;width:640px} video{display:block;background:#123}</style></head>
<body>
  <article><a href="/alice">Alice</a> · <a href="/alice/status/111">2h</a> <a href="/hashtag/cats">#cats</a>
    <video id="t1" src="/media/clip.mp4" width="640" height="360" muted preload="auto"></video></article>
  <article><a href="/bob">Bob</a> · <a href="/bob/status/222/analytics">stats</a> · <a href="/bob/status/222">3h</a>
    <video id="t2" src="/media/post-640p.mp4" width="640" height="360" muted preload="auto"></video></article>
  <article><a href="/carol">Carol</a> · <a href="/carol/status/333">5h</a>
    <video id="t4" src="/media/clip.mp4" width="640" height="360" muted preload="auto"></video></article>
  <a href="/reel/R1abc/" title="Instagram Explore style tile"><video id="t3" src="/media/post-360p.mp4" width="640" height="360" muted preload="auto"></video></a>
  <p style="height:600px">filler</p>
</body></html>`;

// A player that loads HLS manifests from script (as hls.js does): `src` is the manifest path on this
// host, or a full URL (another host: the cross-site case); a second one on `/slow/` hangs in the app.
const hlsPage = (src) => `<!doctype html>
<html><head><meta charset="utf-8"><title>HLS player | Prism e2e</title></head>
<body style="margin:24px"><video id="hv" width="640" height="360" muted style="display:block;background:#123"></video>
<script>fetch(${JSON.stringify(src)}, { mode: 'no-cors' }); fetch('/hls/slow/master.m3u8');</script>
<p style="height:600px">filler</p></body></html>`;

// Preview fixtures, one page holding everything the popup's preview feature reads: a progressive video with
// its own poster, an HLS manifest row whose only declared poster is page metadata (`twitter:image`) that answers
// **404** — so the poster-failure path (kind glyph inside the cell, heading count untouched, exactly one fetch)
// runs against real bytes, two audio files from servers that differ in exactly one header (byte ranges), and images
// sized for the culling rule: five ≥80px plates, a 40px avatar, and one address that no longer exists.
const previewsPage = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Previews | Prism e2e</title>
<meta property="og:image" content="/media/poster-clip.png">
<meta name="twitter:image" content="/hls/gone.png">
<style>body{font:15px system-ui;margin:24px;background:#f7f7f8} video,audio{display:block;margin:14px 0;background:#123}</style></head>
<body>
  <h1>Previews</h1>
  <video id="pv-clip" src="/media/clip.mp4" poster="/media/poster-clip.png" width="640" height="360" muted playsinline preload="auto"></video>
  <video id="pv-hls" width="640" height="360" muted preload="none"></video>
  <script>fetch('/hls/master.m3u8');</script>
  <audio id="aud-ranged" src="/audio/track.wav" preload="auto" controls></audio>
  <audio id="aud-norange" src="/audio/norange.wav" preload="auto" controls></audio>
  <div class="plates">
    <img src="/img/p1.png" alt="Plate one" width="200" height="200">
    <img src="/img/p2.png" alt="Plate two" width="200" height="200">
    <img src="/img/p3.png" alt="Plate three" width="200" height="200">
    <img src="/img/p4.png" alt="Plate four" width="200" height="200">
    <img src="/img/p5.png" alt="Plate five" width="200" height="200">
    <img src="/img/avatar.png" alt="Avatar" width="40" height="40">
    <img src="/img/gone.png" alt="Gone plate" width="200" height="200">
  </div>
  <p style="height:600px">filler</p></body></html>`;

// Scroll fixture for the live-list scenario: one player at load, then "#load-more" appends two more - the same
// stream at other heights, the way an infinite-scroll feed reloads a post. The harness proves an open popup picks
// them up by itself AND keeps them as one row instead of spawning duplicates.
const scrollPage = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Feed | Prism e2e</title></head>
<body style="margin:24px;font:15px system-ui">
  <h1>Feed</h1>
  <div id="feed"><video id="v1" src="/media/post-720p.mp4" width="320" height="180" muted playsinline preload="auto"></video></div>
  <button id="load-more">Load more</button>
  <script>document.getElementById('load-more').onclick = () => {
    for (const s of ['/media/post-640p.mp4', '/media/post-360p.mp4']) {
      const v = document.createElement('video');
      v.src = s; v.muted = true; v.playsInline = true; v.preload = 'metadata';
      document.getElementById('feed').append(v);
      // Autoplay policy is the least of our problems here: ask for the bytes directly so the response arrives
      // no matter how the browser feels about unmuted gestures.
      fetch(s, { mode: 'no-cors' });
    }
  };</script>
  <p style="height:900px">scroll filler</p></body></html>`;

// Rendition fixture for the quality-picker scenario: ONE video the site fetches three times under its own
// height names. Every address must stay downloadable, but they belong to a single row - this is exactly the
// click-multiplies-duplicates shape that users report.
const familyPage = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Renditions | Prism e2e</title></head>
<body style="margin:24px;font:15px system-ui">
  <h1>Renditions</h1>
  <video id="fam" src="/media/post-720p.mp4" width="400" height="225" muted playsinline preload="auto"></video>
  <script>for (const s of ['/media/post-640p.mp4', '/media/post-360p.mp4']) fetch(s, { mode: 'no-cors' });</script>
  <p style="height:600px">filler</p></body></html>`;

// Single-page-app fixture: `/spa.html` changes "view" with `history.pushState` and swaps its player, exactly like
// a viewer SPA does — no commit event ever reaches the extension, so this is what proves the list follows the view.
const spaPage = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Viewer | Prism e2e</title></head>
<body style="margin:24px;font:15px system-ui">
  <h1>First view</h1>
  <div id="root">
    <audio id="aud-one" src="/audio/track.wav" preload="auto" controls></audio>
    <button id="next-view">Next view</button>
  </div>
  <script>document.getElementById('next-view').onclick = () => {
    history.pushState({}, '', '/viewer/second');
    document.title = 'Second view';
    document.getElementById('root').innerHTML = '<audio id="aud-two" src="/audio/norange.wav" preload="auto" controls></audio>';
  };</script>
  <p style="height:400px">filler</p></body></html>`;

// Excluded-domain fixture for the preview refusal scenario (`never-capture.test`, the literal in
// `mock-app.mjs` MOCK_SETTINGS). Playwright fulfils these bytes for that host, so the popup runs against a
// page whose previews the site policy must refuse. The images are here on purpose: tiles *would* exist if the
// gate did not refuse this origin first.
const offsitePage = () => `<!doctype html>
<html><head><meta charset="utf-8"><title>Album | never-capture</title>
<meta property="og:image" content="/img/p1.png">
<style>body{font:15px system-ui;margin:24px}</style></head>
<body>
  <h1>Album</h1>
  <audio id="off-aud" src="/audio/track.wav" preload="auto" controls></audio>
  <div class="plates">
    <img src="/img/p1.png" alt="Plate one" width="200" height="200">
    <img src="/img/p2.png" alt="Plate two" width="200" height="200">
    <img src="/img/avatar.png" alt="Avatar" width="40" height="40">
  </div>
  <p style="height:600px">filler</p></body></html>`;

/** Bytes for the excluded host's routes, used by the e2e driver's request interception. */
export function offsiteResponse(pathname) {
  if (pathname === '/' || pathname === '/album.html') return { type: 'text/html; charset=utf-8', body: offsitePage() };
  const img = IMAGES[pathname];
  if (img) return { type: 'image/png', body: pngImage(...img) };
  if (AUDIO[pathname] !== undefined) return { type: 'audio/wav', body: wavBody() };
  return null;
}

const MASTER = `#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360
v360.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080
v1080.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720
v720.m3u8
`;

export async function startSite() {
  const server = createServer((req, res) => {
    const url = new URL(req.url, 'http://x');
    HITS.set(url.pathname, (HITS.get(url.pathname) ?? 0) + 1);
    HEADERS.set(url.pathname, { ...req.headers });
    const origin = `http://${req.headers.host}`;
    if (url.pathname === '/' || url.pathname === '/index.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', 'Set-Cookie': 'session=abc123; Path=/' });
      return res.end(page(origin));
    }
    if (url.pathname === '/blob.html') {
      // A player that plays from a blob: URL (as MSE players do): there is no URL to hand over.
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(`<!doctype html><meta charset="utf-8"><title>Blob player | Prism e2e</title>
<body style="margin:24px"><video id="b" width="640" height="360" muted></video>
<script>fetch('/media/clip.mp4').then((r) => r.blob()).then((b) => { document.getElementById('b').src = URL.createObjectURL(b); });</script>`);
    }
    if (url.pathname === '/home') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(timeline());
    }
    if (url.pathname === '/feed.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(feed());
    }
    if (url.pathname === '/scroll.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(scrollPage());
    }
    if (url.pathname === '/family.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(familyPage());
    }
    if (url.pathname === '/previews.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(previewsPage());
    }
    // The pushed route answers too, so reloading inside the fixture SPA keeps working.
    if (url.pathname === '/spa.html' || url.pathname === '/viewer/second') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(spaPage());
    }
    if (url.pathname === '/cards.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(cards());
    }
    if (url.pathname === '/hls.html') {
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      return res.end(hlsPage(url.searchParams.get('src') ?? '/hls/master.m3u8'));
    }
    if (url.pathname.startsWith('/hls/') && url.pathname.endsWith('.m3u8')) {
      res.writeHead(200, { 'Content-Type': 'application/vnd.apple.mpegurl', 'Access-Control-Allow-Origin': '*' });
      return res.end(MASTER);
    }
    if (url.pathname === '/about.html') {
      res.writeHead(200, { 'Content-Type': 'text/html' });
      return res.end('<p>about</p>');
    }
    if (url.pathname.startsWith('/files/')) {
      const name = url.pathname.split('/').pop();
      res.writeHead(200, {
        'Content-Type': 'application/zip',
        'Content-Disposition': `attachment; filename="${name}"`,
        'Content-Length': ZIP_SIZE,
      });
      // Stream slowly so the browser cannot finish before the extension decides.
      let sent = 0;
      const tick = () => {
        if (res.destroyed) return;
        const n = Math.min(64 * 1024, ZIP_SIZE - sent);
        sent += n;
        if (sent >= ZIP_SIZE) return res.end(Buffer.alloc(n));
        res.write(Buffer.alloc(n));
        setTimeout(tick, 50);
      };
      return tick();
    }
    const mp4 = url.pathname.startsWith('/media/') ? MP4_SIZES[url.pathname.slice(7)] : undefined;
    if (mp4) {
      const range = /bytes=(\d+)-(\d*)/.exec(req.headers.range ?? '');
      const start = range ? Number(range[1]) : 0;
      const end = range && range[2] ? Math.min(Number(range[2]), mp4 - 1) : mp4 - 1;
      const headers = { 'Content-Type': 'video/mp4', 'Accept-Ranges': 'bytes', 'Content-Length': end - start + 1 };
      if (range) headers['Content-Range'] = `bytes ${start}-${end}/${mp4}`;
      res.writeHead(range ? 206 : 200, headers);
      return res.end(Buffer.alloc(end - start + 1));
    }
    const img = IMAGES[url.pathname];
    if (img) {
      // Uncached so every popup render decodes real bytes: tile culling is decided by natural size alone.
      res.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'no-store' });
      return res.end(pngImage(img[0], img[1], img[2]));
    }
    const wav = AUDIO[url.pathname];
    if (wav !== undefined) {
      const range = /bytes=(\d+)-(\d*)/.exec(req.headers.range ?? '');
      const headers = { 'Content-Type': 'audio/wav', 'Cache-Control': 'no-store' };
      if (!wav || !range) {
        // Plain GETs carry the `Accept-Ranges` advertisement on servers that support partial content - that
        // is what the sniffer records and what unlocks the popup seek slider. `norange.wav` never advertises.
        if (wav) headers['Accept-Ranges'] = 'bytes';
        headers['Content-Length'] = String(WAV_SIZE);
        res.writeHead(200, headers);
        return res.end(wavBody());
      }
      const start = Number(range[1]);
      const end = range[2] ? Math.min(Number(range[2]), WAV_SIZE - 1) : WAV_SIZE - 1;
      headers['Accept-Ranges'] = 'bytes';
      headers['Content-Length'] = String(end - start + 1);
      headers['Content-Range'] = `bytes ${start}-${end}/${WAV_SIZE}`;
      res.writeHead(206, headers);
      return res.end(wavBody().subarray(start, end + 1));
    }
    res.writeHead(404);
    res.end();
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${server.address().port}`;
  return {
    origin,
    close: () => {
      server.closeAllConnections?.();
      return new Promise((r) => server.close(r));
    },
  };
}
