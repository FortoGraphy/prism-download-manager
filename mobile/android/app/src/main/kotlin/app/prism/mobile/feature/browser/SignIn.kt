package app.prism.mobile.feature.browser

import android.webkit.CookieManager
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Prism
import app.prism.mobile.core.ffi.WebSession

/**
 * What the ordinary tabs of Prism Browser are signed in with at [url], for a download that begins
 * outside of them. Private tabs keep theirs in another storage, which is never asked here. `null`
 * when there is nothing. Not on the main thread: the web view may only wake up with it.
 */
internal fun signIn(url: String, cookies: (String) -> String? = { CookieManager.getInstance().getCookie(it) }): WebSession? {
    // Videos of YouTube are downloaded without an account, also when the browser is signed in there.
    if (!Addresses.isWeb(url) || Addresses.isYouTube(url)) return null
    val known = runCatching { cookies(url) }.getOrNull()
    return if (known.isNullOrBlank()) null else WebSession(known, null, null, false)
}

/** "Download again". A finished download keeps no sign-in, so a site for members would refuse it. */
internal fun Prism.again(item: Item) {
    val session = signIn(item.url)
    if (session == null) downloadAgain(item.id) else downloadAgainWith(item.id, session)
}
