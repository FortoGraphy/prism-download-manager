// Only extension pages can reach the native handler. Never relay arbitrary
// message dictionaries or web page headers to the app.
globalThis.PrismNative = Object.freeze({
  async send(request) {
    const failure = {ok: false, message: "Couldn’t reach Prism. Open Prism and try again."};
    let timer;
    try {
      const response = await Promise.race([
        browser.runtime.sendNativeMessage("dev.prism.manager", request),
        new Promise(resolve => {
          const timeout = request.deadline ? Math.max(0, request.deadline - Date.now() + 700)
            : request.action === "status" ? 4500 : 30000;
          timer = setTimeout(() => resolve(failure), timeout);
        })
      ]);
      if (typeof response?.ok !== "boolean") return failure;
      return {
        ok: response.ok,
        message: typeof response.message === "string" && response.message
          ? response.message : response.ok ? "Sent to Prism." : "Prism declined this link."
      };
    } catch {
      return failure;
    } finally {
      clearTimeout(timer);
    }
  },

  async download(value, source, incognito, capture = {}) {
    const link = PrismLink.parse(value);
    if (!link) return {ok: false, message: "Use a direct HTTP or HTTPS link without a username or password."};
    const request = {action: "download", source, url: link.href, incognito: Boolean(incognito)};
    if (source === "capture") {
      const page = PrismLink.parse(capture.pageUrl);
      if (!page || !Number.isSafeInteger(capture.deadline) || capture.deadline <= Date.now()) {
        return {ok: false, message: "Continue in Safari."};
      }
      request.pageUrl = page.href;
      request.deadline = Math.min(capture.deadline, Date.now() + 12000);
    }
    return this.send(request);
  }
});
