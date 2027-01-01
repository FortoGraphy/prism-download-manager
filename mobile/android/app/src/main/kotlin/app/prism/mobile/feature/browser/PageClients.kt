package app.prism.mobile.feature.browser

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.http.SslError
import android.os.Message
import android.view.View
import android.webkit.ConsoleMessage
import android.webkit.GeolocationPermissions
import android.webkit.HttpAuthHandler
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SafeBrowsingResponse
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.core.graphics.createBitmap
import app.prism.mobile.format.Tone
import app.prism.mobile.i18n.t
import java.util.UUID

/** Files a page wants from the phone. */
internal class Picking(val tab: BrowserTab, val params: WebChromeClient.FileChooserParams, private val callback: ValueCallback<Array<Uri>>) {
    /** The system's picker is already open: a rotation must not open another. */
    var open = false
    private var over = false

    /** Also `null` has to be told, or the page never lets choose again. */
    fun answer(files: Array<Uri>?) {
        if (over) return
        over = true
        callback.onReceiveValue(files)
    }
}

/** What happens to a page: where it goes, how it loads and why it doesn't. */
internal class PageClient(private val b: Browser, private val tab: BrowserTab) : WebViewClient() {
    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? =
        // Runs beside the main thread; an exception here would end the app.
        runCatching { b.asked(tab, request) }.getOrNull()

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val url = request.url.toString()
        val scheme = Addresses.scheme(url)
        if (scheme in INSIDE) return false
        if (!Addresses.isWeb(url)) {
            // Frames (mostly ads) don't get to other apps by themselves.
            if (request.isForMainFrame || request.hasGesture()) b.catcher.outside(tab, url, request.hasGesture())
            return true
        }
        if (!request.isForMainFrame) return false
        if (request.isRedirect) tab.gate.redirected(url)
        if (tab.letThrough == url) {
            tab.letThrough = null
            return false
        }
        // On YouTube itself the user is already where they wanted to be.
        if (!Addresses.isYouTube(tab.url) && !b.ofAccount(tab) && b.tube(url, null, tab.private)) return true
        if (b.app.core.now?.takesOver(url, tab.url, null, null) == true) {
            b.catcher.caught(tab, url)
            return true
        }
        return false
    }

    override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
        pages++
        asking = false
        b.began(tab, url)
    }

    /** The error the server answered this page with. Most sites have a page of their own for it. */
    private var refused: Pair<Int, String>? = null
    private var pages = 0
    private var asking = false

    override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, errorResponse: WebResourceResponse) {
        if (request.isForMainFrame) refused = errorResponse.statusCode to request.url.toString()
    }

    override fun onPageCommitVisible(view: WebView, url: String) {
        if (!answered(view)) tab.drawn()
    }

    /**
     * Whether it has to be looked at first: when nothing came with an error, the web view puts there
     * a page of the system, in English and with a robot. Until the page says what it is, it isn't shown.
     */
    private fun answered(view: WebView): Boolean {
        val (code, url) = refused ?: return false
        if (asking) return true
        asking = true
        val page = pages
        view.evaluateJavascript("location.protocol") { said ->
            // Another page has begun since.
            if (page != pages) return@evaluateJavascript
            asking = false
            refused = null
            if (tab.error != null) return@evaluateJavascript
            if (said == "\"chrome-error:\"") tab.failed(PageError(trouble(code), url, code = code)) else tab.drawn()
        }
        return true
    }

    override fun onPageFinished(view: WebView, url: String) {
        tab.pending = false
        answered(view)
        b.ended(tab)
    }

    override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
        // A page that changes its address without loading: what its last view played is over.
        if (!tab.pending && !Addresses.samePage(url, tab.url) && !tab.loading) tab.links.turn(android.os.SystemClock.uptimeMillis())
        b.moved(tab, url)
        if (!tab.loading) b.visited(tab)
    }

    override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
        if (!request.isForMainFrame) return
        fail(kind(error.errorCode), request.url.toString(), stopped = false)
    }

    private fun kind(code: Int): Trouble = when {
        !online() -> Trouble.Offline
        code == ERROR_HOST_LOOKUP -> Trouble.NoServer
        code == ERROR_CONNECT || code == ERROR_IO -> Trouble.Refused
        code == ERROR_TIMEOUT -> Trouble.Slow
        code == ERROR_REDIRECT_LOOP -> Trouble.Circle
        code == ERROR_FAILED_SSL_HANDSHAKE -> Trouble.Certificate
        code == ERROR_UNSAFE_RESOURCE -> Trouble.Dangerous
        else -> Trouble.Other
    }

    private fun online(): Boolean {
        val c = b.app.getSystemService(ConnectivityManager::class.java)
        return c.getNetworkCapabilities(c.activeNetwork)?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true
    }

    private fun fail(kind: Trouble, url: String, stopped: Boolean) {
        tab.failed(PageError(kind, url, stopped))
    }

    /** A wrong certificate stops the page, and there is no way around: somebody may be in between. */
    @SuppressLint("WebViewClientOnReceivedSslError")
    override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
        handler.cancel()
        // Of a picture or a script only that part is missing.
        if (tab.pending || Addresses.samePage(error.url, tab.url)) fail(Trouble.Certificate, error.url, stopped = true)
    }

    override fun onSafeBrowsingHit(view: WebView, request: WebResourceRequest, threatType: Int, callback: SafeBrowsingResponse) {
        callback.backToSafety(false)
        if (request.isForMainFrame) fail(Trouble.Dangerous, request.url.toString(), stopped = true)
    }

    private var asked: String? = null

    override fun onReceivedHttpAuthRequest(view: WebView, handler: HttpAuthHandler, host: String, realm: String?) {
        if (tab !== b.current) return handler.cancel()
        // The same question again means that the password wasn't right.
        val key = "$host/$realm"
        val again = asked == key && !handler.useHttpAuthUsernamePassword()
        asked = key
        tab.asks += PageAsk.SignIn(host, realm.orEmpty(), again) { user, password -> if (user == null) handler.cancel() else handler.proceed(user, password) }
    }

    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        b.crashed(view, killed = !detail.didCrash())
        return true
    }

    private companion object {
        val INSIDE = setOf("about", "data", "blob", "javascript")
    }
}

/** What a page wants from its surroundings: windows, questions, files, the whole screen. */
internal class PageChrome(private val b: Browser, private val tab: BrowserTab) : WebChromeClient() {
    private val host get() = tab.host

    override fun onProgressChanged(view: WebView, newProgress: Int) {
        tab.progress = newProgress
        if (newProgress >= 100) tab.loading = false
    }

    override fun onReceivedTitle(view: WebView, title: String?) {
        if (tab.error != null) return
        tab.title = title.orEmpty().trim().take(300)
        b.count(tab)
        b.visited(tab)
        b.touch()
    }

    override fun onReceivedIcon(view: WebView, icon: Bitmap) {
        tab.icon = icon
        if (!tab.private) b.shots.keepIcon(host, icon)
    }

    override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, resultMsg: Message): Boolean {
        val site = Addresses.origin(tab.url)
        if (!isUserGesture && b.settings?.blockPopups != false && site !in allowed) {
            b.say(t("{site} wanted to open a window", "site" to host), "shield", Tone.Neutral, t("Allow here")) { allowed += site }
            return false
        }
        val new = BrowserTab(UUID.randomUUID().toString(), tab.private, "", desktop = tab.desktop, opener = tab.id, gate = tab.gate)
        b.tabs.add(b.tabs.indexOf(tab) + 1, new)
        b.show(new)
        val web = new.web ?: return false
        new.loading = true
        (resultMsg.obj as WebView.WebViewTransport).webView = web
        resultMsg.sendToTarget()
        return true
    }

    override fun onCloseWindow(window: WebView) {
        // Only windows that a page opened; it can't close what the user opened.
        if (tab.opener != null) b.close(tab, quiet = true)
    }

    // ----- dialogs of the page --------------------------------------------------------------------

    private fun ask(text: String?, kind: PageAsk.Script.Kind, start: String, result: JsResult): Boolean {
        if (tab !== b.current || !b.onPage || !tab.guard.next()) {
            result.cancel()
            // It would only heat the phone, and no button of the page would work.
            if (tab.guard.loops(android.os.SystemClock.uptimeMillis())) b.end(tab)
            return true
        }
        tab.asks += PageAsk.Script(host, text.orEmpty().take(2_000), kind, start, tab.guard.tiring) { yes, answer ->
            when {
                !yes -> result.cancel()
                result is JsPromptResult -> result.confirm(answer.orEmpty())
                else -> result.confirm()
            }
        }
        return true
    }

    override fun onJsAlert(view: WebView, url: String?, message: String?, result: JsResult) = ask(message, PageAsk.Script.Kind.Alert, "", result)
    override fun onJsConfirm(view: WebView, url: String?, message: String?, result: JsResult) = ask(message, PageAsk.Script.Kind.Confirm, "", result)
    override fun onJsPrompt(view: WebView, url: String?, message: String?, defaultValue: String?, result: JsPromptResult) =
        ask(message, PageAsk.Script.Kind.Prompt, defaultValue.orEmpty(), result)

    override fun onJsBeforeUnload(view: WebView, url: String?, message: String?, result: JsResult): Boolean {
        if (tab !== b.current || !b.onPage || !tab.guard.next()) result.confirm()
        else tab.asks += PageAsk.Leave(host) { yes -> if (yes) result.confirm() else result.cancel() }
        return true
    }

    // ----- permissions ----------------------------------------------------------------------------

    override fun onPermissionRequest(request: PermissionRequest) {
        val wanted = request.resources.mapNotNull { r -> SITES[r]?.let { it to r } }.filter { b.able(it.first) }
        if (wanted.isEmpty()) return request.deny()
        // A site whose videos Prism downloads has them without a lock too, and gives those when the
        // locked ones can't play. So there is nothing to ask about.
        if (wanted.all { it.first == Site.Protected } && b.app.core.now?.isVideoPage(tab.url) == true) return request.deny()
        waiting = request
        b.permit(tab, Addresses.origin(request.origin.toString()), wanted.map { it.first }.toSet()) { yes ->
            waiting = null
            if (yes) request.grant(wanted.map { it.second }.toTypedArray()) else request.deny()
        }
    }

    private var waiting: PermissionRequest? = null

    override fun onPermissionRequestCanceled(request: PermissionRequest) {
        if (waiting == request) tab.asks.removeAll { it is PageAsk.Permit }
        waiting = null
    }

    override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
        if (!b.able(Site.Location)) return callback.invoke(origin, false, false)
        b.permit(tab, Addresses.origin(origin), setOf(Site.Location)) { yes -> callback.invoke(origin, yes, false) }
    }

    override fun onGeolocationPermissionsHidePrompt() {
        tab.asks.removeAll { it is PageAsk.Permit && it.what == setOf(Site.Location) }
    }

    // ----- files and the screen -------------------------------------------------------------------

    override fun onShowFileChooser(webView: WebView, filePathCallback: ValueCallback<Array<Uri>>, fileChooserParams: FileChooserParams): Boolean {
        b.picking?.answer(null)
        b.picking = Picking(tab, fileChooserParams, filePathCallback)
        return true
    }

    override fun onShowCustomView(view: View, callback: CustomViewCallback) {
        if (tab !== b.current) return callback.onCustomViewHidden()
        tab.full?.done?.onCustomViewHidden()
        tab.fullWide = false
        tab.full = FullVideo(view, callback)
    }

    override fun onHideCustomView() {
        tab.full = null
    }

    /** Without it the web view draws a grey play button over videos that don't have a picture. */
    override fun getDefaultVideoPoster(): Bitmap = createBitmap(1, 1)

    /** Pages write anything there; the system's log isn't the place for it. */
    override fun onConsoleMessage(consoleMessage: ConsoleMessage): Boolean = true

    private companion object {
        /** Sites that may open windows by themselves, until the app ends. */
        val allowed = HashSet<String>()
        val SITES = mapOf(
            PermissionRequest.RESOURCE_VIDEO_CAPTURE to Site.Camera, PermissionRequest.RESOURCE_AUDIO_CAPTURE to Site.Microphone,
            PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID to Site.Protected,
        )
    }
}
