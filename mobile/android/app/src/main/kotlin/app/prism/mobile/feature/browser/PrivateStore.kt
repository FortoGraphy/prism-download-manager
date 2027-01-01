package app.prism.mobile.feature.browser

import android.util.Log
import android.webkit.CookieManager
import android.webkit.WebStorage
import android.webkit.WebView
import androidx.webkit.Profile
import androidx.webkit.ProfileStore
import androidx.webkit.WebStorageCompat
import androidx.webkit.WebViewFeature

/**
 * The storage of private tabs: cookies, caches and data of pages in a place of their own, a new
 * one every time. The web view can only delete a storage that wasn't used since the app started,
 * so with the last private tab everything in it is cleared, and the empty rest goes with the next
 * start ([sweep]); the same happens after the app was ended with private tabs open.
 */
internal class PrivateStore(private val prefs: BrowserPrefs) {
    private var profile: Profile? = null

    /** Old web views know only one storage for everything; private tabs aren't offered then. */
    val offered: Boolean by lazy { WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) }

    fun open(): Profile = profile ?: ProfileStore.getInstance().getOrCreateProfile(PREFIX + System.currentTimeMillis()).also {
        prefs.leftovers = true
        it.cookieManager.setAcceptCookie(true)
        profile = it
    }

    val cookies: CookieManager? get() = profile?.cookieManager

    /** The last private tab closed. [last] is its web view, still alive: only it reaches the cache. */
    fun wipe(last: WebView?) {
        val p = profile ?: return
        profile = null
        last?.apply {
            clearCache(true)
            clearFormData()
            clearSslPreferences()
        }
        p.cookieManager.removeAllCookies(null)
        p.cookieManager.flush()
        p.geolocationPermissions.clearAll()
        clear(p.webStorage) {}
        // Works only when no web view of it was ever made.
        delete(p.name)
    }

    /** Deletes what earlier runs left. */
    fun sweep() {
        if (!prefs.leftovers || !offered) return
        val store = ProfileStore.getInstance()
        val old = store.allProfileNames.filter { it.startsWith(PREFIX) && it != profile?.name }
        if (old.count { !delete(it) } == 0 && profile == null) prefs.leftovers = false
    }

    private fun delete(name: String): Boolean = try {
        ProfileStore.getInstance().deleteProfile(name)
        true
    } catch (e: RuntimeException) {
        Log.i("Prism", "private storage goes with the next start: ${e.message}")
        false
    }

    companion object {
        const val PREFIX = "private-"

        /** Everything pages keep on the phone, with the caches where the web view can. */
        fun clear(storage: WebStorage, done: () -> Unit) {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) WebStorageCompat.deleteBrowsingData(storage) { done() }
            else {
                storage.deleteAllData()
                done()
            }
        }
    }
}
