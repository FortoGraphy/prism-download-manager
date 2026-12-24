import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import vm from "node:vm";

const web = new URL("../web/", import.meta.url);
const read = name => readFileSync(new URL(name, web), "utf8");
const manifest = JSON.parse(read("manifest.json"));
const signal = () => ({
  addListener(listener) { this.trigger = listener; }
});
function run(files, env = {}) {
  const ctx = vm.createContext({URL, setTimeout, clearTimeout, ...env});
  for (const filename of files) vm.runInContext(read(filename), ctx, {filename});
  return ctx;
}

test("manifest grants only the four needed capabilities and references local files", () => {
  assert.equal(manifest.manifest_version, 3);
  assert.equal(manifest.background.persistent, false);
  assert.deepEqual(manifest.permissions.sort(), ["activeTab","contextMenus","nativeMessaging","storage"]);
  for (const f of [...manifest.background.scripts, ...manifest.content_scripts[0].js,
    manifest.action.default_popup, "popup.js", "popup.css"]) {
    assert.ok(existsSync(new URL(f, web)), f);
  }
  // The packaging script reuses the desktop app's and browser extensions' artwork.
  for (const f of Object.values(manifest.icons)) {
    assert.ok(existsSync(new URL("../../static/" + f, web)), f);
  }
  assert.equal(manifest.action.default_icon, "icons/toolbar.svg");
  assert.ok(existsSync(new URL("../../../assets/brand/logo-mark-mono.svg", web)));
});

test("filters schemes, credentials, controls and fragments without damaging signed URLs", () => {
  const {PrismLink} = run(["url.js"]);
  for (const invalid of [null, 42, "", "http://", "file:///a", "blob:https://a/b", "javascript:1",
    "https://me:secret@host/a", "https://me@host/", "http://a\r\n/b", "https://a\\b"]) {
    assert.equal(PrismLink.parse(invalid), null, invalid);
  }
  assert.equal(PrismLink.parse("https://example.com/d?a=%2f+b&b=1#secret").href,
    "https://example.com/d?a=%2f+b&b=1");
});

function background() {
  const calls = [];
  const browser = {
    runtime: {id: "test", onInstalled: signal(), onStartup: signal(), onMessage: signal(),
      sendNativeMessage: async (id, msg) => {
        calls.push({id, msg: structuredClone(msg)});
        return {ok: true, message: "Success"};
      }},
    storage: {local: {get: async () => ({capture: true})}},
    action: {setBadgeText: async () => {}, setTitle: async () => {}},
    contextMenus: {
      onClicked: signal(), removeAll: async () => {}, create(info) { this.menu = info; }
    }
  };
  const ctx = run(manifest.background.scripts, {browser});
  return {calls, browser, ctx};
}

test("one context menu hands off only the selected HTTP(S) URL and source", async () => {
  const {browser, calls} = background();
  await browser.runtime.onInstalled.trigger();
  const menu = browser.contextMenus;
  assert.equal(menu.menu.title, "Download with Prism");
  const click = info => menu.onClicked.trigger({menuItemId: menu.menu.id, ...info}, {incognito: true});
  await click({linkUrl: "https://files.example/test", srcUrl: "https://files.example/image.jpg"});
  await click({srcUrl: "https://files.example/image.jpg"});
  await click({srcUrl: "data:,bad"});
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[0], {id: "dev.prism.manager", msg: {
    action: "download", source: "contextMenu", url: "https://files.example/test", incognito: true
  }});
  assert.equal(calls[1].msg.url, "https://files.example/image.jpg");
});

test("capture validates sender, deadline, toggle, file type and page origin", async () => {
  const {browser, calls} = background();
  const send = (msg = {}, sender = {}) => browser.runtime.onMessage.trigger({
    action: "capture", url: "https://files.example/a.zip", deadline: Date.now() + 60000,
    pageUrl: "https://fake.invalid", cookies: "private", headers: {guess: "no"}, ...msg
  }, {id: "test", tab: {incognito: false}, url: "https://site.example/#secret", ...sender});
  assert.equal((await send()).ok, true);
  assert.deepEqual(calls[0].msg, {action:"download", url:"https://files.example/a.zip",
    incognito: false, pageUrl: "https://site.example/", deadline:calls[0].msg.deadline, source:"capture"});
  assert.ok(calls[0].msg.deadline <= Date.now() + 12000);
  assert.equal((await send({url:"https://site.example/get", download:true})).ok, true);
  for (const args of [
    [{}, {id: "other"}], [{}, {tab: {incognito:true}}], [{}, {tab:{}}], [{}, {frameId: 1}], [{}, {tab:null}], [{}, {url:"about:blank"}],
    [{deadline: Date.now() - 1}], [{action:"download"}], [{url:"https://files.example/file.pdf"}],
    [{url:"https://files.example/get", download:true}]
  ]) assert.equal((await send(...args)).ok, false);
  browser.storage.local.get = async () => ({capture: false});
  assert.equal((await send()).ok, false);
  assert.equal(calls.length, 2);
});

test("native failures/invalid replies are not treated as acceptance", async () => {
  const {browser, ctx} = background();
  for (const result of [undefined, {ok: "yes"}, {ok:false}]) {
    browser.runtime.sendNativeMessage = async () => result;
    assert.equal((await ctx.PrismNative.download("https://site.example/", "popup", true)).ok, false);
  }
  browser.runtime.sendNativeMessage = async () => { throw new Error("no bridge"); };
  assert.equal((await ctx.PrismNative.send({action:"status"})).ok, false);
});

function content(isPrivate = false) {
  const calls = [], replay = [];
  const location = new URL("https://site.example/page");
  class Anchor {
    constructor(href, attrs = {}) { this.href = href; this.attrs = attrs; this.target = attrs.target; }
    getAttribute(k) { return k === "href" ? this.href : this.attrs[k]; }
    hasAttribute(k) { return k in this.attrs; }
    setAttribute(k, v) { this.attrs[k] = v; }
    click() { replay.push(this); }
  }
  const window = {addEventListener(name, callback) { this[name] = callback; }};
  const browser = {
    extension: {inIncognitoContext: isPrivate},
    storage: {local: {get: async () => ({})}, onChanged: signal()},
    runtime: {sendMessage: async msg => { calls.push(msg); return {ok:true}; }}
  };
  const document = {querySelector: () => null, createElement: () => new Anchor()};
  run(manifest.content_scripts[0].js, {browser, window, document, location, HTMLAnchorElement: Anchor,
    setTimeout: fn => setImmediate(fn), clearTimeout: clearImmediate});
  async function click(overrides = {}, href = "https://files.example/a.DMG?token=1", attrs = {}) {
    let prevented = false;
    await window.click({isTrusted: true, button: 0, cancelable: true, preventDefault() { prevented = true; },
      composedPath: () => [{}, new Anchor(href, attrs)], ...overrides});
    return prevented;
  }
  const toggle = enabled => browser.storage.onChanged.trigger({capture: {newValue: enabled}}, "local");
  return {browser, calls, click, location, replay, toggle};
}

test("capture is opt-in and preserves modifiers, synthetic events, navigation and inline formats", async () => {
  const {calls, click, toggle, replay} = content();
  assert.equal(await click(), false);
  toggle(true);
  for (const overrides of [{altKey:true},{metaKey:true},{ctrlKey:true},{shiftKey:true},
    {isTrusted:false},{button:1},{defaultPrevented:true},{cancelable:false}]) {
    assert.equal(await click(overrides), false);
  }
  for (const href of ["https://site.example/page#here", "https://site.example?a=.zip",
    "https://site.example/page.pdf", "blob:https://site.example/xyz"]) assert.equal(await click({}, href), false);
  assert.equal(await click({}, "https://files.example/a.zip", { target: "_blank" }), false);
  assert.equal(await click(), true);
  assert.equal(calls.length, 1);
  assert.equal(replay.length, 0);
  toggle(false);
  assert.equal(await click(), false);
});

test("private windows skip content listeners entirely", () => {
  const {browser} = content(true);
  assert.equal(browser.storage.onChanged.trigger, undefined);
});

test("decline, timeout or transport error replays once, including download attributes", async () => {
  for (const behavior of [async () => ({ok:false}), () => new Promise(() => {}),
    async () => { throw new Error("unavailable"); }]) {
    const {browser, click, replay, toggle} = content();
    browser.runtime.sendMessage = behavior;
    toggle(true);
    const url = "https://site.example/download?ticket=7";
    assert.equal(await click({}, url, {download:"myfile", referrerpolicy:"no-referrer"}), true);
    assert.equal(replay.length, 1);
    assert.equal(replay[0].href, url);
    assert.deepEqual(replay[0].attrs, {download:"myfile", referrerpolicy:"no-referrer"});
  }
});

test("a late decline never navigates a replacement page", async () => {
  const {browser, click, location, replay, toggle} = content();
  browser.runtime.sendMessage = async () => { location.pathname = "/elsewhere"; return {ok:false}; };
  toggle(true);
  await click();
  assert.equal(replay.length, 0);
});

test("popup sends only on explicit submit and stores only the capture preference", async () => {
  const elements = new Map();
  function querySelector(selector) {
    if (!elements.has(selector)) elements.set(selector, {
      dataset: {}, value: "", addEventListener(name, cb) { this[name] = cb; }, querySelector,
      focus() {}
    });
    return elements.get(selector);
  }
  const messages = [], settings = [];
  const browser = {
    tabs: {query: async () => [{url: "https://site.example/file#fragment", incognito: true}]},
    runtime: {sendNativeMessage: async (id, message) => {
      messages.push(structuredClone(message));
      return {ok:true, message:"Ready"};
    }},
    storage: {local: {get: async () => ({}), set: async obj => settings.push(structuredClone(obj))}}
  };
  run(["url.js", "native.js", "popup.js"], {browser, document:{querySelector}});
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(messages, [{action:"status"}]);
  assert.equal(querySelector("#url").value, "https://site.example/file");
  assert.equal(querySelector("#capture").checked, false);
  querySelector("#capture").checked = true;
  await querySelector("#capture").change();
  assert.deepEqual(settings, [{capture:true}]);
  const form = querySelector("form");
  querySelector("#url").value = "javascript:1";
  await form.submit({preventDefault() {}});
  assert.equal(messages.length, 1);
  querySelector("#url").value = "https://site.example/other.zip";
  await form.submit({preventDefault() {}});
  assert.deepEqual(messages[1], {
    action:"download", source:"popup", url:"https://site.example/other.zip", incognito:true
  });
  assert.deepEqual(settings, [{capture:true}]);
});
