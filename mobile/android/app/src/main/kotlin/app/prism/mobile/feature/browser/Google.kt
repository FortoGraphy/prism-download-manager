package app.prism.mobile.feature.browser

import android.webkit.CookieManager
import android.webkit.WebStorage
import androidx.webkit.WebStorageCompat
import androidx.webkit.WebViewFeature
import java.util.Locale
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/** The user's own account at Google in Prism Browser. Only names of cookies are looked at, never what is in them. */
internal object Google {
    const val SIGN_IN_HOST = "accounts.google.com"

    /** Google's own page; from there it goes on to YouTube. */
    const val SIGN_IN = "https://$SIGN_IN_HOST/ServiceLogin?service=youtube&continue=https%3A%2F%2Fm.youtube.com%2F"
    const val YOUTUBE = "https://m.youtube.com/"

    /** The names of the cookies for [url]. The web view gives them with their values; those end here. */
    private fun names(url: String): List<String> = names(url) { CookieManager.getInstance().getCookie(it) }

    internal fun names(url: String, jar: (String) -> String?): List<String> =
        runCatching { jar(url) }.getOrNull().orEmpty().split(';').map { it.substringBefore('=').trim() }.filter { it.isNotEmpty() }

    fun signedIn(): Boolean = "LOGIN_INFO" in names(YOUTUBE)

    /** A site the sign-in is kept for. Google signs in to its site for the country too: google.cz, google.co.uk. */
    fun owns(host: String): Boolean {
        val parts = host.lowercase().substringBefore(':').split('.')
        if (parts.takeLast(2) == listOf("youtube", "com")) return true
        val at = parts.lastIndexOf("google")
        if (at < 0) return false
        val end = parts.drop(at + 1)
        return when (end.size) {
            1 -> end[0] == "com" || end[0].length == 2
            2 -> end[0] in SECOND && end[1].length == 2
            else -> false
        }
    }

    private val SECOND = setOf("co", "com")

    /** Deletes the cookies and data of these sites, and of no other. */
    suspend fun forget() {
        val sites = withContext(Dispatchers.IO) {
            val countries = Locale.getISOCountries().map { it.lowercase() }.flatMap { cc -> listOf("google.$cc") + SECOND.map { "google.$it.$cc" } }
            listOf("youtube.com", "google.com") + countries.filter { names("https://www.$it/").isNotEmpty() }
        }
        val storage = WebStorage.getInstance()
        for (site in sites) {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) suspendCancellableCoroutine { done ->
                WebStorageCompat.deleteBrowsingDataForSite(storage, site) { if (done.isActive) done.resume(Unit) }
            } else for (host in listOf("", "www.", "m.", "accounts.", "myaccount.", "music.").map { it + site }) {
                // An older web view knows no such order: each cookie is told that its time is over.
                storage.deleteOrigin("https://$host")
                withContext(Dispatchers.IO) { for (name in names("https://$host/")) expire(host, site, name) }
            }
        }
        withContext(Dispatchers.IO) { CookieManager.getInstance().flush() }
    }

    private fun expire(host: String, site: String, name: String) {
        for (domain in listOf("", "; Domain=$host", "; Domain=.$site")) CookieManager.getInstance().setCookie("https://$host/", "$name=; Path=/; Max-Age=0; Secure$domain")
    }
}
