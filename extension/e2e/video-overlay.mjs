import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const extDir = fileURLToPath(new URL('../build/chromium', import.meta.url));
const html = (body) => `<!doctype html><meta name="viewport" content="width=device-width">
  <style>body { margin: 0; } main { padding: 64px 8px 0; } article { margin-bottom: 52px; }
  video { display: block; width: min(360px, 100%); height: 150px; background: #202735; }
  iframe { width: 100%; height: 440px; border: 0; }</style>${body}`;

const players = html(`<main id="player">
  <article><a href="/posts/first">First post</a><video id="first" src="/first.mp4" preload="none"></video></article>
  <article><a href="/posts/second">Second post</a><video id="second" src="/second.mp4" preload="none"></video></article>
  </main><script>document.addEventListener('keydown', (event) => {
    if (event.key === 'f') document.querySelector('#player').requestFullscreen();
    if (event.key === 'v') document.querySelector('#first').requestFullscreen();
  });</script>`);

async function listen(serve) {
  const server = createServer((req, res) => {
    const body = serve(req.url);
    res.writeHead(body === undefined ? 404 : 200, { 'Content-Type': 'text/html' });
    res.end(body);
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  return { origin: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

// Different ports make the iframe cross-origin, with no external sites required.
const child = await listen((path) => path === '/feed' ? players : undefined);
const site = await listen((path) => {
  path = new URL(path, 'http://fixture').pathname;
  if (path === '/feed') return players;
  if (path === '/embed') {
    return html(`<section><button onclick="this.parentElement.requestFullscreen()">Fullscreen</button>
      <iframe src="${child.origin}/feed" allowfullscreen></iframe></section>`);
  }
  if (path === '/nested') {
    return html(`<iframe src="${site.origin.replace('127.0.0.1', 'localhost')}/embed"></iframe>`);
  }
  if (path === '/standalone') {
    return html('<div style="height:100vh;overflow:clip"><main style="padding-top:205px"><video id="first" preload="none"></video></main></div>');
  }
});
const profile = await mkdtemp(join(tmpdir(), 'prism-video-overlay-'));
const chromePath = process.env.PRISM_E2E_CHROME_PATH;
let context;

const frames = (page) => page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
const overlay = (scope) => scope.locator('[data-prism-video-button] .wrap.show');
const menu = (scope) => scope.locator('[data-prism-video-button] .menu.open');
const show = async (scope, id) => {
  await scope.locator(id).hover();
  await overlay(scope).waitFor();
};

try {
  context = await chromium.launchPersistentContext(profile, {
    ...(chromePath ? { executablePath: chromePath } : { channel: 'chromium' }),
    headless: process.env.PRISM_E2E_HEADED !== '1',
    viewport: { width: 800, height: 650 },
    args: [`--disable-extensions-except=${extDir}`, `--load-extension=${extDir}`],
  });
  const sw = context.serviceWorkers()[0] ?? await context.waitForEvent('serviceworker', { timeout: 10000 });
  const page = await context.newPage();
  page.setDefaultTimeout(5000);
  const feed = `${site.origin}/feed`;
  // Exercise the real floating button and native message payload in both frame contexts.
  const captures = async () => sw.evaluate(() => globalThis.sourceCaptures);
  await sw.evaluate(() => {
    const native = globalThis.__prism.native;
    const original = native.request;
    globalThis.sourceCaptures = [];
    native.request = async function (message, options) {
      if (message.type !== 'video') return original.call(this, message, options);
      globalThis.sourceCaptures.push(message);
      return { accepted: true };
    };
  });
  for (const path of ['/feed', '/embed', '/nested']) {
    const sourcePage = `${site.origin}${path}?capture=1`;
    await page.goto(sourcePage);
    const scope = path === '/feed' ? page : path === '/embed' ? page.frameLocator('iframe') : page.frameLocator('iframe').frameLocator('iframe');
    await show(scope, '#first');
    await overlay(scope).getByRole('button', { name: 'Download' }).click();
    await menu(scope).getByRole('menuitem').first().click();
    await scope.locator('[data-prism-video-button] .pill.done').waitFor();
    const video = (await captures()).at(-1);
    assert.equal(video.pageUrl, path === '/feed' ? sourcePage : `${child.origin}/feed`);
    assert.equal(video.sourcePage, sourcePage);
  }

  await page.goto(`${site.origin}/embed`);
  const childFrame = page.frameLocator('iframe');
  await show(childFrame, '#first');
  await overlay(childFrame).getByRole('button', { name: 'Download' }).click();
  const choice = menu(childFrame).getByRole('menuitem').first();
  await choice.waitFor();
  await page.evaluate(() => history.pushState({}, '', '/new-view'));
  await choice.click();
  await childFrame.locator('[data-prism-video-button] .pill.err').waitFor();
  assert.equal((await captures()).length, 3);
  await overlay(childFrame).getByRole('button', { name: 'Download' }).click();
  await choice.click();
  await childFrame.locator('[data-prism-video-button] .pill.done').waitFor();
  assert.equal((await captures()).at(-1).sourcePage, `${site.origin}/new-view`);
  console.log('Source capture: top level, cross-origin iframe, nested iframe and stale menu after navigation');

  // Best can be clicked while a probe is still running in an embedded player.
  await context.route('https://player.vimeo.com/video/12345', (route) => route.fulfill({
    contentType: 'text/html', body: players,
  }));
  await page.route(`${site.origin}/best`, (route) => route.fulfill({
    contentType: 'text/html',
    body: html('<iframe src="https://player.vimeo.com/video/12345"></iframe>'),
  }));
  await sw.evaluate(() => {
    const native = globalThis.__prism.native;
    const original = native.request;
    native.request = function (message, options) {
      if (message.type === 'probeVideo' && message.pageUrl === 'https://player.vimeo.com/video/12345') return new Promise(() => {});
      return original.call(this, message, options);
    };
  });
  await page.goto(`${site.origin}/best`);
  const embedded = page.frameLocator('iframe');
  await show(embedded, '#first');
  await overlay(embedded).getByRole('button', { name: 'Download' }).click();
  await menu(embedded).getByRole('menuitem', { name: /Best quality/ }).click();
  await embedded.locator('[data-prism-video-button] .pill.done').waitFor();
  const best = (await captures()).at(-1);
  assert.equal(best.sourcePage, `${site.origin}/best`);
  assert.equal(best.pageUrl, 'https://player.vimeo.com/video/12345');
  console.log('Instant Best quality retains the publisher when chosen in an iframe');

  await page.goto(`${site.origin}/best`);
  await show(embedded, '#first');
  await overlay(embedded).getByRole('button', { name: 'Download' }).click();
  const instant = menu(embedded).getByRole('menuitem', { name: /Best quality/ });
  await instant.and(embedded.locator('button:not([disabled])')).waitFor();
  const beforeBest = (await captures()).length;
  await page.evaluate(() => history.pushState({}, '', '/changed-during-probe'));
  await instant.click();
  await embedded.locator('[data-prism-video-button] .pill.err').waitFor({ timeout: 2500 });
  assert.equal((await captures()).length, beforeBest);

  await page.goto(feed);
  await show(page, '#first');
  await overlay(page).getByRole('button', { name: 'Hide Prism for this video' }).press('Enter');
  await overlay(page).waitFor({ state: 'hidden' });
  // Hidden, the button leaves the page (#369).
  await page.waitForFunction(() => !document.querySelector('[data-prism-video-button]'));

  // Replace the post and change its video URL, as feeds do when quality changes.
  await page.locator('#first').evaluate((video) => {
    const post = video.closest('article');
    const replacement = post.cloneNode(true);
    replacement.querySelector('video').src = '/first-hd.mp4';
    post.replaceWith(replacement);
  });
  await page.setViewportSize({ width: 760, height: 620 });
  await page.locator('#first').hover();
  await frames(page);
  assert.equal(await overlay(page).count(), 0);
  await show(page, '#second');
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await menu(page).waitFor();

  // Reopen a dismissed player's quality menu through the extension's context-menu handler.
  await page.keyboard.press('Escape');
  await page.locator('#first').click({ button: 'right' });
  await sw.evaluate(async (url) => {
    const [tab] = await chrome.tabs.query({ url });
    await globalThis.__prism.handleMenuClick({ menuItemId: 'prism-link', mediaType: 'video', srcUrl: 'blob:fixture', pageUrl: url }, tab);
  }, feed);
  await menu(page).waitFor();
  await page.keyboard.press('Escape');
  await overlay(page).waitFor({ state: 'hidden' });
  await page.locator('#first').hover();
  await frames(page);
  assert.equal(await overlay(page).count(), 0);
  await page.reload();
  await show(page, '#first');
  console.log('Per-post dismissal, keyboard activation, context menu and reload passed');

  // Fullscreen closes an open quality menu and requires a fresh hover on exit.
  for (const key of ['f', 'v']) {
    await overlay(page).getByRole('button', { name: 'Download' }).click();
    await menu(page).waitFor();
    await page.keyboard.press(key);
    await page.waitForFunction(() => document.fullscreenElement);
    await overlay(page).waitFor({ state: 'hidden' });
    assert.equal(await menu(page).count(), 0);
    await page.mouse.move(80, 110);
    await frames(page);
    assert.equal(await overlay(page).count(), 0);
    await page.evaluate(() => document.exitFullscreen());
    await frames(page);
    assert.equal(await overlay(page).count(), 0);
    await show(page, '#first');
  }
  await page.goto(`${site.origin}/embed`);
  const frame = page.frameLocator('iframe');
  await show(frame, '#first');
  await overlay(frame).getByRole('button', { name: 'Download' }).click();
  await page.getByRole('button', { name: 'Fullscreen' }).click();
  await page.waitForFunction(() => document.fullscreenElement);
  await overlay(frame).waitFor({ state: 'hidden' });
  await frame.locator('#first').hover();
  await frames(page);
  assert.equal(await overlay(frame).count(), 0);
  await page.evaluate(() => document.exitFullscreen());
  await frames(page);
  await show(frame, '#first');
  console.log('Fullscreen for a player, a video and an ancestor of a cross-origin frame passed');

  await page.setViewportSize({ width: 260, height: 300 });
  await page.goto(`${site.origin}/standalone`);
  await page.locator('#first').hover({ position: { x: 90, y: 35 } });
  await overlay(page).waitFor();
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await menu(page).waitFor();
  await menu(page).getByText('No downloadable stream found yet', { exact: false }).waitFor();
  const bounds = await menu(page).boundingBox();
  assert.ok(bounds.x >= 7 && bounds.x + bounds.width <= 253 && bounds.y >= 7);
  assert.ok(bounds.y + bounds.height <= (await overlay(page).boundingBox()).y);
  await overlay(page).getByRole('button', { name: 'Hide Prism for this video' }).click();
  await overlay(page).waitFor({ state: 'hidden' });
  await page.mouse.move(90, 242);
  await frames(page);
  assert.equal(await overlay(page).count(), 0);
  await page.locator('#first').evaluate((video) => { video.src = '/new-source.mp4'; });
  await page.mouse.move(100, 245);
  await overlay(page).waitFor();
  console.log('Narrow viewport positioning and source-less player reuse passed');

  // Keep one real content-script request pending while opening the second video's menu.
  await sw.evaluate(async () => {
    const key = 'prism.state';
    const state = (await chrome.storage.local.get(key))[key];
    await chrome.storage.local.set({ [key]: { ...state, settings: { ...state?.settings, videoSites: ['127.0.0.1'] } } });
    const native = globalThis.__prism.native;
    const request = native.request.bind(native);
    globalThis.pendingPrismProbes = new Map();
    native.request = (msg, opts) => msg.type === 'probeVideo'
      ? new Promise((resolve) => globalThis.pendingPrismProbes.set(new URL(msg.pageUrl).pathname, resolve))
      : request(msg, opts);
  });
  const finishProbe = (path, title) => sw.evaluate(async ({ path, title }) => {
    const deadline = Date.now() + 5000;
    while (!globalThis.pendingPrismProbes.has(path) && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    const finish = globalThis.pendingPrismProbes.get(path);
    if (!finish) throw new Error(`Prism did not request ${path}`);
    finish({ title, formats: [{ id: '720p', label: title, kind: 'video' }] });
  }, { path, title });

  await page.setViewportSize({ width: 800, height: 650 });
  await page.goto(feed);
  await show(page, '#first');
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await menu(page).getByText('Finding qualities…').waitFor();
  await overlay(page).getByRole('button', { name: 'Hide Prism for this video' }).click();
  await show(page, '#second');
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await finishProbe('/posts/second', 'Second post result');
  await menu(page).getByRole('menuitem', { name: 'Second post result' }).waitFor();
  await finishProbe('/posts/first', 'Stale first post result');
  await frames(page);
  assert.equal(await menu(page).getByRole('menuitem', { name: 'Second post result' }).count(), 1);
  assert.equal(await menu(page).getByRole('menuitem', { name: 'Stale first post result' }).count(), 0);
  console.log('Late quality response stays attached to its original menu');

  // #369: nothing over the video that makes Chromium composite it (RTX Video Super Resolution
  // and HDR need the GPU's overlay), and the button exists only while it shows.
  await page.keyboard.press('Escape');
  await page.mouse.move(790, 640);
  await page.waitForFunction(() => !document.querySelector('[data-prism-video-button]'), null, { timeout: 4000 });
  await page.reload();
  await show(page, '#first');
  const styles = await page.evaluate(() => {
    const root = document.querySelector('[data-prism-video-button]').shadowRoot;
    return [...root.querySelectorAll('.wrap, .pill, .dismiss, .menu, .prism-mark')].map((el) => {
      const s = getComputedStyle(el);
      return { el: el.className.baseVal ?? el.className, backdrop: s.backdropFilter, filter: s.filter, shadow: s.boxShadow, animation: s.animationIterationCount, bg: s.backgroundColor };
    });
  });
  for (const s of styles) {
    assert.equal(s.backdrop, 'none', JSON.stringify(s));
    assert.equal(s.filter, 'none', JSON.stringify(s));
    assert.equal(s.shadow, 'none', JSON.stringify(s));
    assert.notEqual(s.animation, 'infinite', JSON.stringify(s));
  }
  assert.match(styles.find((s) => String(s.el).includes('pill')).bg, /^rgb\(/, 'the button is opaque');
  // The button follows the player when it changes size (theater / cinema mode).
  await page.locator('#first').evaluate((video) => { video.style.width = '520px'; video.style.height = '260px'; });
  await frames(page);
  await frames(page);
  const video = await page.locator('#first').boundingBox();
  const controls = await page.locator('[data-prism-video-button] .controls').boundingBox();
  assert.ok(Math.abs(controls.x + controls.width - (video.x + video.width - 10)) <= 2, `button ${JSON.stringify(controls)} video ${JSON.stringify(video)}`);
  await page.mouse.move(790, 640);
  await page.waitForFunction(() => !document.querySelector('[data-prism-video-button]'), null, { timeout: 4000 });
  await show(page, '#first');
  console.log('Plain button, out of the page when hidden, follows a resized player (#369)');

  // #366 "Let me move the video button": off by default, then a grip, a remembered place per site.
  const buttonBox = () => page.locator('[data-prism-video-button] .controls').boundingBox();
  const near = (a, b, what) => assert.ok(Math.abs(a.x - b.x) <= 1.5 && Math.abs(a.y - b.y) <= 1.5, `${what}: ${JSON.stringify(a)} vs ${JSON.stringify(b)}`);
  await page.goto(feed);
  await show(page, '#first');
  assert.equal(await page.locator('[data-prism-video-button] .grip').isVisible(), false);
  const usual = await buttonBox();
  const pillAt = await page.locator('[data-prism-video-button] .pill').boundingBox();
  await page.mouse.move(pillAt.x + 12, pillAt.y + 12);
  await page.mouse.down();
  await page.mouse.move(pillAt.x - 140, pillAt.y + 100, { steps: 8 });
  await page.mouse.up();
  await frames(page);
  near(await buttonBox(), usual, 'off: a press and move leaves the button where it was');
  assert.equal(await menu(page).count(), 0);

  await sw.evaluate(() => chrome.storage.local.set({ 'prism.movableButton': true }));
  await page.locator('[data-prism-video-button] .grip').waitFor();
  const grip = await page.locator('[data-prism-video-button] .grip').boundingBox();
  const start = await buttonBox();
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
  await page.mouse.down();
  await page.mouse.move(grip.x + grip.width / 2 - 150, grip.y + grip.height / 2 + 100, { steps: 10 });
  await page.mouse.up();
  await frames(page);
  const moved = await buttonBox();
  near(moved, { x: start.x - 150, y: start.y + 100 }, 'the button follows the drag');
  assert.equal(await menu(page).count(), 0, 'the end of a drag opened the menu');
  const stored = await sw.evaluate(async () => (await chrome.storage.local.get('prism.buttonPositions'))['prism.buttonPositions']);
  assert.deepEqual(Object.keys(stored), ['127.0.0.1']);
  // A drag far beyond the video leaves the button on it.
  const pillNow = await page.locator('[data-prism-video-button] .pill').boundingBox();
  await page.mouse.move(pillNow.x + 12, pillNow.y + 12);
  await page.mouse.down();
  await page.mouse.move(pillNow.x + 600, pillNow.y + 500, { steps: 10 });
  const videoBox = await page.locator('#first').boundingBox();
  const far = await buttonBox();
  assert.ok(far.x + far.width <= videoBox.x + videoBox.width + 1 && far.y + far.height <= videoBox.y + videoBox.height + 1, `left the video: ${JSON.stringify(far)}`);
  await page.mouse.move(pillNow.x + 12, pillNow.y + 12, { steps: 10 });
  await page.mouse.up();
  await frames(page);
  // Kept for the site: after a reload the button is where it was put.
  await page.reload();
  await show(page, '#first');
  near(await buttonBox(), moved, 'the place is remembered');
  // A plain click still opens the menu.
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await menu(page).waitFor();
  await page.keyboard.press('Escape');
  // Off again: the usual place, the stored one left alone (Options lists it).
  await sw.evaluate(() => chrome.storage.local.set({ 'prism.movableButton': false }));
  await page.locator('[data-prism-video-button] .grip').waitFor({ state: 'hidden' });
  near(await buttonBox(), usual, 'off: the usual place');
  console.log('Movable button: off by default, drag, kept on the video, remembered per site (#366)');

  // #321: a Facebook post's video is named after the post, not "Facebook video #<id>". A local
  // page stands in for facebook.com (nothing goes out).
  await context.route('https://www.facebook.com/**', (route) => route.fulfill({
    contentType: 'text/html',
    body: html(`<title>(3) Facebook</title><main id="player"><div role="feed">
      <div role="article"><div data-ad-comet-preview="message"><span>Our trip to the mountains</span></div>
        <a href="/watch/?v=1234567890123456">post</a><video id="first" src="/v1.mp4" preload="none"></video></div>
      <div role="article"><div data-ad-comet-preview="message">The next post</div>
        <video id="second" src="/v2.mp4" preload="none"></video></div></div></main>`),
  }));
  await sw.evaluate(async () => {
    const key = 'prism.state';
    const state = (await chrome.storage.local.get(key))[key];
    await chrome.storage.local.set({ [key]: { ...state, settings: { ...state?.settings, videoSites: ['facebook.com'] } } });
    const native = globalThis.__prism.native;
    globalThis.sentVideos = [];
    native.request = async (msg) => {
      if (msg.type === 'probeVideo') return { title: 'Facebook video #1234567890123456', formats: [{ id: '720p', label: '720p', kind: 'video' }] };
      if (msg.type === 'video') {
        globalThis.sentVideos.push(msg);
        return { accepted: true };
      }
      throw Object.assign(new Error('not here'), { code: 'unreachable' });
    };
  });
  await page.goto('https://www.facebook.com/');
  await show(page, '#first');
  await overlay(page).getByRole('button', { name: 'Download' }).click();
  await menu(page).getByRole('menuitem', { name: '720p' }).waitFor();
  assert.equal(await menu(page).locator('.head .t').textContent(), 'Our trip to the mountains');
  await menu(page).getByRole('menuitem', { name: '720p' }).click();
  const sent = await sw.evaluate(async () => {
    for (let i = 0; i < 100 && !globalThis.sentVideos.length; i++) await new Promise((r) => setTimeout(r, 20));
    return globalThis.sentVideos[0];
  });
  assert.equal(sent?.title, 'Our trip to the mountains');
  assert.equal(sent?.pageUrl, 'https://www.facebook.com/watch/?v=1234567890123456');
  console.log('Facebook post video titled after the post, not its ID (#321)');

} finally {
  await context?.close();
  site.close();
  child.close();
  await rm(profile, { recursive: true, force: true });
}
