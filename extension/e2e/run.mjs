// End-to-end test: real Chromium (Playwright's build) + unpacked extension +
// real prism-native-host binary + mock app.
//
//   npm run build && cargo build -p prism-native-host --release && npm run e2e
//
// Env: PRISM_E2E_HEADED=1 to watch, PRISM_HOST_EXE=<path> to use another host binary,
//      PRISM_E2E_BROWSERS=chromium[,chrome] registry keys to register (Windows).
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { mkdirSync } from 'node:fs';
import { chromium } from 'playwright';
import { progressItem, startMockApp } from './mock-app.mjs';
import { startSite } from './site.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const shots = join(here, 'artifacts');
const extDir = resolve(here, '..', 'build', 'chromium');
const repo = resolve(here, '..', '..');
const EXPECTED_ID = 'mmcdeiglkbfbicdjboocmhehodogilfl';
const hostExe =
  process.env.PRISM_HOST_EXE ??
  [join(repo, 'target', 'release', 'prism-native-host.exe'), join(repo, 'target', 'release', 'prism-native-host'), join(repo, 'target', 'debug', 'prism-native-host.exe'), join(repo, 'target', 'debug', 'prism-native-host')].find(existsSync);
const headed = process.env.PRISM_E2E_HEADED === '1';
// Optional: a specific Chromium/Chrome-for-Testing executable (branded Chrome/Edge can't side-load extensions).
const chromePath = process.env.PRISM_E2E_CHROME_PATH;
// Playwright's Chromium (a Chrome for Testing build) reads HKCU\Software\Chromium\NativeMessagingHosts.
const browsers = process.env.PRISM_E2E_BROWSERS ?? 'chromium';

if (!existsSync(join(extDir, 'manifest.json'))) throw new Error('build the extension first: npm run build');
if (!hostExe) throw new Error('build the host first: cargo build -p prism-native-host --release');

const results = [];
const step = async (name, fn) => {
  const t = Date.now();
  try {
    const info = await fn();
    results.push({ name, ok: true, ms: Date.now() - t, info });
    console.log(`  ✔ ${name}${info ? ` — ${info}` : ''}`);
  } catch (e) {
    results.push({ name, ok: false, ms: Date.now() - t, info: e.message });
    console.log(`  ✘ ${name}\n    ${e.stack ?? e}`);
  }
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
/** A popup screenshot at the size the browser opens it: its width, as tall as its content. */
async function popupShot(popup, path) {
  await popup.setViewportSize({ width: 368, height: 120 });
  const h = await popup.evaluate(() => Math.min(600, document.documentElement.scrollHeight));
  await popup.setViewportSize({ width: 368, height: h });
  await sleep(350); // buttons fade to a new colour scheme in .15s
  await popup.screenshot({ path });
}
async function until(fn, timeoutMs = 5000, what = 'condition') {
  const end = Date.now() + timeoutMs;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(50);
  }
}

// ---- registry backup/restore (Windows) -----------------------------------------
const REG_KEYS = { chromium: 'HKCU\\Software\\Chromium\\NativeMessagingHosts\\dev.prism.host', chrome: 'HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\dev.prism.host' };
function regRead(key) {
  try {
    const out = execFileSync('reg', ['query', key, '/ve'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    return /REG_SZ\s+(.*)/.exec(out)?.[1]?.trim() ?? null;
  } catch {
    return null;
  }
}
function regExists(key) {
  try {
    execFileSync('reg', ['query', key], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}
const parentOf = (key) => key.slice(0, key.lastIndexOf('\\'));
function regRestore(key, value) {
  if (value === null) {
    try {
      execFileSync('reg', ['delete', key, '/f'], { stdio: 'ignore' });
    } catch {
      /* absent */
    }
  } else execFileSync('reg', ['add', key, '/ve', '/d', value, '/f'], { stdio: 'ignore' });
}

// ---- setup ---------------------------------------------------------------------
mkdirSync(shots, { recursive: true });
const tmp = mkdtempSync(join(tmpdir(), 'prism-e2e-'));
const dataDir = join(tmp, 'data');
const profile = join(tmp, 'profile');
const nmDir = join(tmp, 'nm');
const dlDir = join(tmp, 'downloads');
const backups = {};
const parentExisted = {};
let context;
let mock;
let site;

console.log(`Prism e2e\n  extension: ${extDir}\n  host:      ${hostExe}\n  temp:      ${tmp}`);
try {
  mock = await startMockApp(dataDir);
  site = await startSite();

  if (process.platform === 'win32') {
    for (const b of browsers.split(',')) {
      backups[b] = regRead(REG_KEYS[b]);
      parentExisted[b] = regExists(parentOf(REG_KEYS[b]));
    }
  }
  const reg = execFileSync(hostExe, ['register', '--browsers', browsers, '--manifest-dir', nmDir, '--extension-id-chrome', EXPECTED_ID], {
    encoding: 'utf8',
    env: { ...process.env, PRISM_DATA_DIR: dataDir },
  });
  const regStatus = JSON.parse(reg);
  assert.ok(regStatus.every((s) => s.registered && s.pointsToThisHost), `registration failed: ${reg}`);
  console.log(`  registered host for: ${regStatus.map((s) => `${s.browser} (${s.location})`).join(', ')}`);

  const t0 = Date.now();
  context = await chromium.launchPersistentContext(profile, {
    ...(chromePath ? { executablePath: chromePath } : { channel: 'chromium' }),
    headless: !headed,
    acceptDownloads: true,
    downloadsPath: dlDir,
    args: [`--disable-extensions-except=${extDir}`, `--load-extension=${extDir}`],
    env: { ...process.env, PRISM_DATA_DIR: dataDir, PRISM_APP_PATH: join(tmp, 'no-app.exe'), PRISM_HOST_DEBUG: '1' },
    viewport: { width: 1280, height: 900 },
  });
  const sw = context.serviceWorkers()[0] ?? (await context.waitForEvent('serviceworker', { timeout: 10000 }));
  const extId = new URL(sw.url()).host;
  console.log(`  browser up in ${Date.now() - t0} ms, extension id ${extId}`);

  await step('extension has the stable ID from the manifest key', async () => {
    assert.equal(extId, EXPECTED_ID);
  });

  await step('service worker says hello to the app through the native host', async () => {
    const { msg } = await mock.waitFor((m) => m.type === 'hello', 10000);
    assert.equal(msg.protocol, 1);
    assert.equal(msg.noLaunch, true);
    assert.ok(msg.id && msg.version && msg.browser && msg.userAgent);
    // Loaded with --load-extension: the browser reports it as unpacked.
    assert.equal(msg.installType, 'development');
    await until(() => sw.evaluate(() => globalThis.__prism.getConnection().state === 'connected'), 5000, 'connected state');
    return `browser=${msg.browser}, installType=${msg.installType}`;
  });

  const page = await context.newPage();
  // Playwright routes downloads through CDP (Browser.setDownloadBehavior=allowAndName), which bypasses
  // the extension downloads hooks. Restore Chrome's normal download pipeline.
  const cdp = await context.newCDPSession(page);
  await cdp.send('Browser.setDownloadBehavior', { behavior: 'default' });
  await page.goto(`${site.origin}/`);
  const tabId = await sw.evaluate(async (origin) => (await chrome.tabs.query({ url: `${origin}/*` }))[0]?.id, site.origin);

  // Warm-up: the port is already open (hello), so measure a realistic click.
  await step('(1) clicking a .zip link hands it to the app and cancels the browser download', async () => {
    const since = Date.now();
    let browserDownload = null;
    page.once('download', (d) => (browserDownload = d));
    await page.evaluate(() => {
      window.__clickAt = 0;
      document.getElementById('zip').addEventListener('mousedown', () => (window.__clickAt = Date.now()), { once: true });
    });
    await page.click('#zip');
    const { msg, receivedAt } = await mock.waitFor((m) => m.type === 'download', 3000, { since });
    const clickAt = await page.evaluate(() => window.__clickAt);
    const latency = receivedAt - clickAt;
    assert.equal(msg.url, `${site.origin}/files/test.zip`);
    assert.equal(msg.referrer, `${site.origin}/`);
    assert.equal(msg.pageUrl, `${site.origin}/`);
    assert.equal(msg.filename, 'test.zip');
    assert.equal(msg.mime, 'application/zip');
    assert.equal(msg.fileSize, 2 * 1024 * 1024);
    assert.equal(msg.method, 'GET');
    assert.equal(msg.source, 'capture');
    assert.equal(msg.incognito, false);
    assert.match(msg.cookies, /(^|; )session=abc123(;|$)/);
    assert.ok(msg.userAgent.includes('Chrome'));
    assert.ok(latency < 1000, `latency ${latency} ms`);
    // The browser download must be cancelled and erased.
    await sleep(1200);
    const items = await sw.evaluate(async (u) => (await chrome.downloads.search({ url: u })).map((d) => ({ state: d.state, error: d.error })), msg.url);
    assert.ok(items.every((d) => d.state === 'interrupted'), `browser download still alive: ${JSON.stringify(items)}`);
    const files = existsSync(dlDir) ? readdirSync(dlDir) : [];
    assert.equal(files.length, 0, `files in download dir: ${files}`);
    const timing = await sw.evaluate(() => globalThis.__prism.lastCapture);
    console.log(`    click → app latency: ${latency} ms (extension decide ${timing.decidedMs?.toFixed(1)} ms, decide → delivered ${timing.deliveredMs?.toFixed(1)} ms); browser items after: ${JSON.stringify(items)}; playwright saw download event: ${!!browserDownload}`);
    return `${latency} ms click→app`;
  });

  await step('(1b) Alt+click (bypass key) lets the browser keep the download', async () => {
    const since = Date.now();
    await page.click('#sel-link', { modifiers: ['Alt'] });
    await sleep(1500);
    assert.ok(!mock.messages.some((m) => m.receivedAt >= since && m.msg.type === 'download'), 'download was captured despite bypass');
    const items = await sw.evaluate(async (o) => (await chrome.downloads.search({ url: `${o}/files/selected.7z` })).map((d) => d.state), site.origin);
    assert.ok(items.length >= 1 && items.every((s) => s !== 'interrupted'), `browser download missing: ${items}`);
    await sw.evaluate(async (o) => {
      for (const d of await chrome.downloads.search({ url: `${o}/files/selected.7z` })) {
        await chrome.downloads.cancel(d.id).catch(() => {});
        await chrome.downloads.erase({ id: d.id });
      }
    }, site.origin);
    return `browser download state: ${items.join(',')}`;
  });

  await step('(1c) a download another site starts gets no SameSite=Strict cookie; one the site starts keeps it', async () => {
    // GHSA-v77r-x9qx-wgpx: Prism must not add the Strict cookies the browser withheld from a cross-site request.
    const u = new URL(site.origin);
    await context.addCookies([{ name: 'strictsess', value: 's1', domain: u.hostname, path: '/', sameSite: 'Strict', httpOnly: true }]);
    const evil = await context.newPage();
    await evil.route('https://evil.example/**', (route) =>
      route.fulfill({ contentType: 'text/html', body: `<a id="x" href="${site.origin}/files/test.zip?from=evil">get</a> <a id="nr" rel="noreferrer" href="${site.origin}/files/test.zip?from=noref">get</a>` }),
    );
    await evil.goto('https://evil.example/');
    let since = Date.now();
    await evil.click('#x');
    const cross = (await mock.waitFor((m) => m.type === 'download' && m.url.includes('from=evil'), 4000, { since })).msg;
    assert.ok(!/(^|; )strictsess=/.test(cross.cookies), `Strict cookie added to a cross-site capture: ${cross.cookies}`);
    assert.match(cross.cookies, /(^|; )session=abc123(;|$)/, 'the Lax session cookie the browser sends must stay');
    await evil.goto('https://evil.example/');
    since = Date.now();
    await evil.click('#nr');
    const noref = (await mock.waitFor((m) => m.type === 'download' && m.url.includes('from=noref'), 4000, { since })).msg;
    assert.ok(!/(^|; )strictsess=/.test(noref.cookies), `Strict cookie added without a referrer: ${noref.cookies}`);
    await evil.close();
    // The site's own link: the browser sends the Strict cookie itself, and Prism keeps it.
    await page.goto(`${site.origin}/`);
    since = Date.now();
    await page.click('#zip');
    const own = (await mock.waitFor((m) => m.type === 'download', 4000, { since })).msg;
    assert.match(own.cookies, /(^|; )strictsess=s1(;|$)/, `same-site capture lost the Strict cookie: ${own.cookies}`);
    await context.clearCookies({ name: 'strictsess' });
    await sleep(1200);
    return `cross-site: ${cross.cookies} · no referrer: ${noref.cookies} · same site: ${own.cookies}`;
  });

  await step('(2) video button appears on hover and sends the sniffed stream', async () => {
    await page.locator('#vid').scrollIntoViewIfNeeded();
    // the <video> request must have been sniffed
    await until(() => sw.evaluate(async (id) => {
      const r = await chrome.storage.session.get(`media:${id}`);
      return (r[`media:${id}`] ?? []).some((m) => m.url.endsWith('/media/clip.mp4'));
    }, tabId), 5000, 'sniffed clip.mp4');
    const box = await page.locator('#vid').boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.move(box.x + box.width / 2 + 10, box.y + box.height / 2 + 5);
    const pill = page.locator('[data-prism-video-button] .pill');
    await pill.waitFor({ state: 'visible', timeout: 3000 });
    const pillBox = await pill.boundingBox();
    assert.ok(pillBox.x + pillBox.width <= box.x + box.width + 1, 'pill should align to the right edge of the video');
    const since = Date.now();
    await pill.click();
    const item = page.locator('[data-prism-video-button] .item').first();
    await item.waitFor({ state: 'visible', timeout: 3000 });
    const label = await item.locator('.l').textContent();
    await page.screenshot({ path: join(shots, 'video-button-menu.png'), clip: { x: box.x - 20, y: Math.max(0, box.y - 70), width: box.width + 40, height: box.height + 90 } });
    await item.click();
    const { msg } = await mock.waitFor((m) => m.type === 'video', 3000, { since });
    assert.equal(msg.pageUrl, `${site.origin}/`);
    assert.equal(msg.streams.length, 1);
    assert.ok(msg.streams[0].url.endsWith('/media/clip.mp4'));
    assert.equal(msg.streams[0].kind, 'direct');
    assert.equal(msg.streams[0].size, 300 * 1024);
    assert.match(msg.cookies, /session=abc123/);
    await page.locator('[data-prism-video-button] .pill.done').waitFor({ timeout: 2000 });
    return `menu item "${label}"`;
  });

  await step('(2s) a page script cannot open the video button or pick a format with synthetic clicks', async () => {
    await page.goto(`${site.origin}/`);
    await page.locator('#vid').scrollIntoViewIfNeeded();
    const box = await page.locator('#vid').boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.move(box.x + box.width / 2 + 10, box.y + box.height / 2 + 5);
    const pill = page.locator('[data-prism-video-button] .pill');
    await pill.waitFor({ state: 'visible', timeout: 3000 });
    let since = Date.now();
    // What a hostile page can do: reach into the open shadow root and click from script.
    const expanded = await page.evaluate(async () => {
      const root = document.querySelector('[data-prism-video-button]').shadowRoot;
      root.querySelector('.pill').click();
      await new Promise((r) => setTimeout(r, 900));
      return root.querySelector('.pill').getAttribute('aria-expanded');
    });
    assert.notEqual(expanded, 'true', 'a synthetic click opened the menu');
    // The user opens the menu; the page then clicks a format from script.
    await pill.click();
    const items = page.locator('[data-prism-video-button] .item');
    await items.first().waitFor({ state: 'visible', timeout: 4000 });
    since = Date.now();
    await page.evaluate(() => {
      for (const b of document.querySelector('[data-prism-video-button]').shadowRoot.querySelectorAll('.item')) b.click();
    });
    await sleep(1000);
    assert.ok(!mock.messages.some((m) => m.receivedAt >= since && (m.msg.type === 'video' || m.msg.type === 'probeVideo')), 'a synthetic click on a format reached the app');
    await page.keyboard.press('Escape');
    await page.mouse.move(5, 5);
    return 'synthetic clicks: menu stayed closed, a format click sent nothing';
  });

  await step('(2a) on a feed the button offers the hovered video, not the bigger autoplaying ad above it', async () => {
    const feed = await context.newPage();
    try {
      await feed.goto(`${site.origin}/feed.html`);
      const feedTab = await sw.evaluate(async (u) => (await chrome.tabs.query({ url: u }))[0]?.id, `${site.origin}/feed.html`);
      // both players' requests are sniffed (the ad is the largest stream in the tab)
      await until(() => sw.evaluate(async (id) => {
        const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
        return list.some((m) => m.url.endsWith('/media/ad.mp4')) && list.some((m) => m.url.endsWith('/media/post-640p.mp4'));
      }, feedTab), 5000, 'sniffed ad.mp4 and post-640p.mp4');
      await feed.locator('#post').scrollIntoViewIfNeeded();
      const box = await feed.locator('#post').boundingBox();
      await feed.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await feed.mouse.move(box.x + box.width / 2 + 10, box.y + box.height / 2 + 5);
      const pill = feed.locator('[data-prism-video-button] .pill');
      await pill.waitFor({ state: 'visible', timeout: 3000 });
      await pill.click();
      const items = feed.locator('[data-prism-video-button] .item');
      await items.first().waitFor({ state: 'visible', timeout: 3000 });
      const menu = await feed.locator('[data-prism-video-button] .menu > *').evaluateAll((els) => els.map((e) => `${e.className}: ${e.textContent.trim()}`));
      await feed.screenshot({ path: join(shots, 'video-button-feed.png'), clip: { x: box.x - 20, y: Math.max(0, box.y - 70), width: box.width + 40, height: box.height + 140 } });
      const groups = menu.filter((l) => l.startsWith('group:'));
      assert.equal(groups[0], 'group: This video', `menu: ${menu.join(' | ')}`);
      // This video: its qualities from data-sources, best first; the ad only under "Other streams".
      const own = menu.slice(menu.indexOf('group: This video') + 1, menu.indexOf('group: Other streams on this page'));
      assert.deepEqual(own.map((l) => /\d+p/.exec(l)?.[0]), ['720p', '640p', '360p'], `menu: ${menu.join(' | ')}`);
      assert.ok(menu.slice(menu.indexOf('group: Other streams on this page')).some((l) => l.includes('ad.mp4')), `menu: ${menu.join(' | ')}`);
      const since = Date.now();
      await items.first().click();
      const { msg } = await mock.waitFor((m) => m.type === 'video', 3000, { since });
      assert.equal(msg.pageUrl, `${site.origin}/feed.html`);
      assert.equal(msg.streams.length, 1);
      assert.equal(msg.streams[0].url, `${site.origin}/media/post-720p.mp4`);
      assert.equal(msg.streams[0].headers?.Referer, `${site.origin}/feed.html`);
      return `menu: ${menu.join(' | ')}`;
    } finally {
      await feed.close();
    }
  });

  await step('(2h) an HLS stream lists its qualities, a hung manifest does not hold the menu, the pick reaches the app', async () => {
    const u = new URL(site.origin);
    await context.addCookies([{ name: 'strictsess', value: 's1', domain: u.hostname, path: '/', sameSite: 'Strict', httpOnly: true }]);
    const hp = await context.newPage();
    try {
      // Load the player page, wait until both manifests are sniffed, hover the player, open the menu.
      const openMenu = async (pageUrl, manifest) => {
        await hp.goto(pageUrl);
        await until(() => sw.evaluate(async ([url, a]) => {
          const id = (await chrome.tabs.query({})).find((t) => t.url === url)?.id;
          const list = id === undefined ? [] : ((await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? []);
          return list.some((m) => m.url === a) && list.some((m) => m.url.includes('/hls/slow/'));
        }, [pageUrl, manifest]), 5000, `sniffed ${manifest}`);
        const box = await hp.locator('#hv').boundingBox();
        const since = Date.now();
        await hp.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
        await hp.mouse.move(box.x + box.width / 2 + 10, box.y + box.height / 2 + 5);
        const pill = hp.locator('[data-prism-video-button] .pill');
        await pill.waitFor({ state: 'visible', timeout: 3000 });
        const clicked = Date.now();
        await pill.click();
        await hp.locator('[data-prism-video-button] .item').first().waitFor({ state: 'visible', timeout: 8000 });
        const waited = Date.now() - clicked;
        const labels = await hp.locator('[data-prism-video-button] .item .l').allTextContents();
        return { since, waited, labels };
      };

      const master = `${site.origin}/hls/master.m3u8`;
      const own = await openMenu(`${site.origin}/hls.html`, master);
      assert.ok(own.waited < 4500, `the menu waited ${own.waited} ms for a hung manifest`);
      assert.deepEqual(own.labels.slice(0, 3), ['1080p', '720p', '360p'], `menu: ${own.labels.join(' | ')}`);
      assert.equal(own.labels.length, 4, `the hung manifest keeps one entry: ${own.labels.join(' | ')}`);
      const probe = (await mock.waitFor((m) => m.type === 'probeStream' && m.url === master, 3000, { since: own.since })).msg;
      assert.equal(probe.kind, 'hls');
      assert.match(probe.cookies, /(^|; )strictsess=s1(;|$)/, `the site's own manifest lost the Strict cookie: ${probe.cookies}`);
      await hp.screenshot({ path: join(shots, 'video-button-hls.png') });
      const since = Date.now();
      await hp.locator('[data-prism-video-button] .item', { hasText: '720p' }).click();
      const { msg } = await mock.waitFor((m) => m.type === 'video', 3000, { since });
      assert.equal(msg.streams.length, 1);
      assert.equal(msg.streams[0].url, master);
      assert.equal(msg.streams[0].kind, 'hls');
      assert.equal(msg.streams[0].variantIndex, 2, 'MOCK_VARIANTS lists 720p third');
      assert.equal(msg.streams[0].quality, '720p');
      await hp.keyboard.press('Escape');

      // Another site's player loads this site's manifest: reading its qualities sends no Strict cookie.
      const xManifest = `${site.origin}/hls/x/master.m3u8`;
      const other = `http://localhost:${u.port}/hls.html?src=${encodeURIComponent(xManifest)}`;
      const cross = await openMenu(other, xManifest);
      const xProbe = (await mock.waitFor((m) => m.type === 'probeStream' && m.url === xManifest, 3000, { since: cross.since })).msg;
      assert.ok(!/(^|; )strictsess=/.test(xProbe.cookies), `Strict cookie sent for another site's manifest: ${xProbe.cookies}`);
      return `menu in ${own.waited} ms: ${own.labels.join(' | ')} · picked 720p (index 2) · cross-site cookies: "${xProbe.cookies}"`;
    } finally {
      await hp.close();
      await context.clearCookies({ name: 'strictsess' });
    }
  });

  await step('(2b) on a "video site" the button lists app formats (probeVideo) and sends the chosen formatId', async () => {
    // Treat the test origin as a yt-dlp site (local override), then reload so the content script starts fresh.
    await sw.evaluate(async () => {
      const k = 'prism.state';
      const st = (await chrome.storage.local.get(k))[k];
      await chrome.storage.local.set({ [k]: { ...st, settingsSource: 'local', settings: { ...st.settings, videoSites: ['127.0.0.1'] } } });
    });
    await page.reload();
    await page.locator('#vid').scrollIntoViewIfNeeded();
    const box = await page.locator('#vid').boundingBox();
    await page.mouse.move(box.x + 100, box.y + 100);
    await page.mouse.move(box.x + 120, box.y + 110);
    const pill = page.locator('[data-prism-video-button] .pill');
    await pill.waitFor({ state: 'visible', timeout: 3000 });
    const since = Date.now();
    await pill.click();
    const { msg: probe } = await mock.waitFor((m) => m.type === 'probeVideo', 3000, { since });
    assert.equal(probe.pageUrl, `${site.origin}/`);
    const item = page.locator('[data-prism-video-button] .item', { hasText: '1080p' });
    await item.waitFor({ state: 'visible', timeout: 3000 });
    const labels = await page.locator('[data-prism-video-button] .item .l').allTextContents();
    await page.screenshot({ path: join(shots, 'video-button-formats.png'), clip: { x: box.x - 20, y: Math.max(0, box.y - 70), width: box.width + 40, height: box.height + 90 } });
    await item.click();
    const { msg } = await mock.waitFor((m) => m.type === 'video' && m.formatId, 3000, { since });
    assert.equal(msg.formatId, '137+140');
    assert.equal(msg.formatLabel, '1080p · MP4 · 145 MB');
    assert.deepEqual(msg.streams, []);
    assert.equal(msg.title, 'Mock video');
    assert.match(msg.cookies, /session=abc123/);
    // back to app-managed settings
    await sw.evaluate(() => globalThis.__prism.hello(true, true));
    return `menu: ${labels.join(' | ')}`;
  });

  // LinkedIn locks accounts whose session is used elsewhere (ACCOUNT_LOCK_SITES, 1.2.14): Prism never
  // reads its pages ahead (no probeVideo), the menu lists the hovered video's own sources and the
  // pick sends that file. Which post a card belongs to is covered by the linkedin* unit tests.
  const pickOnLinkedIn = async (p, since) => {
    const item = p.locator('[data-prism-video-button] .item').first();
    await item.waitFor({ state: 'visible', timeout: 3000 });
    await item.click();
    const { msg } = await mock.waitFor((m) => m.type === 'video', 3000, { since });
    assert.ok(!mock.messages.some((m) => m.receivedAt >= since && m.msg.type === 'probeVideo'), 'LinkedIn is never read ahead');
    return /\/media\/([\w-]+\.mp4)/.exec(JSON.stringify(msg))?.[1];
  };

  await step('(2c) on a video-site timeline the app reads the hovered post, not the timeline page', async () => {
    await sw.evaluate(async () => {
      const k = 'prism.state';
      const st = (await chrome.storage.local.get(k))[k];
      await chrome.storage.local.set({ [k]: { ...st, settingsSource: 'local', settings: { ...st.settings, videoSites: ['127.0.0.1', 'linkedin.com'] } } });
    });
    const tl = await context.newPage();
    try {
      await tl.goto(`${site.origin}/home`);
      await tl.locator('#t2').scrollIntoViewIfNeeded();
      const box = await tl.locator('#t2').boundingBox();
      await tl.mouse.move(box.x + 100, box.y + 100);
      await tl.mouse.move(box.x + 120, box.y + 110);
      const pill = tl.locator('[data-prism-video-button] .pill');
      await pill.waitFor({ state: 'visible', timeout: 3000 });
      const since = Date.now();
      await pill.click();
      const { msg: probe } = await mock.waitFor((m) => m.type === 'probeVideo', 3000, { since });
      assert.equal(probe.pageUrl, `${site.origin}/bob/status/222`);
      const item = tl.locator('[data-prism-video-button] .item', { hasText: '720p' });
      await item.waitFor({ state: 'visible', timeout: 3000 });
      await item.click();
      const { msg } = await mock.waitFor((m) => m.type === 'video' && m.formatId, 3000, { since });
      assert.equal(msg.pageUrl, `${site.origin}/bob/status/222`);
      assert.equal(msg.formatId, '22');
      // A grid tile that links to its post, and a LinkedIn feed post (data-urn, no own link),
      // served as www.linkedin.com: the post id is looked for on LinkedIn only.
      const probed = [];
      for (const [p, sel] of [[tl, '#t3'], [await context.newPage(), '#post']]) {
        if (sel === '#post') {
          await p.route('https://www.linkedin.com/**', async (route) => {
            const path = new URL(route.request().url()).pathname;
            await route.fulfill({ response: await route.fetch({ url: `${site.origin}${path === '/feed/' ? '/feed.html' : path}` }) });
          });
          await p.goto('https://www.linkedin.com/feed/');
        }
        await p.keyboard.press('Escape');
        await p.mouse.move(2, 2);
        await sleep(1000);
        await p.locator(sel).scrollIntoViewIfNeeded();
        const b = await p.locator(sel).boundingBox();
        await p.mouse.move(b.x + 100, b.y + 100);
        await p.mouse.move(b.x + 120, b.y + 110);
        const pl = p.locator('[data-prism-video-button] .pill');
        await pl.waitFor({ state: 'visible', timeout: 3000 });
        const t = Date.now();
        await pl.click();
        if (sel === '#post') {
          probed.push(await pickOnLinkedIn(p, t));
          await p.close();
          continue;
        }
        const { msg: pr } = await mock.waitFor((m) => m.type === 'probeVideo', 3000, { since: t });
        probed.push(pr.pageUrl.replace(site.origin, ''));
      }
      // The feed post offers its best quality first (its data-sources).
      assert.deepEqual(probed, ['/reel/R1abc', 'post-720p.mp4']);
      // LinkedIn's newer UI, served as www.linkedin.com/search/...: the id comes from the text
      // block in the video's own card, never from a neighbouring card; in a repost the original
      // post (closest to the video); without any text the page itself.
      const li = await context.newPage();
      await li.route('https://www.linkedin.com/**', async (route) => {
        const path = new URL(route.request().url()).pathname;
        await route.fulfill({ response: await route.fetch({ url: `${site.origin}${path.startsWith('/search/') ? '/cards.html' : path}` }) });
      });
      await li.goto('https://www.linkedin.com/search/results/content/?keywords=demo');
      const fromCards = [];
      for (const sel of ['#nv2', '#nv1', '#nv3']) {
        await li.keyboard.press('Escape');
        await li.mouse.move(2, 2);
        await sleep(1000);
        await li.locator(sel).scrollIntoViewIfNeeded();
        const b = await li.locator(sel).boundingBox();
        const t = Date.now();
        await li.mouse.move(b.x + 100, b.y + 100);
        await li.mouse.move(b.x + 120, b.y + 110);
        const pl = li.locator('[data-prism-video-button] .pill');
        await pl.waitFor({ state: 'visible', timeout: 3000 });
        await pl.click();
        fromCards.push(await pickOnLinkedIn(li, t));
      }
      await li.close();
      // Each card's own video, never a neighbour's.
      assert.deepEqual(fromCards, ['post-360p.mp4', 'clip.mp4', 'post-640p.mp4']);
      // While a slow post is being read, "Best quality" is offered at once and sends `best`.
      const slow = await context.newPage();
      await slow.goto(`${site.origin}/home`);
      await slow.locator('#t4').scrollIntoViewIfNeeded();
      const sb = await slow.locator('#t4').boundingBox();
      await slow.mouse.move(sb.x + 100, sb.y + 100);
      await slow.mouse.move(sb.x + 120, sb.y + 110);
      const sp = slow.locator('[data-prism-video-button] .pill');
      await sp.waitFor({ state: 'visible', timeout: 3000 });
      const t0 = Date.now();
      await sp.click();
      const bestItem = slow.locator('[data-prism-video-button] .item[data-id="best"]');
      await bestItem.waitFor({ state: 'visible', timeout: 1000 });
      const shownAfter = Date.now() - t0;
      const loading = await slow.locator('[data-prism-video-button] .loading').count();
      await bestItem.click();
      const { msg: bestMsg } = await mock.waitFor((m) => m.type === 'video' && m.formatId === 'best', 3000, { since: t0 });
      assert.equal(bestMsg.pageUrl, `${site.origin}/carol/status/333`);
      assert.equal(loading, 1, 'still loading the list when Best quality was offered');
      await slow.close();
      return `probed and sent ${msg.pageUrl.replace(site.origin, '')}; tile → ${probed[0]}; LinkedIn post → ${probed[1]}; LinkedIn cards → ${fromCards.join(', ')}; Best quality shown after ${shownAfter} ms (list still loading) → sent formatId "best"`;
    } finally {
      await tl.close();
      await sw.evaluate(() => globalThis.__prism.hello(true, true));
    }
  });

  await step('(2d) context menu "Download with Prism" on a blob: video opens the page menu (or the app)', async () => {
    const bp = await context.newPage();
    try {
      await bp.goto(`${site.origin}/blob.html`);
      const src = await until(() => bp.evaluate(() => document.getElementById('b').currentSrc), 5000, 'blob src');
      assert.match(src, /^blob:/);
      const box = await bp.locator('#b').boundingBox();
      await bp.mouse.move(box.x + 200, box.y + 150);
      await bp.mouse.click(box.x + 200, box.y + 150, { button: 'right' });
      await bp.keyboard.press('Escape'); // the browser's own context menu (headed runs)
      const click = (id) =>
        sw.evaluate(async ([origin, srcUrl, tabId]) => {
          const tab = (await chrome.tabs.query({ url: `${origin}/blob.html` }))[0];
          await globalThis.__prism.handleMenuClick({ menuItemId: 'prism-link', mediaType: 'video', srcUrl, frameId: 0, pageUrl: tab.url, editable: false }, tab);
          return tab.id;
        }, [site.origin, src, id]);
      await click();
      const items = bp.locator('[data-prism-video-button] .item');
      await items.first().waitFor({ state: 'visible', timeout: 3000 });
      const labels = await items.locator('.d').allTextContents();
      assert.ok(labels.includes('clip.mp4'), `menu: ${labels.join(' | ')}`);
      await bp.keyboard.press('Escape');
      // Without the in-page button the app gets the page to read.
      await sw.evaluate(async () => {
        const k = 'prism.state';
        const st = (await chrome.storage.local.get(k))[k];
        await chrome.storage.local.set({ [k]: { ...st, settingsSource: 'local', settings: { ...st.settings, showVideoButton: false } } });
      });
      await sleep(300);
      await bp.mouse.click(box.x + 200, box.y + 150, { button: 'right' });
      await bp.keyboard.press('Escape');
      const since = Date.now();
      await click();
      const { msg } = await mock.waitFor((m) => m.type === 'video', 3000, { since });
      assert.equal(msg.pageUrl, `${site.origin}/blob.html`);
      assert.deepEqual(msg.streams, []);
      return `in-page menu: ${labels.join(' | ')}; without the button → app video window for ${msg.pageUrl.replace(site.origin, '')}`;
    } finally {
      await bp.close();
      await sw.evaluate(() => globalThis.__prism.hello(true, true));
    }
  });

  await step('(3) batch collection ("all links" / "selection") via direct trigger', async () => {
    let since = Date.now();
    const count = await sw.evaluate((id) => globalThis.__prism.collectAndSend(id, 'links'), tabId);
    let { msg } = await mock.waitFor((m) => m.type === 'batch', 3000, { since });
    assert.equal(msg.kind, 'links');
    assert.equal(msg.pageUrl, `${site.origin}/`);
    assert.equal(msg.items.length, count);
    const zip = msg.items.find((i) => i.url === `${site.origin}/files/test.zip`);
    assert.ok(zip, 'zip link in batch');
    assert.equal(zip.referrer, `${site.origin}/`);
    assert.equal(zip.filename, 'test.zip');
    assert.match(zip.cookies, /session=abc123/);
    assert.ok(msg.items.some((i) => i.url === 'https://example.org/ext.rar'));
    const links = msg.items.length;
    // images
    since = Date.now();
    await sw.evaluate((id) => globalThis.__prism.collectAndSend(id, 'images'), tabId);
    ({ msg } = await mock.waitFor((m) => m.type === 'batch' && m.kind === 'images', 3000, { since }));
    assert.deepEqual(msg.items.map((i) => i.url).sort(), [`${site.origin}/img/a.png`, `${site.origin}/img/b.png`]);
    // selection links
    await page.evaluate(() => {
      const r = document.createRange();
      r.selectNodeContents(document.getElementById('sel'));
      getSelection().removeAllRanges();
      getSelection().addRange(r);
    });
    since = Date.now();
    await sw.evaluate((id) => globalThis.__prism.collectAndSend(id, 'selection', 0), tabId);
    ({ msg } = await mock.waitFor((m) => m.type === 'batch' && m.kind === 'selection', 3000, { since }));
    const urls = msg.items.map((i) => i.url).sort();
    assert.deepEqual(urls, [`${site.origin}/files/plain-text.iso`, `${site.origin}/files/selected.7z`]);
    return `${links} links, 2 images, 2 selection links`;
  });

  await step('(4) popup shows the connected state and the page media', async () => {
    const popup = await context.newPage();
    await popup.goto(`chrome-extension://${extId}/popup.html?tabId=${tabId}`);
    await popup.locator('#conn[data-state="connected"]').waitFor({ timeout: 4000 });
    const chipText = await popup.locator('#conn').textContent();
    assert.match(chipText, /Connected/);
    await popup.locator('.media .name', { hasText: 'clip.mp4' }).waitFor({ timeout: 2000 });
    // popup "All videos" button → batch
    const since = Date.now();
    await popup.click('[data-act="collect"][data-mode="videos"]');
    const { msg } = await mock.waitFor((m) => m.type === 'batch' && m.kind === 'videos', 3000, { since });
    assert.ok(msg.items.some((i) => i.url.endsWith('/media/clip.mp4')));
    await popupShot(popup, join(shots, 'popup-connected.png'));
    await popup.emulateMedia({ colorScheme: 'dark' });
    await popupShot(popup, join(shots, 'popup-connected-dark.png'));
    await popup.emulateMedia({ colorScheme: 'light' });
    await popup.close();
    return chipText.trim();
  });

  await step('(4b) popup: one row per stream with its qualities, follows a single-page app, Clear', async () => {
    const spa = await context.newPage();
    const popup = await context.newPage();
    try {
      await spa.goto(`${site.origin}/spa.html`);
      const spaTab = await sw.evaluate(async (origin) => (await chrome.tabs.query({ url: `${origin}/spa*` }))[0]?.id, site.origin);
      const sniffed = () => sw.evaluate(async (id) => (await globalThis.__prism.getTabMedia(id)).map((m) => m.url), spaTab);
      await until(async () => (await sniffed()).length >= 3, 5000, 'three sniffed videos');
      await popup.goto(`chrome-extension://${extId}/popup.html?tabId=${spaTab}`);
      await popup.locator('.media').first().waitFor({ timeout: 4000 });
      assert.equal(await popup.locator('.media').count(), 2, 'the two qualities share a row');
      assert.equal(await popup.locator('#media-count').textContent(), '2');
      const picker = popup.locator('.media select.variant');
      assert.deepEqual((await picker.locator('option').allTextContents()).map((s) => s.split(' · ')[0]), ['720p', '360p']);
      await picker.selectOption({ index: 1 });
      const row = popup.locator('.media', { has: popup.locator('select.variant') });
      assert.match(await row.locator('.name').textContent(), /post-360p/);
      let since = Date.now();
      await row.locator('[data-act="media"]').click();
      const { msg } = await mock.waitFor((m) => JSON.stringify(m).includes('post-360p.mp4'), 3000, { since });
      // After the "Sent to Prism" note has gone.
      await popup.locator('.toast.show').waitFor({ state: 'detached', timeout: 4000 }).catch(() => {});
      await until(async () => !(await popup.locator('.toast.show').count()), 4000, 'the toast to go');
      await popupShot(popup, join(shots, 'popup-streams.png'));
      await popup.emulateMedia({ colorScheme: 'dark' });
      await popupShot(popup, join(shots, 'popup-streams-dark.png'));
      await popup.emulateMedia({ colorScheme: 'light' });
      // A #fragment isn't another view; pushState to another address is: the open popup empties itself.
      await spa.evaluate(() => (location.hash = 'comments'));
      await sleep(400);
      assert.equal((await sniffed()).length >= 3, true, 'a #fragment change keeps the list');
      await spa.evaluate(() => history.pushState({}, '', '/spa/other'));
      await popup.locator('.empty').waitFor({ timeout: 3000 });
      await spa.evaluate(() => window.play('/media/ad.mp4?spa=2'));
      await popup.locator('.media .name', { hasText: 'ad.mp4' }).waitFor({ timeout: 4000 });
      // Clear empties the list and the toolbar badge.
      await popup.click('[data-act="clear"]');
      await popup.locator('.empty').waitFor({ timeout: 2000 });
      assert.equal((await sniffed()).length, 0);
      const badge = await sw.evaluate((id) => chrome.action.getBadgeText({ tabId: id }), spaTab);
      assert.equal(badge, '');
      return `2 rows (720p/360p picker), sent ${msg.type} for post-360p, followed pushState, Clear`;
    } finally {
      await popup.close();
      await spa.close();
    }
  });

  await step('(4c) popup shows live download progress, follows polls, hides when empty', async () => {
    // Pause the finished-download watcher so only the popup's own polling is counted.
    await sw.evaluate(async () => chrome.storage.local.set({ 'prism.finishedToast': false }));
    await sleep(2300);
    const queued = progressItem({ id: 'p2', fileName: 'VSCodeUserSetup-x64-1.112.0.exe', status: 'queued', percent: 0, downloaded: 0, size: 112 * 1024 * 1024, speed: null, etaSeconds: null, queue: 'Main queue' });
    const completed = progressItem({ id: 'p3', fileName: 'photos-2026-summer.zip', status: 'completed', percent: 100, downloaded: 3_328_599_884, size: 3_328_599_884, speed: null, etaSeconds: null, finishedAt: Date.now() });
    mock.setStatusItems([progressItem(), queued, completed]);
    const popup = await context.newPage();
    try {
      await popup.emulateMedia({ colorScheme: 'light' });
      await popup.goto(`chrome-extension://${extId}/popup.html?tabId=${tabId}`);
      await popup.locator('#downloads .dl').first().waitFor({ timeout: 4000 });
      const rows = popup.locator('#downloads .dl');
      assert.equal(await rows.count(), 3);
      assert.equal(await rows.nth(0).locator('.name').textContent(), 'ubuntu-24.04.1-desktop-amd64.iso');
      assert.equal(await rows.nth(0).locator('.pct').textContent(), '43.6%');
      assert.equal(await rows.nth(0).locator('.meta .left').textContent(), '2.4 MB/s · 12m 31s left');
      assert.equal(await rows.nth(0).locator('.meta .sz').textContent(), '1.36 / 3.12 GB');
      assert.equal(await popup.locator('#downloads .rate').textContent(), '2.4 MB/s');
      assert.equal(await rows.nth(1).locator('.state').textContent(), 'Queued');
      assert.equal(await rows.nth(1).locator('.meta .left').textContent(), 'Waiting in Main queue');
      assert.equal(await rows.nth(2).locator('.state').textContent(), 'Completed');
      await popupShot(popup, join(shots, 'popup-progress.png'));
      await popup.emulateMedia({ colorScheme: 'dark' });
      await popupShot(popup, join(shots, 'popup-progress-dark.png'));
      // The next 1 s poll follows the app.
      mock.setStatusItems([progressItem({ percent: 60.5, downloaded: 2_026_795_067, etaSeconds: 438 }), queued, completed]);
      await until(async () => (await popup.locator('#downloads .dl').nth(0).locator('.pct').textContent()) === '60.5%', 4000, 'progress poll update');
      // Connecting/loading (percent null): the bar stays empty until real progress arrives.
      mock.setStatusItems([progressItem({ id: 'p4', fileName: 'loading-file.zip', status: 'connecting', percent: null, downloaded: 0, size: null, speed: 0, etaSeconds: null })]);
      await until(async () => (await popup.locator('#downloads .dl').count()) === 1 && (await popup.locator('#downloads .dl .state').first().textContent()) === 'Connecting…', 4000, 'connecting row');
      assert.equal(await popup.locator('#downloads .dl .bar i').evaluate((el) => el.style.width), '0%');
      await popupShot(popup, join(shots, 'popup-connecting-dark.png'));
      // Malformed rows and a newer app status render safely; empty titles get a fallback.
      mock.setStatusItems([
        null,
        'junk',
        { id: 'p5', fileName: 'unknown-state.zip', status: 'verifying', percent: null, downloaded: 0, size: null, speed: null, etaSeconds: null },
        { id: 'p6', fileName: '', status: 'downloading', percent: 25, downloaded: 1, size: 4, speed: null, etaSeconds: null },
      ]);
      await until(async () => (await popup.locator('#downloads .dl').count()) === 2, 4000, 'malformed items rendered');
      assert.equal(await popup.locator('#downloads .dl').nth(0).locator('.state').textContent(), 'verifying');
      assert.equal(await popup.locator('#downloads .dl').nth(1).locator('.name').textContent(), 'Download');
      // Hidden popups stop polling; becoming visible again refreshes at once.
      await popup.evaluate(() => {
        Object.defineProperty(document, 'hidden', { configurable: true, get: () => true });
        document.dispatchEvent(new Event('visibilitychange'));
      });
      await sleep(50); // let any status request already in flight land before the baseline
      const whileHidden = mock.messages.filter((m) => m.msg.type === 'status').length;
      mock.setStatusItems([progressItem({ id: 'p7', fileName: 'visible-again.zip', status: 'downloading', percent: 77.7, downloaded: 777, size: 1000, speed: 0, etaSeconds: null })]);
      await sleep(1300);
      assert.equal(mock.messages.filter((m) => m.msg.type === 'status').length, whileHidden, 'no polling while hidden');
      await popup.evaluate(() => {
        Object.defineProperty(document, 'hidden', { configurable: true, get: () => false });
        document.dispatchEvent(new Event('visibilitychange'));
      });
      await until(async () => (await popup.locator('#downloads .dl .name').first().textContent()) === 'visible-again.zip', 3000, 'visible resumes progress polling');
      // Empty → hidden and polling stops.
      mock.setStatusItems([]);
      await until(async () => (await popup.locator('#downloads').count()) === 0, 4000, 'progress section hidden');
      const before = mock.messages.filter((m) => m.msg.type === 'status').length;
      await sleep(1400);
      assert.equal(mock.messages.filter((m) => m.msg.type === 'status').length, before, 'polling stopped with an empty list');
      return 'active 43.6% → 60.5%, queued + completed rows, connecting bar at 0, hidden and polling stopped when empty';
    } finally {
      await popup.close();
      mock.setStatusItems([]);
      await sw.evaluate(async () => chrome.storage.local.remove('prism.finishedToast'));
    }
  });

  await step('(4d) finished-download toast, Options toggle, off means no watch', async () => {
    await sw.evaluate(async () => chrome.storage.local.remove('prism.finishedToast'));
    if (!page.url().startsWith(`${site.origin}/`)) await page.goto(`${site.origin}/`);
    const options = await context.newPage();
    try {
      await options.emulateMedia({ colorScheme: 'dark' });
      await options.goto(`chrome-extension://${extId}/options.html`);
      await options.locator('#finishedToast').waitFor({ state: 'attached' });
      assert.equal(await options.locator('#finishedToast').isChecked(), true, 'toast on by default');
      await options.screenshot({ path: join(shots, 'options-toast.png'), fullPage: true });

      // A real handoff starts the background watch. Ongoing keeps it alive, completed toasts.
      // Headless background tabs pause CSS transitions, so the toast test uses reduced motion
      // (the same rule real users with prefers-reduced-motion get: no transition).
      await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
      await page.bringToFront();
      mock.setStatusItems([]);
      let since = Date.now();
      await page.click('#zip');
      await mock.waitFor((m) => m.type === 'download', 3000, { since });
      mock.setStatusItems([progressItem({ id: 'toast1', status: 'downloading', percent: 50 })]);
      const savedWatch = await until(
        () => sw.evaluate(async () => (await chrome.storage.session.get('prism.finishWatch'))['prism.finishWatch']),
        3000,
        'watch state saved in session storage',
      );
      assert.equal(typeof savedWatch.since, 'number');
      assert.equal(savedWatch.target.tabId, tabId);
      assert.equal(savedWatch.target.incognito, false);
      await sleep(2100);
      mock.setStatusItems([progressItem({ id: 'toast1', status: 'completed', percent: 100, speed: null, etaSeconds: null, finishedAt: Date.now() })]);
      const toast = page.locator('[data-prism-toast] .toast');
      await toast.waitFor({ state: 'visible', timeout: 6000 });
      await sleep(150);
      assert.equal(await page.locator('[data-prism-toast] .title').textContent(), 'Download complete');
      assert.equal(await page.locator('[data-prism-toast] .name').textContent(), 'ubuntu-24.04.1-desktop-amd64.iso');
      assert.equal(await page.locator('[data-prism-toast] .sz').textContent(), '3.1 GB');
      await page.screenshot({ path: join(shots, 'toast-dark.png') });
      // Auto-hides after 6 s.
      await until(async () => (await page.locator('[data-prism-toast]').count()) === 0, 8000, 'toast auto-hide');

      // A second completion shows again (light theme); the body click is the action delegate.
      await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
      await page.bringToFront();
      mock.setStatusItems([progressItem({ id: 'toast2', fileName: 'dataset-samples.tar.zst', status: 'completed', percent: 100, downloaded: 1_500_000_000, size: 1_500_000_000, speed: null, etaSeconds: null, finishedAt: Date.now() })]);
      await toast.waitFor({ state: 'visible', timeout: 6000 });
      await sleep(150);
      await page.screenshot({ path: join(shots, 'toast-light.png') });
      since = Date.now();
      await page.locator('[data-prism-toast] .body').click();
      await mock.waitFor((m) => m.type === 'open', 3000, { since });
      await until(async () => (await page.locator('[data-prism-toast]').count()) === 0, 2000, 'toast closed by its action');
      await options.bringToFront();

      // One poll with a completion and a failure: the completion shows first, the failed toast
      // (with the error and no bar, dark) follows when the first toast is closed.
      await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
      await page.bringToFront();
      const now = Date.now();
      mock.setStatusItems([
        progressItem({ id: 'toastOk', fileName: 'manual-guide.pdf', status: 'completed', percent: 100, downloaded: 2_400_000, size: 2_400_000, speed: null, etaSeconds: null, finishedAt: now }),
        progressItem({
          id: 'toastFail',
          fileName: 'missing-driver.msi',
          status: 'failed',
          percent: 37,
          speed: null,
          etaSeconds: null,
          error: 'The server returned 404 Not Found',
          finishedAt: now,
        }),
      ]);
      await toast.waitFor({ state: 'visible', timeout: 6000 });
      await sleep(150);
      assert.equal(await page.locator('[data-prism-toast] .title').textContent(), 'Download complete', 'completion first');
      assert.equal(await page.locator('[data-prism-toast] .name').textContent(), 'manual-guide.pdf');
      await page.locator('[data-prism-toast] .x').click();
      const failedToast = page.locator('[data-prism-toast] .toast.failed');
      await failedToast.waitFor({ state: 'visible', timeout: 4000 });
      await sleep(150);
      assert.equal(await page.locator('[data-prism-toast] .title').textContent(), 'Download failed');
      assert.equal(await page.locator('[data-prism-toast] .name').textContent(), 'missing-driver.msi');
      assert.equal(await page.locator('[data-prism-toast] .left').textContent(), 'The server returned 404 Not Found');
      assert.equal(await page.locator('[data-prism-toast] .bar').isVisible(), false, 'no progress bar on a failed toast');
      await page.screenshot({ path: join(shots, 'toast-failed-dark.png') });
      await page.locator('[data-prism-toast] .x').click();
      await until(async () => (await page.locator('[data-prism-toast]').count()) === 0, 2000, 'failed toast closed by the close button');
      mock.setStatusItems([]);

      // Keyboard activation of the actionable toast body opens Prism too.
      const sinceKey = Date.now();
      mock.setStatusItems([
        progressItem({ id: 'toastKey', fileName: 'keyboard.zip', status: 'completed', percent: 100, downloaded: 1024, size: 1024, speed: null, etaSeconds: null, finishedAt: Date.now() }),
      ]);
      await toast.waitFor({ state: 'visible', timeout: 6000 });
      await page.locator('[data-prism-toast] .body').focus();
      await page.keyboard.press('Enter');
      await mock.waitFor((m) => m.type === 'open', 3000, { since: sinceKey });
      await until(async () => (await page.locator('[data-prism-toast]').count()) === 0, 2000, 'toast closed by keyboard action');
      mock.setStatusItems([]);
      await options.bringToFront();

      // Turn the setting off: no toast and no status watch on the next handoff.
      const swOff = options.locator('label.switch', { has: options.locator('#finishedToast') });
      await swOff.click();
      await until(async () => (await sw.evaluate(async () => (await chrome.storage.local.get('prism.finishedToast'))['prism.finishedToast'])) === false, 2000, 'toast setting off');
      await until(
        () => sw.evaluate(async () => (await chrome.storage.session.get('prism.finishWatch'))['prism.finishWatch'] === undefined),
        4000,
        'watch state cleared when the setting is off',
      );
      mock.setStatusItems([]);
      since = Date.now();
      await page.click('#zip');
      await mock.waitFor((m) => m.type === 'download', 3000, { since });
      const statuses = mock.messages.filter((m) => m.msg.type === 'status' && m.receivedAt >= since).length;
      mock.setStatusItems([progressItem({ id: 'toast3', status: 'completed', percent: 100, speed: null, etaSeconds: null, finishedAt: Date.now() })]);
      await sleep(2600);
      assert.equal(await page.locator('[data-prism-toast]').count(), 0, 'no toast while off');
      assert.equal(mock.messages.filter((m) => m.msg.type === 'status' && m.receivedAt >= since).length, statuses, 'no status watch while off');
      await swOff.click();
      await until(async () => (await sw.evaluate(async () => (await chrome.storage.local.get('prism.finishedToast'))['prism.finishedToast'])) === true, 2000, 'toast setting on');
      return 'default on, toast shown dark/light, failed toast with error, auto-hide 6 s, action opens Prism, off → no toast/watch';
    } finally {
      await options.close();
      mock.setStatusItems([]);
      await sw.evaluate(async () => chrome.storage.local.remove('prism.finishedToast'));
    }
  });

  await step('(4e) old app (status without items): no progress section, no polling', async () => {
    mock.setStatusItems(undefined);
    const popup = await context.newPage();
    try {
      await popup.goto(`chrome-extension://${extId}/popup.html?tabId=${tabId}`);
      await popup.locator('#conn[data-state="connected"]').waitFor({ timeout: 4000 });
      await sleep(1200);
      assert.equal(await popup.locator('#downloads').count(), 0);
      const before = mock.messages.filter((m) => m.msg.type === 'status').length;
      await sleep(1400);
      assert.equal(mock.messages.filter((m) => m.msg.type === 'status').length, before, 'no progress polling for an old app');
      return 'no Downloads section, polling stopped';
    } finally {
      await popup.close();
      mock.setStatusItems([]);
    }
  });

  await step('(5) app down → capture fails open (browser keeps the download) and popup shows the fix hint', async () => {
    await mock.close();
    // (1c) already captured test.zip: forget that result so the wait below sees this click's.
    await sw.evaluate(() => {
      globalThis.__prism.lastCapture.url = undefined;
      globalThis.__prism.lastCapture.result = undefined;
    });
    const since = Date.now();
    await page.click('#zip');
    const zipUrl = `${site.origin}/files/test.zip`;
    // The host tries to launch the (missing) app, gives up, and the extension releases the download.
    const lc = await until(
      () => sw.evaluate((u) => {
        const c = globalThis.__prism.lastCapture;
        return c.url === u && c.result && c.result !== 'pending' ? { ...c } : null;
      }, zipUrl),
      8000,
      'fail-open decision',
    );
    assert.match(lc.result, /fail-open: app_unreachable/);
    await sleep(800);
    const items = await sw.evaluate(async (u) => (await chrome.downloads.search({ url: u })).map((x) => x.state), zipUrl);
    assert.ok(items.length === 1 && items[0] !== 'interrupted', `browser should keep downloading: ${items}`);
    const badge = await sw.evaluate(() => chrome.action.getBadgeText({}));
    assert.equal(badge, '!');
    const popup = await context.newPage();
    await popup.goto(`chrome-extension://${extId}/popup.html?tabId=${tabId}`);
    await popup.locator('#conn[data-state="app_down"]').waitFor({ timeout: 4000 });
    await popup.locator('#fix').waitFor();
    await popupShot(popup, join(shots, 'popup-disconnected.png'));
    await popup.close();
    return `${lc.result} after ${Math.round(lc.deliveredMs)} ms; browser download ${items.join(',')}; badge "${badge}"`;
  });

} finally {
  await context?.close().catch(() => {});
  await mock?.close().catch(() => {});
  await site?.close().catch(() => {});
  try {
    execFileSync(hostExe, ['unregister', '--browsers', browsers, '--manifest-dir', nmDir], { stdio: 'ignore', env: { ...process.env, PRISM_DATA_DIR: dataDir } });
  } catch {
    /* ignore */
  }
  for (const [b, v] of Object.entries(backups)) regRestore(REG_KEYS[b], v);
  // Remove the NativeMessagingHosts key we created if it is empty again.
  for (const [b, existed] of Object.entries(parentExisted)) {
    const parent = parentOf(REG_KEYS[b]);
    if (!existed && regExists(parent)) {
      const out = execFileSync('reg', ['query', parent], { encoding: 'utf8' });
      if (!out.toLowerCase().includes(`${parent.toLowerCase().replace('hkcu', 'hkey_current_user')}\\`)) regRestore(parent, null);
    }
  }
  const log = join(dataDir, 'logs', 'native-host.log');
  if (existsSync(log)) {
    const lines = readFileSync(log, 'utf8').trim().split('\n');
    console.log(`  host log (${lines.length} lines, last 5):\n    ${lines.slice(-5).join('\n    ')}`);
  }
  rmSync(tmp, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}

const failed = results.filter((r) => !r.ok);
console.log(`\n${results.length - failed.length}/${results.length} e2e checks passed (${headed ? 'headed' : 'headless'} Chromium).`);
process.exit(failed.length ? 1 : 0);
