package app.prism.mobile.feature.browser

import android.graphics.Bitmap
import android.view.View
import android.webkit.WebChromeClient
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.core.ffi.PageFind
import app.prism.mobile.core.ffi.Tab

/** Why a page isn't shown. */
internal enum class Trouble { Offline, NoServer, Refused, Slow, Certificate, Dangerous, Circle, Missing, Closed, Broken, NoWebView, Other }

/** What a server's [code] means to people, when it came without a page of its own. */
internal fun trouble(code: Int): Trouble = when (code) {
    404, 410 -> Trouble.Missing
    401, 403, 451 -> Trouble.Closed
    408, 504 -> Trouble.Slow
    in 500..599, 429 -> Trouble.Broken
    else -> Trouble.Other
}

/**
 * @param stopped Prism stopped it before it became a page: the last one is still under it.
 * @param code What the server answered; `null` when it didn't.
 */
@Immutable
internal data class PageError(val kind: Trouble, val url: String, val stopped: Boolean = false, val code: Int? = null)

/** A video over the whole screen. */
internal class FullVideo(val view: View, val done: WebChromeClient.CustomViewCallback)

/** "Find on page": what is searched and where it stands. */
@Immutable
internal data class Finding(val text: String = "", val at: Int = 0, val count: Int = 0, val done: Boolean = false)

/**
 * One tab. It lives as long as the process; its web view only while the tab is awake. Asleep it
 * remembers where it was ([state]) and loads again when it's opened.
 */
@Stable
internal class BrowserTab(
    val id: String,
    val private: Boolean,
    url: String,
    title: String = "",
    desktop: Boolean = false,
    var state: String? = null,
    usedAt: Long = System.currentTimeMillis(),
    /** The tab a link opened this one from; Back at its beginning returns there. */
    val opener: String? = null,
    /** Whether its files are asked about; a window shares it with the page that opened it. */
    val gate: Gate = Gate(),
) {
    /** What the page's address is, or will be: shown and saved. */
    var url by mutableStateOf(url)
    var title by mutableStateOf(title)
    var desktop by mutableStateOf(desktop)
    var usedAt by mutableStateOf(usedAt)

    var loading by mutableStateOf(false)
    var progress by mutableIntStateOf(0)
    var canBack by mutableStateOf(false)
    var canForward by mutableStateOf(false)
    var error by mutableStateOf<PageError?>(null)
    var crashed by mutableStateOf(false)

    /** It crashed because Prism ended it: it didn't answer, or did nothing but ask. */
    var ended = false

    /** The page doesn't answer to touches. */
    var stuck by mutableStateOf(false)

    /** Nothing of the page is on the screen yet: a plain surface stands there, not white. */
    var blank by mutableStateOf(true)
    var icon by mutableStateOf<Bitmap?>(null)

    /** Its preview: a file for normal tabs, only memory for private ones. */
    var shot by mutableStateOf<Bitmap?>(null)
    var shotTurn by mutableIntStateOf(0)

    var found by mutableStateOf(Found())
    val finds get() = found.finds
    val kept = Kept()

    /** The words beside the button for what was found. */
    val words = Words()
    var finding by mutableStateOf<Finding?>(null)

    /** What the page asks; the first one shows. */
    val asks = mutableStateListOf<PageAsk>()
    var full by mutableStateOf<FullVideo?>(null)

    /** The picture of a full screen video lies on its side (wider than high). */
    var fullWide by mutableStateOf(false)

    var web by mutableStateOf<PageView?>(null)

    // ----- used beside the main thread, or only by the engine -------------------------------------

    val links = PageLinks()

    /** The page's address for the request thread. */
    @Volatile var pageUrl: String = url

    /** When the page now loading asked for its first file, and whether nothing of it came yet. */
    @Volatile var askedAt: Long = 0
    @Volatile var pending = false

    /** The ways into the frames of the page, for what only they can give (files made by the page). */
    val frames = ArrayList<Frame>()

    class Frame(val origin: String, val way: androidx.webkit.JavaScriptReplyProxy, val at: Long)
    var wide: androidx.webkit.ScriptHandler? = null

    /** Opened from the panel of the account: YouTube is a page here, not something for Prism Tube. */
    var account = false

    /** An address that isn't to be caught as a download: its page was asked for. */
    var letThrough: String? = null

    /** Opened by a page's script and nothing showed in it yet: a file closes it again. */
    var fresh = opener != null

    /**
     * The page didn't come. When Prism [PageError.stopped] it, what was there before is still
     * there; otherwise the web view puts its own page about the error in its place, and nobody is
     * to see that one: not under the error, not on the way back and not while it loads again.
     */
    fun failed(why: PageError) {
        error = why
        url = why.url
        loading = false
        pending = false
        found = Found()
        kept.reset()
        if (!why.stopped) blank = true
    }

    /** Something new shows in the web view: the page, or the web view's own one about an error. */
    fun drawn() {
        if (error?.stopped == false) return
        blank = false
        fresh = false
    }

    /** Questions of this page answered so far, and whether the user had enough of them. */
    val guard = AskGuard()

    var changed = false
    var visited: String? = null

    val host: String get() = Addresses.host(url)
    val secure: Boolean get() = url.startsWith("https://")

    fun toCore() = Tab(id, url, title, null, desktop, state, usedAt, private)
}

/**
 * Protects from pages that ask without end: from the second question on it can be told to stop,
 * and after that nothing of the page is shown until it loads another one or is touched long after.
 */
internal class AskGuard {
    var count = 0
        private set
    var quiet = false

    /** Whether the question may show. */
    fun next(): Boolean {
        if (quiet) return false
        count++
        return true
    }

    private var unheard = 0
    private var since = 0L

    /** Counts what wasn't shown; `true` when the page does nothing else than ask, without a pause. */
    fun loops(now: Long): Boolean {
        if (now - since > 3000) {
            since = now
            unheard = 0
        }
        return ++unheard > 60
    }

    /** From the second question on. */
    val tiring get() = count > 1

    fun reset() {
        count = 0
        quiet = false
    }
}
