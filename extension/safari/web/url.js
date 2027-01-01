/* Shared by the extension pages and the isolated content script. */
globalThis.PrismLink = Object.freeze({
  parse(value) {
    if (typeof value !== "string" || value.length > 16384 ||
        !/^https?:\/\//i.test(value) || /[\x00-\x1f\x7f\\]/.test(value)) return null;
    try {
      const url = new URL(value);
      if (!url.hostname || url.username || url.password) return null;
      // Fragments are never part of the HTTP request and can contain private data.
      url.hash = "";
      return url;
    } catch {
      return null;
    }
  },

  // A click cannot tell us the eventual response headers. Keep formats Safari
  // usually displays inline (PDF, audio, images, etc.) in Safari unless the
  // page explicitly marks a same-origin link as a download.
  isFile(url, downloadAttribute, pageOrigin) {
    if (downloadAttribute && url.origin === pageOrigin) return true;
    return /\.(?:7z|apk|bz2|deb|dmg|exe|gz|iso|lz|lz4|msi|pkg|rar|rpm|tar|tbz2?|tgz|torrent|txz|xz|zip|zst)$/i.test(url.pathname);
  }
});
