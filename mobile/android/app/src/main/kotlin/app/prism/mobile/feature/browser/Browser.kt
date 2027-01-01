package app.prism.mobile.feature.browser

import android.app.Activity
import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.MutableContextWrapper
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.AudioManager
import android.os.Bundle
import android.os.SystemClock
import android.util.Log
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.ServiceWorkerClient
import android.webkit.ServiceWorkerController
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import androidx.webkit.WebViewRenderProcess
import androidx.webkit.WebViewRenderProcessClient
import app.prism.mobile.PrismApp
import app.prism.mobile.components.Messages
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Bookmark
import app.prism.mobile.core.ffi.BrowserSettings
import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Notice
import app.prism.mobile.core.ffi.PageLink
import app.prism.mobile.core.ffi.Visit
import app.prism.mobile.feature.downloads.torrentName
import app.prism.mobile.format.Tone
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.ByteArrayInputStream
import java.util.UUID

/** A question of the system the screen has to show (camera, location). */
internal class SystemAsk(val permissions: List<String>, val answer: (granted: Boolean) -> Unit)

/**
 * Prism Browser: its tabs and everything that lives longer than a screen. There is one for the
 * whole process, so a page keeps its place over rotation, other tabs of the app and back.
 *
 * A few pages stay awake; the others remember only where they were. All of it runs on the main
 * thread, as web views do; the core and files are asked beside it.
 */
@Stable
internal class Browser private constructor(val app: PrismApp) {
    val prefs = BrowserPrefs(app)
    val vault = PrivateStore(prefs)
    val shots = Shots(app, app.scope)
    val catcher = Catcher(this)

    val tabs = mutableStateListOf<BrowserTab>()
    var current by mutableStateOf<BrowserTab?>(null)
        private set

    /** The tabs from last time are still being read. */
    var reading by mutableStateOf(true)
        private set

    /** The start page opens private tabs now. */
    var startPrivate by mutableStateOf(false)

    var bookmarks by mutableStateOf<List<Bookmark>>(emptyList())
        private set
    var recent by mutableStateOf<List<Visit>>(emptyList())
        private set

    /** Bookmarks and history work only until the app ends, or don't work: why. */
    var notice by mutableStateOf<Notice?>(null)
        private set

    /** Grows when the history was cleared: lists of it are read again. */
    var cleared by mutableIntStateOf(0)
        private set

    /** Questions that don't belong to one page; the first one shows. */
    val asks = mutableStateListOf<PageAsk>()
    var systemAsk by mutableStateOf<SystemAsk?>(null)
    var picking by mutableStateOf<Picking?>(null)

    /** What was held on a page, for its menu. */
    var held by mutableStateOf<Held?>(null)

    /** Messages over the browser's own bar. */
    val messages = Messages()

    /** A page is on the screen (and not the start page). */
    val onPage get() = pages > 0
    private var pages = 0

    /** The screen with a page came or went; while one takes the place of another, both are there. */
    fun onPage(there: Boolean) {
        pages += if (there) 1 else -1
        if (there) current?.web?.resumeTimers() else quiet()
    }

    private var quieting: Job? = null

    /**
     * Pages that nobody sees stop: their scripts and animations would warm the phone. One that
     * still loads, plays (whose sound it is the system doesn't tell) or waits for an answer goes on
     * until it is done.
     */
    private fun quiet() {
        quieting?.cancel()
        quieting = app.scope.launch {
            delay(1500)
            while (true) {
                val unseen = awake.filter { it !== current || pages == 0 }
                if (unseen.isEmpty()) return@launch
                val busy = unseen.filter { it.loading || it.asks.isNotEmpty() || picking?.tab === it }
                if (busy.isEmpty() && !sound.isMusicActive) {
                    for (t in unseen) t.web?.onPause()
                    // The clocks of all pages at once: only when none is on the screen.
                    if (pages == 0) unseen.firstOrNull()?.web?.pauseTimers()
                    return@launch
                }
                delay(4000)
            }
        }
    }

    private val sound by lazy { app.getSystemService(AudioManager::class.java) }

    /** Something of the system's was opened from here (files, camera): coming back is expected. */
    var away = false

    /** Screens to open; whichever of the browser's screens is visible does it. */
    val doors = mutableStateListOf<Route>()

    fun go(to: Route) {
        doors.add(to)
    }

    /** How many of the browser's screens are there to open them. */
    var openers by mutableIntStateOf(0)

    val settings: BrowserSettings? get() = app.store.settings.value?.mobile?.browser

    @Volatile private var blocksAds = false

    /** The awake tabs, for the threads of requests. */
    @Volatile private var awake: List<BrowserTab> = emptyList()
    private var dark = true
    private var activity: Activity? = null
    private var saving: Job? = null
    private val counting = HashMap<String, Job>()
    private val most = if (app.getSystemService(ActivityManager::class.java).isLowRamDevice) 2 else 6
    private val agent: String by lazy { WebSettings.getDefaultUserAgent(app) }

    init {
        app.scope.launch { app.store.settings.collect { blocksAds = it?.mobile?.browser?.blockAds == true } }
        app.scope.launch {
            app.visible.drop(1).collect { on -> if (on) shown() else hidden() }
        }
        app.registerComponentCallbacks(object : ComponentCallbacks2 {
            override fun onConfigurationChanged(newConfig: Configuration) = Unit

            @Deprecated("Deprecated in Java")
            override fun onLowMemory() = rest(1)

            @Suppress("DEPRECATION")
            override fun onTrimMemory(level: Int) {
                if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND || level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL) rest(1)
            }
        })
        read()
        sweep()
    }

    // ----- the library: tabs from last time, bookmarks, history ---------------------------------

    private fun read() {
        reading = true
        app.scope.launch {
            try {
                val old = app.core.call { it.browserTabs() }
                val mine = tabs.map { it.id }.toSet()
                val back = old.filter { it.id !in mine }.map { BrowserTab(it.id, false, it.url, it.title, it.desktop, it.state, it.usedAt) }
                back.forEach { it.blank = true }
                tabs.addAll(0, back)
                shots.tidy(tabs.map { it.id }.toSet())
                if (current == null) current = back.maxByOrNull { it.usedAt }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // Nothing is lost by it: the core never overwrites tabs it hasn't given yet.
                Log.w("Prism", "the tabs can't be read", e)
            }
            reading = false
            lists()
        }
    }

    private suspend fun lists() {
        try {
            bookmarks = app.core.call { it.bookmarks() }
            recent = app.core.call { it.browserHistory("", 30u, 0u) }.distinctBy { it.host to it.title.ifEmpty { it.url } }.take(RECENT)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("Prism", "the library of the browser can't be read", e)
        }
        notice = runCatching { app.core.call { it.browserNotice() } }.getOrNull()
    }

    /** The start page is shown: what was visited since. */
    fun refresh() {
        app.scope.launch { lists() }
    }

    /** "Try again" of [notice]. */
    suspend fun reopen(): Boolean {
        val open = app.core.call { it.browserReopen() }
        if (open) read() else lists()
        return open
    }

    fun bookmarked(url: String) = bookmarks.any { it.url == url }

    fun saveBookmark(url: String, title: String, pinned: Boolean, said: String? = null) = library {
        // What the user stars in a private tab is meant to stay, as in every browser.
        bookmarks = app.core.call { it.saveBookmark(url, title, pinned, false) }
        if (said != null) say(said, "star")
    }

    fun deleteBookmark(b: Bookmark) = library {
        bookmarks = app.core.call { it.deleteBookmark(b.url) }
        undo(t("Removed: {name}", "name" to b.title)) { saveBookmark(b.url, b.title, b.pinned) }
    }

    /** Work with the library; what doesn't work is said. */
    fun library(block: suspend () -> Unit) {
        app.scope.launch {
            try {
                block()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem(Problem.of(e)) { library(block) }
                // The core may just have found the file damaged, or repaired it.
                notice = runCatching { app.core.call { it.browserNotice() } }.getOrNull()
            }
        }
    }

    // ----- opening ------------------------------------------------------------------------------

    /** A new page view needs half a second the first time: made ready while the start page is read. */
    fun warm() {
        if (awake.isNotEmpty()) return
        runCatching {
            val config = androidx.webkit.WebViewStartUpConfig.Builder(java.util.concurrent.Executors.newSingleThreadExecutor()).build()
            WebViewCompat.startUpWebView(app, config, WebViewCompat.WebViewStartUpCallback { })
        }.onFailure { Log.i("Prism", "the web view starts later: ${it.message}") }
    }

    /** What was typed or chosen: an address, words to search for, a magnet link. */
    fun go(input: String, private: Boolean = false, into: BrowserTab? = null) {
        val text = input.trim()
        if (text.isEmpty()) return
        if (Addresses.scheme(text) == "magnet") return catcher.take(into, text)
        app.scope.launch {
            try {
                load(app.core.call { it.browserTarget(text) }, private, into)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem(Problem.of(e)) { go(input, private, into) }
            }
        }
    }

    /** A page another part of Prism or another app sends here. */
    fun visit(url: String) {
        if (!Addresses.isWeb(url)) return
        app.scope.launch {
            // Right after the start the tabs from last time are still being read.
            withTimeoutOrNull(1500) { snapshotFlow { reading }.first { !it } }
            // A shortcut on the home screen pressed every morning must not leave a tab every time.
            tabs.lastOrNull { !it.private && it.url == url }?.let(::show) ?: go(url)
        }
    }

    /** A link from the text of another screen: its page opens over that screen, and Back leads there. */
    fun over(url: String, nav: Nav) {
        if (!Addresses.isWeb(url)) return
        app.scope.launch {
            withTimeoutOrNull(1500) { snapshotFlow { reading }.first { !it } }
            nav.open(Route(PAGE))
            tabs.lastOrNull { !it.private && it.url == url }?.let(::show) ?: openBeside(url, null, private = false, front = true)
        }
    }

    /** A page chosen in Settings opens instead of the start page. */
    val hasHome get() = !settings?.home?.trim().isNullOrEmpty()

    /** A new tab: opens the home page chosen in Settings; false = the start page is to be shown. */
    fun fresh(private: Boolean): Boolean {
        startPrivate = private
        val home = settings?.home?.trim().orEmpty()
        if (private || home.isEmpty()) return false
        go(home)
        return true
    }

    fun load(url: String, private: Boolean, into: BrowserTab? = null, asked: Boolean = true) {
        if (asked && into?.let(::ofAccount) != true && tube(url, into, private)) return
        val tab = into ?: BrowserTab(UUID.randomUUID().toString(), private, url, desktop = settings?.desktopSite == true).also { tabs.add(it) }
        val address = if (tab.desktop) Addresses.forDesktop(url) else url
        tab.url = address
        tab.pageUrl = address
        tab.error = null
        tab.crashed = false
        tab.ended = false
        tab.gate.goes(address)
        if (into == null || tab.web == null) tab.state = null
        tab.loading = true
        val web = tab.web
        if (web != null) web.loadUrl(address)
        show(tab)
    }

    fun openBeside(url: String, from: BrowserTab?, private: Boolean, front: Boolean) {
        val tab = BrowserTab(UUID.randomUUID().toString(), private, url, desktop = from?.desktop ?: (settings?.desktopSite == true), opener = from?.id.takeIf { front })
        tabs.add(if (from == null) tabs.size else tabs.indexOf(from) + 1, tab)
        if (front) show(tab)
        else {
            wake(tab)?.resumeTimers()
            quiet()
            touch()
            say(t("Opened in a new tab"), "tabs", action = t("Show")) { if (tab in tabs) show(tab) }
        }
    }

    /** Puts the tab on the screen. */
    fun show(tab: BrowserTab) {
        val last = current
        if (last !== tab) last?.web?.onPause()
        current = tab
        startPrivate = tab.private
        tab.usedAt = System.currentTimeMillis()
        wake(tab)?.onResume()
        touch()
        go(Route(PAGE))
    }

    fun reload(tab: BrowserTab) {
        val url = tab.error?.url ?: tab.url
        val stopped = tab.error?.stopped == true
        tab.gate.goes(url)
        tab.error = null
        tab.crashed = false
        tab.ended = false
        tab.stuck = false
        tab.loading = true
        val web = tab.web
        when {
            web == null -> wake(tab)
            stopped || web.url == null || web.url == "about:blank" -> web.loadUrl(url)
            else -> web.reload()
        }
    }

    fun stop(tab: BrowserTab) {
        tab.web?.stopLoading()
        tab.loading = false
    }

    /** Ends a page that doesn't respond; it can be loaded again. */
    fun end(tab: BrowserTab) {
        tab.stuck = false
        if (tab.ended) return
        val web = tab.web ?: return
        tab.ended = true
        endedAt = SystemClock.uptimeMillis()
        val ended = WebViewFeature.isFeatureSupported(WebViewFeature.WEB_VIEW_RENDERER_TERMINATE) && WebViewCompat.getWebViewRenderProcess(web)?.terminate() == true
        if (!ended) crashed(web)
    }

    /** One step back in the tab; `false` when it's at its beginning. */
    fun back(tab: BrowserTab): Boolean {
        val web = tab.web
        val error = tab.error
        tab.gate.goes("")
        if (error?.stopped == true && web?.url != null && !tab.blank) {
            tab.error = null
            tab.url = web.url ?: tab.url
            return true
        }
        if (web != null && web.canGoBack()) {
            tab.error = null
            web.goBack()
            return true
        }
        val opener = tabs.firstOrNull { it.id == tab.opener } ?: return false
        close(tab, quiet = true)
        show(opener)
        return true
    }

    fun forward(tab: BrowserTab) {
        tab.gate.goes("")
        tab.error = null
        tab.web?.goForward()
    }

    /** YouTube in Prism Tube, when that was chosen. Returns whether the page isn't to open here. */
    fun tube(url: String, tab: BrowserTab?, private: Boolean): Boolean {
        if (!Addresses.isYouTube(url)) return false
        return when (prefs.youTube) {
            YouTube.Web -> false
            YouTube.Tube -> {
                go(Route("tube", "url" to url))
                true
            }
            YouTube.Ask -> {
                // The page opens; Prism Tube is offered beside it once, and a tap makes it the way from then on.
                prefs.youTube = YouTube.Web
                app.scope.launch {
                    delay(1200)
                    say(t("Prism Tube plays it without the page"), "play", Tone.Neutral, t("Open in Prism Tube")) {
                        prefs.youTube = YouTube.Tube
                        go(Route("tube", "url" to url))
                    }
                }
                false
            }
        }
    }

    // ----- the account --------------------------------------------------------------------------

    /** Whether the ordinary tabs are signed in to YouTube. */
    var signedIn by mutableStateOf(false)
        private set

    /** Whether [signedIn] is an answer already: right after the start of the app it is only a guess. */
    var looked by mutableStateOf(false)
        private set

    suspend fun lookAtAccount() {
        signedIn = withContext(Dispatchers.IO) { Google.signedIn() }
        looked = true
    }

    /** YouTube or Google's sign-in in a tab of its own, always as what it is: a browser of a phone. */
    fun account(url: String) {
        val tab = BrowserTab(UUID.randomUUID().toString(), false, url).apply { account = true }
        tabs.add(tab)
        load(url, private = false, into = tab)
    }

    /** The same from Prism Tube: the page opens over it and Back leads there. One that is open there still is shown as it is. */
    fun account(url: String, nav: Nav) {
        app.scope.launch {
            withTimeoutOrNull(1500) { snapshotFlow { reading }.first { !it } }
            nav.open(Route(PAGE))
            tabs.lastOrNull { it.account && Addresses.samePage(it.url, url) }?.let(::show) ?: account(url)
        }
    }

    /** Whether [tab] was opened from the panel of the account, or from a page that was. */
    fun ofAccount(tab: BrowserTab): Boolean {
        if (tab.account) return tab.url.isEmpty() || Google.owns(tab.host)
        return tabs.firstOrNull { it.id == tab.opener }?.let(::ofAccount) == true
    }

    /** Deletes what Google and YouTube keep in the ordinary tabs; other sites stay as they are. */
    suspend fun signOut() {
        // Their pages would write it all back while it is being deleted.
        for (t in awake) if (!t.private && Google.owns(t.host)) sleep(t)
        Google.forget()
        lookAtAccount()
    }

    // ----- closing ------------------------------------------------------------------------------

    fun close(tab: BrowserTab, quiet: Boolean = false) {
        val at = tabs.indexOf(tab)
        if (at < 0) return
        hush(tab)
        tabs.removeAt(at)
        if (current === tab) {
            val next = tabs.firstOrNull { it.id == tab.opener } ?: tabs.filter { it.private == tab.private }.let { same -> same.getOrNull(minOf(same.lastIndex, tabs.take(at).count { it.private == tab.private })) }
            current = next
            next?.let { wake(it)?.onResume() }
        }
        if (tab.private) {
            // Private tabs promise to be gone, so there is no way back for them.
            val last = tabs.none { it.private }
            if (last) vault.wipe(tab.web)
            sleep(tab, keep = false)
            shots.drop(tab)
        } else {
            sleep(tab)
            if (quiet) shots.drop(tab)
            else undo(t("Tab closed")) {
                tabs.add(at.coerceAtMost(tabs.size), tab)
                if (current == null) current = tab
                touch()
            }
        }
        touch()
    }

    fun closeAll(private: Boolean) {
        val gone = tabs.filter { it.private == private }
        if (gone.isEmpty()) return
        gone.forEach(::hush)
        if (private) vault.wipe(gone.firstNotNullOfOrNull { it.web })
        tabs.removeAll(gone)
        gone.forEach { sleep(it, keep = !private) }
        val was = current
        if (was in gone) current = tabs.filter { it.private == private }.maxByOrNull { it.usedAt }
        if (private) gone.forEach(shots::drop)
        else undo(t("{count} tabs closed", "count" to gone.size)) {
            tabs.addAll(0, gone)
            if (current == null) current = was
            touch()
        }
        touch()
    }

    /** Answers everything the page waits for, so nothing of it hangs. */
    private fun hush(tab: BrowserTab, all: Boolean = true) {
        val over = tab.asks.filter { all || it.ofPage }
        tab.asks.removeAll(over)
        over.forEach { it.no() }
        if (all) tab.full?.let {
            tab.full = null
            runCatching { it.done.onCustomViewHidden() }
        }
    }

    // ----- awake and asleep ---------------------------------------------------------------------

    /** The tab's web view; `null` when the phone has none now (its update runs), [BrowserTab.error] says so. */
    fun wake(tab: BrowserTab): PageView? {
        tab.web?.let { return it }
        val web = try {
            make(tab)
        } catch (e: RuntimeException) {
            Log.e("Prism", "no web view", e)
            tab.error = PageError(Trouble.NoWebView, tab.url)
            tab.loading = false
            return null
        }
        tab.web = web
        tab.blank = true
        tab.crashed = false
        tab.ended = false
        awake = awake + tab
        val state = WebState.read(tab.state)
        if (state == null || web.restoreState(state) == null) {
            if (tab.url.isNotEmpty()) web.loadUrl(tab.url)
        }
        tab.loading = tab.url.isNotEmpty()
        rest(most)
        return web
    }

    /** Leaves at most [count] pages awake, those used last. */
    private fun rest(count: Int) {
        val sleepy = awake.sortedByDescending { if (it === current) Long.MAX_VALUE else it.usedAt }.drop(count)
        for (t in sleepy) if (t !== current && t.full == null && picking?.tab !== t) sleep(t)
    }

    private fun sleep(tab: BrowserTab, keep: Boolean = true) {
        val web = tab.web ?: return
        if (keep) remember(tab)
        tab.web = null
        tab.loading = false
        tab.blank = true
        awake = awake - tab
        dismantle(web)
        tab.frames.clear()
        tab.wide = null
    }

    private fun dismantle(web: PageView) {
        web.onMoved = null
        web.onPushed = null
        web.onPull = null
        web.onPullEnd = null
        web.onTapped = null
        (web.parent as? ViewGroup)?.letGo(web)
        web.stopLoading()
        web.webChromeClient = null
        web.webViewClient = WebViewClient()
        web.setDownloadListener(null)
        web.destroy()
    }

    /** The process of the page ended: its web view can't be used any more. [killed]: the system wanted its memory. */
    fun crashed(web: WebView, killed: Boolean = false) {
        val tab = tabs.firstOrNull { it.web === web }
        if (tab == null) {
            (web as? PageView)?.let(::dismantle)
            return
        }
        hush(tab)
        sleep(tab, keep = false)
        // All pages of the app live in one process. The one that was only taken along loads again:
        // now when it's on the screen, else when it's shown.
        if (tab !== current && !tab.ended) return
        val now = SystemClock.uptimeMillis()
        when {
            tab.ended -> tab.crashed = true
            // Nobody looks at it: it loads again when it is shown.
            !onPage || !app.visible.value -> Unit
            now - endedAt < 5000 || killed && now - shownAt < 5000 -> wake(tab)?.onResume()
            else -> tab.crashed = true
        }
    }

    private var shownAt = -5000L

    private var endedAt = -5000L

    fun activity(a: Activity?) {
        activity = a
        for (t in awake) t.web?.host(a, dark)
    }

    /** The app's look changed; pages that ask for it hear it. */
    fun look(dark: Boolean) {
        if (this.dark == dark) return
        this.dark = dark
        restyle()
    }

    /** Text size and dark pages for all open pages. */
    fun restyle() {
        for (t in awake) t.web?.let {
            it.host(activity, dark)
            style(it)
            it.dispatchConfigurationChanged(it.resources.configuration)
        }
    }

    private fun style(web: WebView) {
        val s = web.settings
        s.textZoom = (100 * web.resources.configuration.fontScale * prefs.textSize / 100).toInt()
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) WebSettingsCompat.setAlgorithmicDarkeningAllowed(s, prefs.darkPages)
    }

    val canDarken: Boolean get() = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING) }.getOrDefault(false)

    /** Whether frames can talk to the app; without it only the page itself is looked through. */
    val hasScript: Boolean by lazy {
        WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) && WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
    }

    @Suppress("SetJavaScriptEnabled")
    private fun make(tab: BrowserTab): PageView {
        val web = PageView(MutableContextWrapper(PageView.themed(app, dark)))
        // Before anything else touches the web view, or it stays in the storage of normal tabs.
        if (tab.private) WebViewCompat.setProfile(web, vault.open().name)
        watchWorkers(tab.private)
        web.host(activity, dark)
        web.layoutParams = ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        web.overScrollMode = android.view.View.OVER_SCROLL_NEVER
        web.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            useWideViewPort = true
            loadWithOverviewMode = true
            setSupportZoom(true)
            builtInZoomControls = true
            displayZoomControls = false
            // Whether a window may open is decided in PageChrome, where it can also be said.
            setSupportMultipleWindows(true)
            javaScriptCanOpenWindowsAutomatically = true
            allowFileAccess = false
            allowContentAccess = false
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            mediaPlaybackRequiresUserGesture = true
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.SAFE_BROWSING_ENABLE)) WebSettingsCompat.setSafeBrowsingEnabled(web.settings, true)
        style(web)
        if (hasScript) {
            WebViewCompat.addWebMessageListener(web, PageScript.BRIDGE, setOf("*")) { _, message, origin, main, frame ->
                message.data?.let { catcher.heard(tab, it, origin.toString(), main, frame) }
            }
            WebViewCompat.addDocumentStartJavaScript(web, PageScript.START, setOf("*"))
        }
        else web.onTapped = tab.gate::tapped
        disguise(tab, web)
        web.webViewClient = PageClient(this, tab)
        web.webChromeClient = PageChrome(this, tab)
        web.setDownloadListener { url, _, disposition, mime, size ->
            catcher.offered(tab, url, disposition, mime, size.takeIf { it > 0 }?.toULong())
        }
        web.setFindListener { at, count, done -> tab.finding = tab.finding?.copy(at = at, count = count, done = done) }
        web.setOnLongClickListener { hold(tab, web) }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_VIEW_RENDERER_CLIENT_BASIC_USAGE)) {
            WebViewCompat.setWebViewRenderProcessClient(web, object : WebViewRenderProcessClient() {
                override fun onRenderProcessUnresponsive(view: WebView, renderer: WebViewRenderProcess?) {
                    tab.stuck = true
                }

                override fun onRenderProcessResponsive(view: WebView, renderer: WebViewRenderProcess?) {
                    tab.stuck = false
                }
            })
        }
        return web
    }

    // ----- desktop version ----------------------------------------------------------------------

    fun desktop(tab: BrowserTab, on: Boolean) {
        tab.desktop = on
        touch()
        val web = tab.web ?: return
        disguise(tab, web)
        val url = tab.url
        tab.loading = true
        // The address of the phone version would bring the phone version again.
        // (And a plain reload would keep the zoom of the other version.)
        web.loadUrl(if (on) Addresses.forDesktop(url) else url)
    }

    /** The page is told that a computer asks, and laid out for the width of its window. */
    private fun disguise(tab: BrowserTab, web: WebView) {
        val s = web.settings
        val metadata = WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)
        if (tab.desktop) {
            s.userAgentString = desktopAgent(agent)
            if (metadata) WebSettingsCompat.setUserAgentMetadata(
                s, UserAgentMetadata.Builder(WebSettingsCompat.getUserAgentMetadata(s)).setMobile(false).setPlatform("Linux").setPlatformVersion("").setModel("").build(),
            )
            if (hasScript && tab.wide == null) tab.wide = WebViewCompat.addDocumentStartJavaScript(web, PageScript.WIDE, setOf("*"))
        } else {
            s.userAgentString = null
            tab.wide?.remove()
            tab.wide = null
        }
    }

    // ----- requests -----------------------------------------------------------------------------

    private val workers = HashSet<Boolean>()

    /** Videos that play through a page's service worker don't go through its web view. */
    private fun watchWorkers(private: Boolean) {
        val controller = if (private) vault.open().serviceWorkerController else if (workers.add(false)) ServiceWorkerController.getInstance() else return
        controller.setServiceWorkerClient(object : ServiceWorkerClient() {
            override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse? = runCatching {
                val from = request.requestHeaders.entries.firstOrNull { it.key.equals("Referer", true) }?.value
                val open = awake.filter { it.private == private }
                val tab = open.firstOrNull { from != null && Addresses.host(it.pageUrl) == Addresses.host(from) } ?: open.maxByOrNull { it.usedAt }
                tab?.let { asked(it, request) }
            }.getOrNull()
        })
    }

    /** Every request of a page, on the web view's own thread: ads are stopped, videos remembered. */
    fun asked(tab: BrowserTab, request: WebResourceRequest): WebResourceResponse? {
        val url = request.url.toString()
        val now = SystemClock.uptimeMillis()
        if (request.isForMainFrame) {
            tab.askedAt = now
            tab.pending = true
        } else if (blocksAds && app.core.now?.isAd(url, tab.pageUrl) == true) {
            return WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))
        }
        if (PageLinks.played(url) && tab.links.add(PageLink(url, null, PageLinks.REQUEST, null, null, null), now)) app.scope.launch { count(tab) }
        return null
    }

    /** Sorts what the page has, soon: news come in bursts. */
    fun count(tab: BrowserTab) {
        if (counting[tab.id]?.isActive == true) return
        counting[tab.id] = app.scope.launch {
            delay(350)
            val url = tab.url
            val title = tab.title
            val links = tab.links.list()
            counting.remove(tab.id)
            val all = runCatching { app.core.call { it.pageFinds(url, title, links) } }.getOrNull()?.let { worth(it, url) } ?: return@launch
            val parts = PageLinks.qualities(links.map { it.url }.filter { l -> all.any { it.kind == FindKind.STREAM && it.url == l } })
            // On a video's own page, what its player asks for is that video once more.
            val asked = if (all.none { it.kind == FindKind.VIDEO_PAGE }) emptySet() else links.filter { it.tag == PageLinks.REQUEST }.mapTo(HashSet()) { it.url }
            val some = all.map { if (it.url.startsWith("magnet:", true)) it.copy(name = torrentName(it.url), label = null) else it }.filter { it.url !in parts && !(it.url in asked && (it.kind == FindKind.VIDEO || it.kind == FindKind.AUDIO)) }
            if (tab.url != url) return@launch
            // What the page before played, only as long as there is nothing else.
            val fresh = tab.kept.fresh(some)
            val finds = if (counted(fresh).isEmpty()) some else fresh
            if (finds.size < some.size) tab.links.drop(some.filter { it !in fresh }.mapTo(HashSet()) { it.url })
            // A link to a video isn't playing; "Download video" is only for what is.
            val linked = links.filter { it.tag == "a" }.mapTo(HashSet()) { it.url }
            val video = finds.firstOrNull { it.kind == FindKind.VIDEO_PAGE || it.kind == FindKind.STREAM || it.kind == FindKind.VIDEO && it.url !in linked }
            val now = SystemClock.uptimeMillis()
            tab.found = tab.kept.take(Addresses.page(url), tab.found, Found(finds, video), now, sure = Addresses.isYouTube(url))
            tab.kept.settle()
            // The words come back together with what they are about, not over what is just going away.
            if (!tab.kept.late && subject(tab.found) != null) tab.words.page(Addresses.page(url), tab.web?.scrollY ?: 0, now, tab.web?.touchedAt ?: 0)
            delay(tab.kept.waits(now)?.coerceAtLeast(0) ?: return@launch)
            count(tab)
        }
    }

    /** Asks an old web view what the page has. */
    fun lookThrough(tab: BrowserTab) {
        if (hasScript || tab.host == Google.SIGN_IN_HOST) return
        tab.web?.evaluateJavascript(PageScript.ASK) { answer ->
            runCatching {
                val now = SystemClock.uptimeMillis()
                val text = org.json.JSONTokener(answer).nextValue() as? String ?: return@runCatching
                // Not `any`: every link has to be added.
                if (PageScript.links(org.json.JSONArray(text)).count { tab.links.add(it, now) } > 0) count(tab)
            }
        }
    }

    // ----- what the page says -------------------------------------------------------------------

    /** A page begins to show. */
    fun began(tab: BrowserTab, url: String) {
        if (tab.gate.began()) catcher.left(tab)
        tab.pending = false
        tab.links.forget(tab.askedAt)
        // The new page may have spoken already.
        tab.frames.removeAll { it.at < tab.askedAt }
        hush(tab, all = false)
        tab.guard.reset()
        tab.found = Found()
        tab.kept.reset()
        tab.finding = null
        tab.icon = null
        tab.crashed = false
        tab.ended = false
        tab.stuck = false
        tab.loading = true
        if (url != "about:blank" || tab.url.isEmpty()) moved(tab, url)
    }

    /** The page's address changed, also without a new page. */
    fun moved(tab: BrowserTab, url: String) {
        tab.kept.page(Addresses.page(url), tab.found, SystemClock.uptimeMillis())
        if (tab.url != url) {
            tab.url = url
            tab.pageUrl = url
            count(tab)
        }
        tab.pageUrl = url
        tab.canBack = tab.web?.canGoBack() == true
        tab.canForward = tab.web?.canGoForward() == true
        tab.changed = true
        touch()
    }

    fun ended(tab: BrowserTab) {
        tab.loading = false
        tab.canBack = tab.web?.canGoBack() == true
        tab.canForward = tab.web?.canGoForward() == true
        count(tab)
        lookThrough(tab)
        visited(tab)
        // Prism Tube says what the account is for only to who has just signed in, and says it at once.
        if (!tab.private && Google.owns(tab.host)) app.scope.launch { lookAtAccount() }
        tab.changed = true
        touch()
    }

    private var noting: Job? = null

    /** Writes the page to the history once its title is known. */
    fun visited(tab: BrowserTab) {
        if (tab.private || tab.error != null || !Addresses.isWeb(tab.url)) return
        val url = tab.url
        noting?.cancel()
        noting = app.scope.launch {
            delay(600)
            val key = url + "\n" + tab.title
            if (tab.url != url || tab.visited == key || tab.error != null) return@launch
            // The same page with a better title is the same visit; the core joins them.
            tab.visited = key
            app.core.told { it.browserVisited(url, tab.title, false) }
        }
    }

    // ----- saving -------------------------------------------------------------------------------

    /** Tabs changed: they are saved soon, and right away when the app leaves the screen. */
    fun touch() {
        saving?.cancel()
        saving = app.scope.launch {
            delay(1200)
            save()
        }
    }

    private suspend fun save() {
        for (t in awake) if (!t.private && t.changed) remember(t)
        val open = tabs.filter { !it.private && Addresses.isWeb(it.url) }.map { it.toCore() }
        app.core.told { it.browserSaveTabs(open) }
    }

    private fun remember(tab: BrowserTab) {
        val web = tab.web ?: return
        tab.changed = false
        val b = Bundle()
        runCatching {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.SAVE_STATE)) WebViewCompat.saveState(web, b, WebState.LONGEST / 2, true) else web.saveState(b)
        }
        tab.state = WebState.write(b)
    }

    private fun shown() {
        away = false
        shownAt = SystemClock.uptimeMillis()
        if (onPage) current?.let { if (it.crashed) it.web else wake(it) }?.apply {
            resumeTimers()
            onResume()
        }
        // Another app may have changed the system's font or look meanwhile.
        for (t in awake) t.web?.let(::style)
    }

    private fun hidden() {
        saving?.cancel()
        app.scope.launch { save() }
        CookieManager.getInstance().flush()
        if (settings?.closePrivate == true && !away) closeAll(true)
        // Scripts of pages would run on in the background while Prism downloads there.
        current?.web?.apply {
            onPause()
            pauseTimers()
        }
    }

    /** The process ended with private tabs open: what they left goes now. */
    private fun sweep() {
        if (prefs.leftovers) app.scope.launch {
            delay(1500)
            runCatching { vault.sweep() }.onFailure { Log.w("Prism", "private storage can't be deleted now", it) }
        }
    }

    // ----- clearing -----------------------------------------------------------------------------

    /**
     * Deletes what normal tabs keep on the phone. [since] is for the history (0 = all of it);
     * cookies and caches have no times, they go whole.
     */
    suspend fun clear(history: Boolean, since: Long, sites: Boolean, cache: Boolean) {
        if (history) {
            app.core.call { it.clearBrowserHistory(since) }
            tabs.filter { !it.private && it.web == null }.forEach { it.visited = null }
        }
        if (sites) {
            CookieManager.getInstance().removeAllCookies(null)
            CookieManager.getInstance().flush()
            GeolocationPermissions.getInstance().clearAll()
            PrivateStore.clear(WebStorage.getInstance()) {}
            permits.clear()
            lookAtAccount()
        }
        if (sites || cache) {
            val any = awake.firstOrNull { !it.private }?.web
            if (any != null) any.clearCache(true) else runCatching {
                WebView(app).apply {
                    clearCache(true)
                    destroy()
                }
            }
            shots.clear()
        }
        cleared++
        lists()
    }

    // ----- permissions of sites -----------------------------------------------------------------

    /** What sites were let to use or not, until the app ends. */
    private val permits = HashMap<Triple<String, Boolean, Site>, Boolean>()

    /** Asks the user, then the system, whether the site may use [what]. */
    fun permit(tab: BrowserTab, origin: String, what: Set<Site>, answer: (Boolean) -> Unit) {
        val known = what.map { permits[Triple(origin, tab.private, it)] }
        if (known.any { it == false }) return answer(false)
        if (known.all { it == true }) return system(what, answer)
        // Nobody sees the question of a page that isn't on the screen.
        if (tab !== current || !tab.guard.next()) return answer(false)
        tab.asks += PageAsk.Permit(Addresses.host(origin).ifEmpty { origin }, what) { yes ->
            what.forEach { permits[Triple(origin, tab.private, it)] = yes }
            if (yes) system(what, answer) else answer(false)
        }
    }

    /** Only the system's question, for a picture that the user takes. */
    fun camera(answer: (Boolean) -> Unit) = system(setOf(Site.Camera), answer)

    private fun system(what: Set<Site>, answer: (Boolean) -> Unit) {
        val needed = what.flatMap(::needs).filter { app.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (needed.isEmpty()) return answer(true)
        if (needed.any { it !in declared }) {
            Log.w("Prism", "the app doesn't declare $needed")
            return answer(false)
        }
        systemAsk = SystemAsk(needed) { granted ->
            if (!granted) say(t("The system doesn't let Prism use it. You can allow it in the app's settings."), "warning", Tone.Warning)
            answer(granted)
        }
    }

    /** Permissions of the app itself; what isn't among them can't even be asked for. */
    private val declared: Set<String> by lazy {
        app.packageManager.getPackageInfo(app.packageName, PackageManager.GET_PERMISSIONS).requestedPermissions?.toSet().orEmpty()
    }

    fun able(what: Site) = needs(what).all { it in declared }

    // ----- messages -----------------------------------------------------------------------------

    private var hosts = 0

    /** A screen that shows [messages] itself, over what it has at the bottom, came or went. */
    fun tells(there: Boolean) {
        hosts += if (there) 1 else -1
    }

    private val saying get() = if (hosts > 0) messages else app.messages

    fun say(text: String, icon: String = "check", tone: Tone = Tone.Success, action: String? = null, onAction: (() -> Unit)? = null) =
        saying.toast(text, icon, tone, action, onAction)

    fun undo(text: String, onUndo: () -> Unit) = saying.undo(text, onUndo)

    fun problem(p: Problem, retry: (() -> Unit)? = null) = saying.problem(if (retry == null) p.copy(fix = Fix.NONE) else p.copy(fix = Fix.RETRY)) { retry?.invoke() }

    companion object {
        /** The screen with a page. */
        const val PAGE = "browser.page"

        /** So many of the last pages the main page can show. */
        private const val RECENT = 12

        private var one by mutableStateOf<Browser?>(null)

        /** The one there is already, if any. */
        val now: Browser? get() = one

        /** Only from the main thread. */
        fun of(app: PrismApp): Browser = one ?: Browser(app).also { one = it }

        /** The app begins anew while its process lives on (a download runs): the browser shows its ordinary main page. */
        fun anew() {
            one?.apply {
                doors.clear()
                startPrivate = false
            }
        }

        /** What a browser on a computer says about itself, with this web view's version. */
        fun desktopAgent(agent: String): String {
            val version = Regex("Chrome/(\\d+)").find(agent)?.groupValues?.get(1) ?: "133"
            return "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/$version.0.0.0 Safari/537.36"
        }

        private fun needs(what: Site): List<String> = when (what) {
            Site.Camera -> listOf(android.Manifest.permission.CAMERA)
            Site.Microphone -> listOf(android.Manifest.permission.RECORD_AUDIO)
            Site.Location -> listOf(android.Manifest.permission.ACCESS_COARSE_LOCATION, android.Manifest.permission.ACCESS_FINE_LOCATION)
            Site.Protected -> emptyList()
        }
    }
}
