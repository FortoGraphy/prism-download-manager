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
import { startMockApp } from './mock-app.mjs';
import { startSite, offsiteResponse, hitCount, lastHeaders } from './site.mjs';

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
        const { msg: pr } = await mock.waitFor((m) => m.type === 'probeVideo', 3000, { since: t });
        probed.push(pr.pageUrl.replace(site.origin, '').replace('https://www.linkedin.com', ''));
        if (sel === '#post') await p.close();
      }
      assert.deepEqual(probed, ['/reel/R1abc', '/feed/update/urn:li:activity:7000000000000000002']);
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
        const { msg: pr } = await mock.waitFor((m) => m.type === 'probeVideo', 3000, { since: t });
        fromCards.push(pr.pageUrl.replace('https://www.linkedin.com', ''));
      }
      await li.close();
      assert.deepEqual(fromCards, ['/feed/update/urn:li:share:7500000000000000033', '/feed/update/urn:li:ugcPost:7500000000000000011', '/search/results/content/?keywords=demo']);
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
    await popup.setViewportSize({ width: 368, height: 600 });
    await popup.screenshot({ path: join(shots, 'popup-connected.png'), fullPage: true });
    await popup.emulateMedia({ colorScheme: 'dark' });
    await popup.screenshot({ path: join(shots, 'popup-connected-dark.png'), fullPage: true });
    await popup.emulateMedia({ colorScheme: 'light' });
    await popup.close();
    return chipText.trim();
  });

  const PREVIEW_PAGE = '/previews.html';
  // Both fixtures share everything but one response header, so "seek follows Range support" is a header test.
  const RANGED_AUDIO = '/audio/track.wav';
  const PLAIN_AUDIO = '/audio/norange.wav';
  const openPopupOn = async (forTab) => {
    const p = await context.newPage();
    await p.goto(`chrome-extension://${extId}/popup.html?tabId=${forTab}`);
    await p.setViewportSize({ width: 368, height: 600 });
    await p.locator('#conn[data-state="connected"]').waitFor({ timeout: 4000 });
    return p;
  };
  const tabIdFor = (url) => sw.evaluate(async (u) => (await chrome.tabs.query({ url: u }))[0]?.id, url);

  await step('(4i) image tiles surface under the list, sub-80px art is culled after decode, one tile click sends exactly that image', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}${PREVIEW_PAGE}`);
      const pvTab = await tabIdFor(`${site.origin}${PREVIEW_PAGE}`);
      popup = await openPopupOn(pvTab);
      const plates = ['p1', 'p2', 'p3', 'p4', 'p5'].map((n) => `${site.origin}/img/${n}.png`);
      const avatar = `${site.origin}/img/avatar.png`;
      const dead = `${site.origin}/img/gone.png`;
      // The scan runs once when the popup opens (`scanPreviews`): normalised, deduped, DOM order, cap 60.
      await popup.locator('.imgs .tile[data-url]').first().waitFor({ timeout: 8000 });
      const seen = await popup.$$eval('.imgs .tile[data-url]', (els) => els.map((e) => e.dataset.url));
      assert.deepEqual(seen, [...plates, avatar, dead], `tiles are the fixture set in page order: ${seen}`);
      // Tiles load lazily through an IntersectionObserver queue; scroll the grid so every one settles.
      await popup.$eval('.imgs .grid', (el) => {
        el.scrollTop = el.scrollHeight;
      });
      const settled = await until(
        () =>
          popup.evaluate(() => {
            const st = [...document.querySelectorAll('.imgs .tile img')].map((i) => i.dataset.state ?? 'pending');
            if (st.some((s) => s === 'pending' || s === 'na')) return null;
            const n = (want) => st.filter((s) => s === want).length;
            return { ready: n('ready'), tiny: n('tiny'), failed: n('failed'), tiles: st.length, count: document.querySelector('[data-tile-count]')?.textContent };
          }),
        10000,
        'every tile to settle on its decoded size',
      );
      // A sub-80px avatar is removed outright after decode - not hidden, not clickable, and the heading count follows.
      assert.deepEqual({ ready: settled.ready, tiny: settled.tiny, failed: settled.failed }, { ready: 5, tiny: 0, failed: 0 }, JSON.stringify(settled));
      assert.equal(settled.tiles, 5, 'the culled tile leaves the grid');
      assert.equal(settled.count, '5', 'the heading count subtracts the culled tile');
      assert.equal(await popup.locator(`.imgs .tile[data-url="${avatar}"]`).count(), 0, 'the 40px avatar is gone, so it cannot be hovered or clicked');
      assert.equal(await popup.locator(`.imgs .tile[data-url="${dead}"]`).count(), 0, 'an unreachable address leaves no hole in the grid');
      const fetchedBefore = { avatar: hitCount('/img/avatar.png'), dead: hitCount('/img/gone.png') };
      // A tile click is one `batch` item, same wire shape as "All images", carrying only the clicked URL.
      const target = `${site.origin}/img/p3.png`;
      const since = Date.now();
      await popup.click(`.imgs .tile[data-url="${target}"]`);
      const { msg } = await mock.waitFor((m) => m.type === 'batch' && m.kind === 'images', 3000, { since });
      assert.equal(msg.pageUrl, `${site.origin}${PREVIEW_PAGE}`);
      assert.deepEqual(msg.items.map((i) => i.url), [target]);
      assert.equal(msg.items[0].kind, 'image');
      assert.equal(msg.items[0].referrer, `${site.origin}${PREVIEW_PAGE}`);
      assert.equal(msg.items[0].filename, 'p3.png');
      assert.equal(msg.items[0].text, 'Plate three');
      await popup.locator('.toast.show', { hasText: 'Sent to Prism' }).waitFor({ timeout: 2000 });
      // "Each asset is tried once", proven against request counts: the action above re-rendered the band from
      // scratch, and neither the culled avatar nor the dead address may be fetched by that render.
      await popup.waitForTimeout(900);
      assert.equal(hitCount('/img/avatar.png'), fetchedBefore.avatar, 'a culled tile is never re-fetched on refresh');
      assert.equal(hitCount('/img/gone.png'), fetchedBefore.dead, 'a dead tile is never re-fetched on refresh');
      // Zero-cookie promise measured on real request headers, plus what the browser really advertises as Referer
      // for these requests (recorded verbatim into the log line, so the privacy copy can be checked against fact).
      const previewReq = lastHeaders('/img/p3.png') ?? {};
      assert.ok(!previewReq.cookie, 'image previews carry no cookie');
      const refs = JSON.stringify({
        '/img/p3.png': previewReq.referer ?? null,
        '/img/avatar.png': lastHeaders('/img/avatar.png')?.referer ?? null,
      });
      const bandAfter = await popup.evaluate(() => ({
        count: Number(document.querySelector('[data-tile-count]')?.textContent ?? -1),
        tiles: document.querySelectorAll('.imgs .tile').length,
      }));
      assert.deepEqual(bandAfter, { count: 5, tiles: 5 }, 'the replaced markup keeps the same grid and the same count');
      return `${seen.length} tiles (${settled.ready} kept, ${settled.tiny} culled, ${settled.failed} dead); "${target.slice(-9)}" sent as 1 batch item; failures fetched exactly once; referers ${refs}`;
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
    }
  });

  await step('(4r) manifest rows show their declared poster with no playable affordance, progressive strips answer hover and click, audio seek follows observed ranges', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}${PREVIEW_PAGE}`);
      const pvTab = await tabIdFor(`${site.origin}${PREVIEW_PAGE}`);
      // Rows come from sniffing: wait for all four streams before scanning this tab.
      await until(
        () =>
          sw.evaluate(async (id) => {
            const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
            return ['clip.mp4', 'master.m3u8', 'track.wav', 'norange.wav'].every((f) => list.some((m) => m.url.endsWith(`/${f}`))) ? list : null;
          }, pvTab),
        8000,
        'sniffed clip.mp4, master.m3u8 and both audio fixtures',
      );
      popup = await openPopupOn(pvTab);
      const clipCell = popup.locator('.pv-cell[data-kind="video"][data-src$="/media/clip.mp4"]');
      await clipCell.waitFor({ state: 'attached', timeout: 5000 });
      // Posters load lazily like tiles: bring each cell into the list's viewport (no pointer move, so no hover preview starts).
      await clipCell.scrollIntoViewIfNeeded();
      // The strip IS the control: the click act lives on the cell, because hovering already starts the
      // silent loop and a separate play button only cost space over the poster.
      assert.equal(await clipCell.getAttribute('data-act'), 'play', 'progressive cells carry their click act on the strip');
      assert.equal(await clipCell.locator('button').count(), 0, 'no play button sits on top of the poster');
      assert.equal(await clipCell.locator('.pv-glyph[data-fallback]').count(), 0, 'the declared poster must not fall back to a glyph');
      // og:image + `<video poster>` name this file: metadata only, never demuxed.
      await clipCell.locator('img.pv-img[src$="/media/poster-clip.png"][data-state="ready"]').waitFor({ timeout: 8000 });
      const hlsCell = popup.locator('.pv-cell[data-kind="hls"]');
      await hlsCell.waitFor({ state: 'attached', timeout: 5000 });
      await hlsCell.scrollIntoViewIfNeeded();
      assert.equal(await hlsCell.getAttribute('data-act'), null, 'a manifest row is never playable - its strip carries no click act');
      assert.equal((await hlsCell.locator('.pv-tag').textContent())?.trim(), 'Stream manifest · Download in Prism');
      // The manifest's only declared poster is page metadata pointing at a route that answers 404. Inside a
      // media cell a failure is the row's kind glyph - not an empty box, no hidden img, and no subtraction
      // from the "Images on this page" heading (a poster is not a tile).
      await hlsCell.locator('.pv-glyph[data-fallback]').waitFor({ timeout: 8000 });
      const bandInvariant = () =>
        popup.evaluate(() => ({
          count: Number(document.querySelector('[data-tile-count]')?.textContent ?? -1),
          tiles: document.querySelectorAll('.imgs .tile').length,
        }));
      const posterFetched = hitCount('/hls/gone.png');
      // A Download click forces the full re-render every status refresh performs. After it: same glyph in the
      // same cell, the dead poster must not be fetched again, and the image count must not have moved.
      const sinceSend = Date.now();
      await popup.click('.media [data-act="media"] >> nth=0');
      await mock.waitFor((m) => m.type === 'download', 3000, { since: sinceSend }).catch(() => {});
      await popup.waitForTimeout(900);
      assert.equal(await hlsCell.locator('.pv-glyph[data-fallback]').count(), 1, 'the refreshed cell keeps its glyph fallback');
      assert.equal(hitCount('/hls/gone.png'), posterFetched, 'a dead poster is never re-fetched on refresh');
      const band = await bandInvariant();
      assert.equal(band.count, band.tiles, 'poster failures leave the images heading count untouched');
      // Audio rows: Play exists on both. Seek state is whatever the sniffed responses proved - the file that
      // advertises byte ranges renders unlocked, the one that never advertised stays locked. No probe runs.
      await until(() => popup.locator('.media:has(.pv-audio)').count().then((c) => (c === 2 ? c : null)), 5000, 'both audio rows');
      assert.equal(await popup.locator('[data-act="play-audio"][data-key]').count(), 2, 'every audio play button carries its row key');
      assert.equal(await popup.locator('.pv-seek:not([disabled])').count(), 1, 'only the range-advertising asset renders seek-enabled');
      assert.equal(await popup.locator('.pv-seek[disabled]').count(), 1, 'the non-advertising asset starts locked');
      assert.equal(await popup.locator('.pv-vseek').count(), 0, 'no video seek bar is built ahead of playback');
      // Hover starts the silent loop; clicking the same strip takes over with sound on Prism's own bar - the
      // browser's player overlay never opens - and clicking again returns it to the silent loop, still playing.
      const clipKey = await clipCell.getAttribute('data-key');
      const stateOf = () =>
        popup.evaluate(
          (k) => {
            const cell = document.querySelector(`.media[data-key="${CSS.escape(k)}"] .pv-cell`);
            const v = cell?.querySelector('video');
            const bar = cell?.querySelector<HTMLElement>('.pv-vseek');
            if (!v || !cell) return null;
            const strip = cell.getBoundingClientRect();
            const barBox = bar?.getBoundingClientRect();
            return {
              paused: v.paused,
              muted: v.muted,
              loop: v.loop,
              controls: v.controls,
              live: !!document.querySelector(`.media[data-key="${CSS.escape(k)}"].live`),
              // The strip's own bar belongs at the bottom of the strip, over the picture: its centre has to sit
              // in the lower third, which no absolute box lacking a vertical anchor can fake.
              barInStrip: barBox ? barBox.bottom <= strip.bottom + 2 && (barBox.top - strip.top) / strip.height > 0.6 : false,
            };
          },
          clipKey,
        );
      await clipCell.hover();
      const hovering = await until(
        () =>
          stateOf().then((s) => (s && !s.paused && s.muted && !s.controls && s.live ? s : null)),
        6000,
        'the hovered strip to play a silent looping preview',
      );
      assert.ok(hovering, JSON.stringify(hovering));
      await clipCell.click();
      const clicked = await until(
        () =>
          stateOf().then((s) => (s && !s.paused && !s.muted && !s.controls && s.barInStrip ? s : null)),
        6000,
        'the click to take over with sound inside Prism\u2019s own bar',
      );
      assert.ok(clicked, JSON.stringify(clicked));
      assert.equal(await clipCell.locator('.pv-vseek').count(), 1, 'playing video gains its own seek bar inside the strip');
      await clipCell.click();
      const back = await until(
        () =>
          stateOf().then((s) => (s && !s.paused && s.muted && s.loop && !s.controls ? s : null)),
        6000,
        'the second click to resume the silent looping preview',
      );
      assert.ok(back, JSON.stringify(back));
      return 'poster matched for HLS + video; strip plays on hover, sounds on click inside its own bar, loops again on the second click; seek enabled only where ranges were observed';
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
    }
  });

  await step('(4o) previews refuse an excluded site with the literal sentence, and its page offers nothing to send', async () => {
    const off = await context.newPage();
    let popup = null;
    try {
      // Same host pattern as mock-app's MOCK_SETTINGS.excludedSites, fulfilled locally so nothing leaves loopback.
      await off.route('https://never-capture.test/**', (route) => {
        const res = offsiteResponse(new URL(route.request().url()).pathname);
        return res ? route.fulfill({ contentType: res.type, body: res.body }) : route.abort();
      });
      await off.goto('https://never-capture.test/album.html');
      const offTab = await tabIdFor('https://never-capture.test/*');
      popup = await openPopupOn(offTab);
      const panel = popup.locator('[data-preview-off]');
      await panel.waitFor({ timeout: 5000 });
      // Verbatim copy of `PREVIEW_OFF` in shared/preview-policy.ts: the harness pins the sentence itself.
      assert.equal((await panel.textContent())?.trim(), 'Prism is off on this site.');
      // Refused means zero preview surface: no tiles, no cells, no play buttons — and no media row loses its button.
      assert.equal(await popup.locator('.imgs .tile[data-url]').count(), 0, 'an excluded site renders no image tiles');
      assert.equal(await popup.locator('.pv-cell, .pv-audio, [data-act="play"], [data-act="play-audio"]').count(), 0, 'an excluded site builds no preview markup');
      const rows = popup.locator('.media .name');
      await rows.first().waitFor({ timeout: 8000 });
      assert.ok((await rows.count()) >= 1, 'the refused page still lists its media');
      assert.equal(await popup.locator('.media [data-act="media"]').count(), await popup.locator('.media').count(), 'Download buttons stay on a refused page');
      // Nothing here is clickable: clicking the band and every node inside it goes through the same delegated
      // handler a user click does, so an empty refused section must reach the app with nothing.
      const since = Date.now();
      await popup.$eval('[data-imgs-band]', (el) => {
        for (const n of [el, ...el.querySelectorAll('*')]) n.click();
      });
      await sleep(700);
      assert.ok(!mock.messages.some((m) => m.receivedAt >= since && m.msg.type === 'batch'), 'a click on the refused previews section sent a batch item');
      await popup.screenshot({ path: join(shots, 'popup-previews-off.png'), fullPage: true });
      await popup.emulateMedia({ colorScheme: 'dark' });
      await popup.screenshot({ path: join(shots, 'popup-previews-off-dark.png'), fullPage: true });
      return `"${(await panel.textContent())?.trim()}" on ${off.url().replace('https://never-capture.test', 'excluded host')}`;
    } finally {
      await popup?.close().catch(() => {});
      await off.close().catch(() => {});
    }
  });

  await step('(4l) a playing preview survives the refresh an action triggers, and seek follows observed byte ranges', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}${PREVIEW_PAGE}`);
      const pvTab = await tabIdFor(`${site.origin}${PREVIEW_PAGE}`);
      const keyOf = (path) => `${site.origin}${path}`;
      const ranged = keyOf(RANGED_AUDIO);
      const plain = keyOf(PLAIN_AUDIO);
      await until(
        () =>
          sw.evaluate(async ([id, a, b]) => {
            const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
            return list.some((m) => m.url === a) && list.some((m) => m.url === b) ? list : null;
          }, [pvTab, ranged, plain]),
        8000,
        'both audio fixtures sniffed with their final URLs',
      );
      popup = await openPopupOn(pvTab);
      await until(() => popup.locator('.media:has(.pv-audio)').count().then((c) => (c === 2 ? c : null)), 5000, 'both audio rows');
      // Seek follows what the sniffer already saw on each asset's own responses: the advertising file's
      // slider is live at first render, the non-advertising twin stays locked. No probe request exists.
      const observed = await sw.evaluate(async ([id, a, b]) => {
        const r = await chrome.runtime.sendMessage({ kind: 'probeRange', tabId: id, key: a });
        const n = await chrome.runtime.sendMessage({ kind: 'probeRange', tabId: id, key: b });
        return [r?.acceptRanges, n?.acceptRanges];
      }, [pvTab, ranged, plain]);
      assert.deepEqual(observed, [true, false], 'byte-range knowledge comes only from sniffed responses');
      assert.equal(await popup.locator(`.media[data-key="${ranged}"] .pv-seek:not([disabled])`).count(), 1, 'the range-advertising row renders with seek enabled');
      assert.ok(await popup.$eval(`.media[data-key="${plain}"] .pv-seek`, (el) => el.disabled), 'the non-advertising row renders locked');
      await popup.click(`.media[data-key="${ranged}"] [data-act="play-audio"]`);
      await until(() => popup.evaluate((k) => (globalThis.__pvDebug().activeKey === k ? true : null), ranged), 4000, 'the first preview to start');
      assert.equal(await popup.evaluate((k) => globalThis.__pvDebug().activeKey, ranged), ranged, 'the registry owns the playing row');
      assert.ok(await popup.$eval(`.media[data-key="${ranged}"]`, (el) => el.classList.contains('live')), 'a playing audio row shows the live state');
      assert.equal(await popup.$eval(`.media[data-key="${ranged}"] .pv-audio`, (el) => el.dataset.playing), '1', 'its button carries the playing state');
      // The bar is wired to real playback: the fixture WAV decodes, so duration arrives and max opens up.
      // Values are continuous (`step="any"`), so the thumb rides the same position as the painted fill.
      const wired = await until(
        () =>
          popup.$eval(`.media[data-key="${ranged}"] .pv-seek`, (el) => {
            const max = Number(el.max);
            return max > 0 && el.step === 'any' ? max : null;
          }),
        8000,
        'the seek bar to follow the decoded duration',
      );
      assert.ok(wired > 0, `seek bar wired to a ${wired}s duration`);
      // Pause via the same button (it carries data-key, which is what makes the click resolve at all).
      await popup.click(`.media[data-key="${ranged}"] [data-act="play-audio"]`);
      await until(() => popup.evaluate(() => (globalThis.__pvDebug().activeKey === null ? true : null)), 4000, 'the pause to release the row');
      assert.ok(!(await popup.$eval(`.media[data-key="${ranged}"]`, (el) => el.classList.contains('live'))), 'pausing clears the live state');
      assert.equal(await popup.$eval(`.media[data-key="${ranged}"] .pv-audio`, (el) => el.dataset.playing), '0', 'and its button reads as stopped again');
      // The other asset ignores byte ranges: it takes over playback and keeps its slider locked.
      await popup.click(`.media[data-key="${plain}"] [data-act="play-audio"]`);
      await until(() => popup.evaluate((k) => (globalThis.__pvDebug().activeKey === k ? true : null), plain), 4000, 'the second preview to take over');
      assert.ok(await popup.$eval(`.media[data-key="${plain}"] .pv-seek`, (el) => el.disabled), 'seek stays disabled without Accept-Ranges');
      assert.equal(await popup.locator(`.media[data-key="${plain}"] .pv-seek:not([disabled])`).count(), 0);
      // An action ("All videos") ends with a status refresh (`refreshStatus` after every popup action): cell
      // identity must not be minted anew mid-play. Read the token map, prove both round trips happened, read again.
      // The probe marks the *node itself*, so surviving in the registry and surviving in the DOM are proved apart:
      // rebuilding rows from strings keeps tokens identical while destroying the playing markup underneath them.
      const before = await popup.evaluate((k) => {
        document.querySelector(`.media[data-key="${CSS.escape(k)}"]`)?.setAttribute('data-probe', 'live-row');
        return JSON.stringify(globalThis.__pvDebug());
      }, plain);
      const clicked = Date.now();
      await popup.click('[data-act="collect"][data-mode="videos"]');
      await mock.waitFor((m) => m.type === 'batch' && m.kind === 'videos', 3000, { since: clicked });
      const refreshed = await mock.waitFor((m) => m.type === 'status', 3000, { since: clicked });
      await sleep(300);
      const after = await popup.evaluate((k) => ({
        state: JSON.stringify(globalThis.__pvDebug()),
        probe: document.querySelector(`.media[data-key="${CSS.escape(k)}"]`)?.getAttribute('data-probe') ?? null,
        playing: document.querySelector(`.media[data-key="${CSS.escape(k)}"] .pv-audio`)?.dataset.playing ?? null,
      }), plain);
      const b = JSON.parse(before);
      const a = JSON.parse(after.state);
      assert.deepEqual(a.cells, b.cells, 'a status refresh while playing kept every cell token');
      assert.equal(a.activeKey, plain, 'the refresh left the live preview owning the list');
      assert.equal(after.probe, 'live-row', 'the playing row is the same node after the refresh, not rebuilt markup');
      assert.equal(after.playing, '1', 'its control still reads as playing through the refresh');
      // Card-count parity is a separate promise from token survival: refreshing rows by appending fresh markup
      // keeps the live node alive and *still* multiplies every inactive stream into stacked copies, which is what
      // the owner saw as duplicates. Two refreshes, same set of cards, exactly one card per family key.
      const sig = () =>
        popup.evaluate(
          (k) => ({
            keys: [...document.querySelectorAll('.media')].map((n) => n.dataset.key ?? ''),
            fams: [...document.querySelectorAll('.media')].map((n) => n.dataset.fam ?? ''),
            probe: document.querySelector(`.media[data-key="${CSS.escape(k)}"]`)?.getAttribute('data-probe') ?? null,
          }),
          plain,
        );
      const firstSig = await sig();
      const secondClick = Date.now();
      await popup.click('[data-act="collect"][data-mode="links"]');
      await mock.waitFor((m) => m.type === 'batch' && m.kind === 'links', 3000, { since: secondClick });
      await mock.waitFor((m) => m.type === 'status', 3000, { since: secondClick });
      await sleep(300);
      const secondSig = await sig();
      assert.deepEqual([...firstSig.keys].sort(), [...secondSig.keys].sort(), 'a refresh while playing moved no card identities');
      assert.equal(new Set(secondSig.fams).size, secondSig.fams.length, 'no family key sits on more than one card after a refresh');
      assert.equal(firstSig.fams.length, secondSig.fams.length, 'the list grew no cards across the refresh');
      assert.equal(secondSig.probe, 'live-row', 'the preview row survived that refresh as the same node');
      // Frozen capture: release everything the registry owns so no frame is caught mid-animation.
      await popup.evaluate(() => globalThis.__pvDebug?.stopAll());
      await sleep(250);
      await popup.screenshot({ path: join(shots, 'popup-previews.png'), fullPage: true });
      await popup.emulateMedia({ colorScheme: 'dark' });
      await popup.screenshot({ path: join(shots, 'popup-previews-dark.png'), fullPage: true });
      return `${Object.keys(b.cells).length} cell tokens unchanged by the refresh (status reply ${refreshed.receivedAt - clicked} ms after the click), ${secondSig.fams.length} cards for ${new Set(secondSig.fams).size} streams with none stacked, active key ${plain.slice(-12)}, seek unlocked only on ${RANGED_AUDIO.slice(-9)}`;
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
    }
  });

  await step('(4w) streams that arrive after the popup opened join their row instead of spawning copies', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}/scroll.html`);
      const pvTab = await tabIdFor(`${site.origin}/scroll.html`);
      const firstUrl = `${site.origin}/media/post-720p.mp4`;
      await until(
        () =>
          sw.evaluate(async ([id, a]) => {
            const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
            return list.some((m) => m.url === a) ? list.length : null;
          }, [pvTab, firstUrl]),
        8000,
        'the first stream to be sniffed',
      );
      // One stream on the page means one plain row - no picker, nothing invented.
      popup = await openPopupOn(pvTab);
      await until(() => popup.locator('.media').count().then((c) => (c === 1 ? c : null)), 6000, 'one row for one stream');
      assert.equal(await popup.locator('.pv-qual').count(), 0, 'a lone stream offers no quality menu');
      // Mark the node, then let the feed grow under it: three addresses of ONE video must stay one row,
      // and it must be the same node - rebuilt markup would orphan nothing here, so prove identity directly.
      await popup.$eval('.media', (n) => n.setAttribute('data-probe', 'pre-growth'));
      const famBefore = await popup.$eval('.media', (n) => n.dataset.fam ?? '');
      const startedAt = Date.now();
      await pv.click('#load-more');
      const grown = await until(
        () =>
          popup.evaluate(() => ({
            rows: document.querySelectorAll('.media').length,
            fam: document.querySelector('.media')?.dataset.fam ?? '',
            probe: document.querySelector('.media')?.getAttribute('data-probe') ?? null,
            heading: Number(document.querySelector('[data-media-count]')?.textContent ?? -1),
            // The label is the option's own text node, so this never depends on how sizes get formatted.
            opts: [...document.querySelectorAll('.pv-qual-opt')].map((b) => (b.firstChild?.textContent ?? '').trim()),
          })),
        15000,
        'the new renditions to reach the open popup without being reopened',
      );
      const elapsedMs = Date.now() - startedAt;
      assert.ok(grown.rows === 1, `three addresses of one video stayed one row (got ${grown.rows})`);
      assert.equal(grown.heading, 1, 'the section heading counts streams, not requests');
      assert.deepEqual(grown.opts, ['720p', '640p', '360p'], 'every address is offered, best first');
      assert.equal(grown.fam, famBefore, 'the row kept its identity while the family grew under live markup');
      assert.equal(grown.probe, 'pre-growth', 'and it is literally the same DOM node, not a rebuild');
      const badge = await sw.evaluate(() => chrome.action.getBadgeText({}));
      assert.equal(badge, String(grown.heading), 'the badge keeps counting rows, so the icon matches what the list shows');
      return `arrived renditions merged into 1 row in ${elapsedMs} ms with the popup left open; menu "${grown.opts.join(' / ')}"; badge "${badge}"`;
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
    }
  });

  await step('(4q) the quality picker previews and downloads exactly the copy you choose', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}/family.html`);
      const pvTab = await tabIdFor(`${site.origin}/family.html`);
      const urls = ['post-720p', 'post-640p', 'post-360p'].map((n) => `${site.origin}/media/${n}.mp4`);
      await until(
        () =>
          sw.evaluate(async ([id, us]) => {
            const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
            return us.every((u) => list.some((m) => m.url === u)) ? list.length : null;
          }, [pvTab, urls]),
        9000,
        'all three renditions sniffed',
      );
      popup = await openPopupOn(pvTab);
      // One row per stream: three responses for one video must not multiply the list.
      const row = popup.locator('.media');
      await until(() => row.count().then((c) => (c === 1 ? c : null)), 6000, 'one row carrying all three addresses');
      const chip = popup.locator('.media .pv-qual-btn');
      await chip.waitFor({ timeout: 5000 });
      assert.equal((await chip.textContent())?.trim(), '720p', 'the row leads with the best-known copy');
      // The menu is a click away, listing every address, each one downloadable on its own.
      assert.equal(await popup.locator('.pv-qual[data-open="1"]').count(), 0, 'the menu starts closed');
      await chip.click();
      assert.equal(await popup.$eval('.media .pv-qual', (n) => n.dataset.open), '1', 'clicking the chip opens the list');
      const opts = popup.locator('.pv-qual-opt');
      assert.equal(await opts.count(), 3, 'every rendition is listed');
      const listed = await popup.$$eval('.pv-qual-opt', (ns) =>
        ns.map((n) => ({ label: (n.firstChild?.textContent ?? '').trim(), key: n.dataset.key ?? '', current: n.dataset.current === '1' })),
      );
      assert.deepEqual(
        listed.map((o) => o.label),
        ['720p', '640p', '360p'],
        'best first, each named by its own height token',
      );
      assert.deepEqual(
        [...listed.map((o) => o.key)].sort(),
        [...urls].sort(),
        'each entry addresses its own file - nothing merged away',
      );
      assert.equal(listed.filter((o) => o.current).length, 1, 'exactly one entry reads as selected');
      assert.equal(await popup.$$eval('.media', (ns) => ns.length), 1, 'opening the menu spawned no rows');

      // Choose the smallest copy: the row - strip, label and Download button - follows that choice.
      const target = urls[2];
      const beforeSend = Date.now();
      await popup.click(`.pv-qual-opt[data-key="${target}"]`);
      assert.equal((await popup.locator('.media .pv-qual-btn').textContent())?.trim(), '360p', 'the chip names what is selected now');
      assert.equal(
        await popup.$eval('.media [data-act="media"]', (b) => b.dataset.key ?? ''),
        target,
        'Download addresses exactly the chosen file',
      );
      assert.equal(await popup.locator('.media').count(), 1, 'choosing a quality added no rows');
      await popup.click('.media [data-act="media"]');
      const { msg } = await mock.waitFor((m) => m.type === 'download', 4000, { since: beforeSend }).catch(() => ({ msg: null }));
      assert.ok(msg, 'the download reached the app');
      assert.ok(String(msg.url ?? '').endsWith('/media/post-360p.mp4'), `app received the picked rendition: ${JSON.stringify(msg).slice(0, 180)}`);

      // Playing it must not multiply anything either (this is where the old build grew blank copies).
      await popup.click('.media .pv-cell[data-act="play"]');
      const playing = await until(
        () =>
          popup.evaluate(() => {
            const v = document.querySelector('.media video');
            return v && !v.paused ? { src: v.currentSrc || v.src, rows: document.querySelectorAll('.media').length } : null;
          }),
        6000,
        'the picked rendition to play',
      );
      assert.ok(playing.src.endsWith('/media/post-360p.mp4'), `strip plays the selection: ${playing.src}`);
      assert.equal(playing.rows, 1, 'playback of one stream stays one row');
      const badge = await sw.evaluate(() => chrome.action.getBadgeText({}));
      assert.equal(badge, '1', 'the icon counts the stream, not its three addresses');
      return '3 renditions in 1 row; picker listed them best-first; choosing 360p moved strip + Download to that address';
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
    }
  });

  await step('(4s) an SPA changing view without navigating drops that view’s media, live preview included', async () => {
    const pv = await context.newPage();
    let popup = null;
    try {
      await pv.goto(`${site.origin}/spa.html`);
      const pvTab = await tabIdFor(`${site.origin}/spa.html`);
      const first = `${site.origin}/audio/track.wav`;
      await until(
        () =>
          sw.evaluate(async ([id, a]) => {
            const list = (await chrome.storage.session.get(`media:${id}`))[`media:${id}`] ?? [];
            return list.some((m) => m.url === a) ? list : null;
          }, [pvTab, first]),
        8000,
        'the first view stream sniffed',
      );
      popup = await openPopupOn(pvTab);
      assert.equal(await popup.locator('.media').count(), 1, 'one row for one view');
      // Play it, then let the page move on by itself: `history.pushState` hands this window no navigation event.
      await popup.click(`.media[data-key="${first}"] [data-act="play-audio"]`);
      await until(() => popup.evaluate((k) => (globalThis.__pvDebug().activeKey === k ? true : null), first), 4000, 'that row to be playing');
      const startedClear = Date.now();
      await pv.click('#next-view');
      const cleared = await until(
        () =>
          popup.evaluate(() => {
            const s = { rows: document.querySelectorAll('.media').length, active: globalThis.__pvDebug().activeKey };
            return s.rows === 0 && s.active === null ? s : null;
          }),
        15000,
        'the previous view to leave the popup with no user interaction',
      );
      const elapsedMs = Date.now() - startedClear;
      // The new view earns a row from its own requests - leftovers never play in someone else's strip.
      const second = `${site.origin}/audio/norange.wav`;
      await pv.waitForSelector('#aud-two', { timeout: 5000 });
      const listed = await until(
        () =>
          popup.evaluate((u) => {
            const rows = [...document.querySelectorAll('.media')].map((n) => n.dataset.key);
            return rows.length === 1 && rows[0] === u ? rows : null;
          }, second),
        20000,
        'only the new view’s stream listed',
      );
      return `route change released ${cleared.rows} stale rows + the live preview in ${elapsedMs} ms; new view lists ${listed[0].slice(-16)} only`;
    } finally {
      await popup?.close().catch(() => {});
      await pv.close().catch(() => {});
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
    await popup.setViewportSize({ width: 368, height: 600 });
    await popup.screenshot({ path: join(shots, 'popup-disconnected.png'), fullPage: true });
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
