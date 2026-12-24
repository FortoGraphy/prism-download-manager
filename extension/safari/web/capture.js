(() => {
  if (browser.extension?.inIncognitoContext) return;
  let enabled = false;
  let changed = false;
  browser.storage.onChanged.addListener((changes, area) => {
    if (area !== "local" || !changes.capture) return;
    changed = true;
    enabled = changes.capture.newValue === true;
  });
  browser.storage.local.get("capture").then(value => {
    if (!changed) enabled = value.capture === true;
  }).catch(() => { /* Disabled by default if storage is unavailable. */ });

  window.addEventListener("click", async event => {
    if (!enabled || !event.isTrusted || !event.cancelable || event.defaultPrevented ||
        event.button !== 0 || event.altKey || event.metaKey || event.shiftKey || event.ctrlKey) return;
    const link = event.composedPath().find(node => node instanceof HTMLAnchorElement);
    if (!link || !link.getAttribute("href") || link.isContentEditable) return;
    // A popup or named tab can't reliably be recreated after a native round trip.
    const target = link.target || document.querySelector("base[target]")?.target;
    if (target && target.toLowerCase() !== "_self") return;
    const href = link.href;
    const url = PrismLink.parse(href);
    const download = link.hasAttribute("download");
    if (!url || !PrismLink.isFile(url, download, location.origin)) return;
    if (url.href === PrismLink.parse(location.href)?.href) return;

    // Snapshot the original destination. The page may change its DOM while
    // Prism is probing the link. Replaying an untrusted click cannot recapture.
    const originalPage = location.href;
    const fallback = document.createElement("a");
    fallback.href = href;
    fallback.target = "_self";
    for (const attribute of ["download", "referrerpolicy", "rel"]) {
      if (link.hasAttribute(attribute)) fallback.setAttribute(attribute, link.getAttribute(attribute));
    }
    const deadline = Date.now() + 12000;
    event.preventDefault();
    let timer;
    try {
      const reply = await Promise.race([
        browser.runtime.sendMessage({action: "capture", url: url.href, download, deadline}),
        new Promise(resolve => { timer = setTimeout(() => resolve(null), 13000); })
      ]);
      if (reply?.ok === true) return;
    } catch { /* An unavailable extension or app leaves the link with Safari. */ }
    finally { clearTimeout(timer); }
    if (location.href === originalPage) fallback.click();
  });
})();
