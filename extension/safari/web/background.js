(() => {
  const menuID = "prism-download";
  const menus = browser.contextMenus;
  if (menus) {
    // The event page can be recreated on any browser event. Register listeners
    // synchronously, and replace the fixed menu item only on install/startup.
    const installMenu = async () => {
      await menus.removeAll();
      menus.create({
        id: menuID,
        title: "Download with Prism",
        contexts: ["link", "image", "video", "audio"]
      });
    };
    browser.runtime.onInstalled.addListener(installMenu);
    browser.runtime.onStartup?.addListener(installMenu);
    menus.onClicked.addListener(async (info, tab) => {
      if (info.menuItemId !== menuID) return;
      const result = await PrismNative.download(info.linkUrl || info.srcUrl, "contextMenu", tab?.incognito);
      // No URLs are stored. An unsuccessful explicit send leaves a badge and
      // a short explanation accessible from the toolbar.
      try {
        await browser.action.setBadgeText({text: result.ok ? "" : "!"});
        await browser.action.setTitle({title: result.ok ? "Prism for Safari" : result.message});
      } catch { /* Safari may limit toolbar customization. */ }
    });
  }

  // Accept only a direct click from our content script in the main frame.
  // Derive page identity and private state from Safari, never the page.
  browser.runtime.onMessage.addListener(async (message, sender) => {
    const decline = {ok: false};
    if (message?.action !== "capture" || !sender.tab || sender.tab.incognito !== false ||
        browser.extension?.inIncognitoContext || (sender.frameId ?? 0) !== 0 ||
        (sender.id && sender.id !== browser.runtime.id)) return decline;
    const page = PrismLink.parse(sender.url || sender.tab.url);
    const url = PrismLink.parse(message.url);
    if (!page || !url || !PrismLink.isFile(url, message.download === true, page.origin)) return decline;
    if ((await browser.storage.local.get("capture")).capture !== true) return decline;
    return PrismNative.download(url.href, "capture", sender.tab.incognito, {
      pageUrl: page.href,
      deadline: message.deadline
    });
  });
})();
