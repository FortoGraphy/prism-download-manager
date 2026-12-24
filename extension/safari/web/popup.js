(() => {
  const field = document.querySelector("#url");
  const capture = document.querySelector("#capture");
  const status = document.querySelector("#status");
  const result = document.querySelector("#result");
  const button = document.querySelector("button");
  const label = button.querySelector("span");
  let dirty = false;
  let submitted = false;
  let incognito = Boolean(browser.extension?.inIncognitoContext);

  function report(message, ok = false) {
    result.textContent = message;
    result.dataset.state = ok ? "sent" : "error";
    result.hidden = false;
  }

  field.addEventListener("input", () => {
    dirty = true;
    result.hidden = true;
  });
  // The toolbar gesture grants activeTab for this tab only. Never query tab
  // history or persist the URL. Leave the field blank for protected pages.
  const current = browser.tabs.query({active: true, currentWindow: true}).then(([tab]) => {
    incognito = tab?.incognito ?? incognito;
    const link = PrismLink.parse(tab?.url);
    if (link && !dirty) field.value = link.href;
  }).catch(() => { /* A pasted URL still works. */ });

  PrismNative.send({action: "status"}).then(reply => {
    if (submitted) return;
    status.textContent = reply.message;
    status.dataset.state = reply.ok ? "ready" : "offline";
  });
  (async () => {
    try {
      if (await browser.action.getBadgeText({}) === "!") {
        const reason = await browser.action.getTitle({});
        if (!dirty && !submitted) report(reason || "The last link couldn’t be sent.");
        await browser.action.setBadgeText({text: ""});
        await browser.action.setTitle({title: "Prism for Safari"});
      }
    } catch { /* Optional toolbar feedback. */ }
  })();

  browser.storage.local.get("capture").then(data => {
    capture.checked = data.capture === true;
    capture.disabled = false;
  }).catch(() => report("Safari couldn’t read your capture setting."));
  capture.addEventListener("change", async () => {
    capture.disabled = true;
    try {
      await browser.storage.local.set({capture: capture.checked});
    } catch {
      capture.checked = !capture.checked;
      report("Safari couldn’t save your capture setting.");
    } finally {
      capture.disabled = false;
    }
  });

  document.querySelector("form").addEventListener("submit", async event => {
    event.preventDefault();
    if (button.disabled) return;
    const link = PrismLink.parse(field.value.trim());
    if (!link) {
      report("Enter an HTTP or HTTPS link without a username or password.");
      field.focus();
      return;
    }
    submitted = true;
    result.hidden = true;
    button.disabled = true;
    field.readOnly = true;
    label.textContent = "Sending…";
    status.textContent = "Contacting Prism…";
    status.dataset.state = "";
    await current;
    const reply = await PrismNative.download(link.href, "popup", incognito);
    status.textContent = reply.ok ? "Sent to Prism" : "Link not sent";
    status.dataset.state = reply.ok ? "ready" : "offline";
    if (!reply.ok) report(reply.message);
    button.disabled = false;
    field.readOnly = false;
    label.textContent = "Download with Prism";
  });
})();
