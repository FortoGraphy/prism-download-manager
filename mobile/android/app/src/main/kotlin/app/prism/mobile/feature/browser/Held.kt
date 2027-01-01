package app.prism.mobile.feature.browser

import android.os.Handler
import android.os.Looper
import android.view.HapticFeedbackConstants
import android.webkit.WebView
import app.prism.mobile.nav.Route

/** What was held on a page: a link, a picture, or a picture that is a link. */
internal class Held(val tab: BrowserTab, val link: String?, val text: String?, val picture: String?)

/** The screen with what can be done with [Browser.held]. */
internal const val HELD = "browser.held"

/** Holding a link or a picture opens its menu; holding text selects it, which the web view does. */
internal fun Browser.hold(tab: BrowserTab, web: WebView): Boolean {
    val hit = web.hitTestResult
    val extra = hit.extra
    fun open(link: String?, text: String?, picture: String?): Boolean {
        val target = link?.takeIf { Addresses.scheme(it) != "javascript" }
        if (target == null && picture == null) return false
        held = Held(tab, target, text?.trim()?.ifEmpty { null }, picture)
        go(Route(HELD))
        return true
    }
    return when (hit.type) {
        WebView.HitTestResult.IMAGE_TYPE -> open(null, null, extra)
        WebView.HitTestResult.SRC_ANCHOR_TYPE, WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> {
            val picture = extra.takeIf { hit.type == WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE }
            // The address of the link and its text come a moment later.
            web.requestFocusNodeHref(Handler(Looper.getMainLooper()) { m ->
                val d = m.data
                if (tab.web === web) open(d.getString("url") ?: extra.takeIf { picture == null }, d.getString("title"), picture ?: d.getString("src"))
                true
            }.obtainMessage())
            web.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            true
        }
        WebView.HitTestResult.EMAIL_TYPE -> open("mailto:$extra", extra, null)
        WebView.HitTestResult.PHONE_TYPE -> open("tel:$extra", extra, null)
        else -> false
    }
}
