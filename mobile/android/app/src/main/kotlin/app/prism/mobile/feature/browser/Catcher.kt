package app.prism.mobile.feature.browser

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.util.Base64
import android.util.Log
import android.webkit.CookieManager
import android.webkit.MimeTypeMap
import android.webkit.URLUtil
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.JavaScriptReplyProxy
import app.prism.mobile.components.fixable
import app.prism.mobile.components.openSettings
import app.prism.mobile.core.ffi.Capture
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.MobileDataQuestion
import app.prism.mobile.feature.downloads.How
import app.prism.mobile.feature.downloads.Slip
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.CaptureAnswer
import app.prism.mobile.core.ffi.Conflict
import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.PageFind
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.WebSession
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.change
import app.prism.mobile.feature.downloads.torrentName
import app.prism.mobile.format.Tone
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.Route
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** The sheet with the core's question about a file of a page. */
internal const val ANSWER = "browser.answer"

/** The sheet "Download this file?". */
internal const val OFFER = "browser.offer"

/**
 * A question of the core that [ANSWER] shows, with the sign-in of the page it came from. With a
 * [gate] the page began it, not the user: closed, it isn't asked again by itself.
 */
internal class Asking(val ask: Ask, val session: WebSession, val gate: Gate? = null)

private const val TORRENT = "application/x-bittorrent"

/** A magnet, or an address that ends with a `.torrent`. */
internal fun isTorrent(url: String) = url.startsWith("magnet:", true) || url.substringBefore('?').substringBefore('#').endsWith(".torrent", true)

/** Gives what a page offers to the core, or to another app. */
internal class Catcher(private val b: Browser) {
    var asking by mutableStateOf<Asking?>(null)

    private val app get() = b.app
    private val taken = HashMap<String, Long>()

    /** What was asked for on pages: its address and the download it became; "" while the core looks. */
    val begun = mutableStateMapOf<String, String>()
    private val slips get() = app.slips

    /** The same tap reported twice (a link and then its download) is one download. */
    private fun once(url: String): Boolean {
        val now = SystemClock.uptimeMillis()
        taken.values.removeAll { now - it > 3000 }
        return taken.put(url, now) == null
    }

    /**
     * The page's sign-in for [url]. Whether it may be used, the core knows from the settings. The one
     * for YouTube stays in the browser: its videos are downloaded without an account.
     */
    fun session(tab: BrowserTab?, url: String): WebSession {
        val jar = if (tab?.private == true) b.vault.cookies else CookieManager.getInstance()
        val agent = tab?.web?.settings?.userAgentString
        return WebSession(if (Addresses.isYouTube(url)) null else runCatching { jar?.getCookie(url) }.getOrNull(), agent, tab?.url?.takeIf(Addresses::isWeb), tab?.private == true)
    }

    // ----- what pages offer -----------------------------------------------------------------------

    /** What pages want to give: nothing of it is downloaded before the user says yes. */
    val offers = Offers()

    /** The core asks a server about a file of an [Offer]. */
    private class Look(val offer: Offer, val file: Offered, val tab: BrowserTab, val session: WebSession, val link: Boolean, val html: Boolean)

    private val looks = HashMap<String, Look>()

    /** Answers that came before the core gave their question a number. */
    private val early = HashMap<String, Capture>()
    private var looking = 0

    init {
        app.scope.launch {
            app.store.events.collect { e ->
                if (e !is Event.CaptureUpdated) return@collect
                if (e.capture.id in looks) said(e.capture) else if (looking > 0) early[e.capture.id] = e.capture
            }
        }
    }

    /** A link to a file was tapped, or the page goes to one by itself: Prism asks instead of opening it. */
    fun caught(tab: BrowserTab, url: String) = offer(tab, url, link = true)

    /** The web view can't show it, it's a file. */
    fun offered(tab: BrowserTab, url: String, disposition: String?, mime: String?, size: ULong?) {
        tab.loading = false
        tab.pending = false
        when (Addresses.scheme(url)) {
            "blob", "data" -> made(tab, url, disposition, mime)
            "http", "https" -> {
                val name = URLUtil.guessFileName(url, disposition, mime)
                offer(tab, url, name, size, torrent = isTorrent(url) || mime == TORRENT || name.endsWith(".torrent", true), html = mime?.startsWith("text/html") == true)
            }
        }
        if (!bare(tab)) tab.web?.url?.let { if (tab.url != it) tab.url = it }
    }

    /** A window or a tab opened only for a file has nothing to show and closes. */
    private fun bare(tab: BrowserTab): Boolean {
        val web = tab.web
        val nothing = tab.blank && (web?.url == null || web.copyBackForwardList().size == 0)
        if (!tab.fresh && !nothing || tab !in b.tabs) return false
        val shown = b.current === tab
        b.close(tab, quiet = true)
        // An address typed on the start page leads back there, not to some other open page.
        if (shown && tab.opener == null) b.go(Route("browser"))
        return true
    }

    /** A picture the user held: also one that is written in the page itself. */
    fun picture(tab: BrowserTab, url: String) {
        if (Addresses.isWeb(url)) take(tab, url, again = true) else made(tab, url, null, null, picked = true)
    }

    /**
     * Puts a file of a page into the question about that page, and asks its server for the name
     * and the size meanwhile.
     *
     * @param link Its server wasn't asked yet: when there's a page and no file, the page opens.
     */
    private fun offer(tab: BrowserTab, url: String, name: String? = null, size: ULong? = null, link: Boolean = false, torrent: Boolean = isTorrent(url), html: Boolean = false) {
        if (!once(url)) return
        val session = session(tab, url)
        val named = if (url.startsWith("magnet:", true)) torrentName(url) else name ?: Addresses.fileName(url)
        val file = Offered(url, named, size, Addresses.host(url).ifEmpty { tab.host }, torrent = torrent)
        app.scope.launch {
            val offer = if (tab.gate.heard(url)) offers.add(tab.gate, tab, file) else null
            if (offer == null || file !in offer.files) {
                if (link) bare(tab)
                return@launch
            }
            if (torrent) {
                if (link) bare(tab)
                // More of them can come with one tap.
                delay(250)
                offer.ready = true
                return@launch
            }
            file.asking = true
            if (link) {
                tab.progress = 15
                tab.loading = true
            }
            // A server that answers soon is waited for, so the question comes whole; a page never shows as a file.
            launch {
                delay(450)
                offer.ready = true
            }
            looking++
            try {
                val c = app.core.call { it.captureOpen(url, session) }
                looks[c.id] = Look(offer, file, tab, session, link, html)
                file.capture = c
                said(early[c.id] ?: c)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.i("Prism", "a file of a page can't be asked for", e)
                file.asking = false
                file.wrong = NOT_GIVEN
                offer.ready = true
            } finally {
                if (--looking == 0) early.clear()
                if (link) tab.loading = false
            }
        }
    }

    /** What the server said about a file of a page. */
    private fun said(c: Capture) {
        val l = looks[c.id] ?: return
        val f = l.file
        f.capture = c
        f.asking = c.probing
        if (c.probing) return
        if (l.link) l.tab.loading = false
        val page = c.problem == null && !l.html && c.mime?.startsWith("text/html") == true
        // What a form answers with can't be asked for again: its own name and size stay.
        if (!page && c.fileName.isNotEmpty()) f.name = c.fileName
        if (!page && c.size != null) f.size = c.size
        when {
            page && l.link && l.tab in b.tabs -> {
                offers.without(l.offer, f)
                forget(f)
                l.tab.letThrough = f.url
                l.tab.loading = true
                b.wake(l.tab)?.loadUrl(f.url)
                return
            }
            page -> f.wrong = PAGE_CAME
            c.isTorrent || c.mime == TORRENT || c.fileName.endsWith(".torrent", true) -> {
                // What is inside is the question, not the small file about it.
                forget(f)
                f.torrent = true
            }
        }
        if (l.link) bare(l.tab)
        if (l.offer.files.none { it.asking }) l.offer.ready = true
    }

    private fun forget(f: Offered) {
        val id = f.capture?.id ?: return
        looks.remove(id)
        app.actions.run { it.captureCancel(id) }
    }

    /** Its server is asked once more. */
    fun again(f: Offered) {
        val id = f.capture?.id ?: return
        f.asking = true
        app.actions.run { it.captureRetry(id) }
    }

    /** Shows a question that waited: what is in a torrent is one of its own. */
    fun show(offer: Offer) {
        val f = offer.files.singleOrNull()
        val c = f?.capture
        val session = c?.let { looks[it.id]?.session }
        when {
            f != null && offer.torrent -> {
                offers.take(offer)
                // The core reads it with the page's sign-in and shows what is inside.
                take(offer.tab, f.url, again = true, gate = offer.gate)
            }
            // The user wants to see everything about each file; the sheet for it is the question then.
            c != null && session != null && f.wrong == null && app.store.settings.value?.askBeforeDownload == true -> whole(offer, c, session)
            else -> {
                offers.shown = offer
                b.go(Route(OFFER))
            }
        }
    }

    private fun whole(offer: Offer, c: Capture, session: WebSession) {
        offers.take(offer)
        looks.remove(c.id)
        asking = Asking(Ask.File(c), session, offer.gate)
        b.go(Route(ANSWER))
    }

    /** Another page has begun, where the user went: the questions of the one before it go. */
    fun left(tab: BrowserTab) = offers.left(tab.gate).forEach {
        taken -= it.url
        forget(it)
    }

    /** "No", also by closing the question. */
    fun refuse(offer: Offer) = offers.refuse(offer).forEach {
        // The next tap on the same link is a new one.
        taken -= it.url
        forget(it)
    }

    /** "Yes": what was picked is downloaded. [user] and [password] are for a single file whose server wants them. */
    fun take(offer: Offer, how: How = How.Plain, user: String = "", password: String = "") {
        val signed = user.trim().ifEmpty { null }
        val files = offers.take(offer)
        offer.files.filter { it !in files }.forEach(::forget)
        files.mapNotNull { it.made }.forEach { keep(it) }
        val rest = files.filter { it.made == null }
        if (rest.isEmpty()) return
        val one = rest.singleOrNull()
        val slip = if (one != null) slips.begin(shown(one.name), one.capture?.icon ?: "download", one.capture?.tint ?: "accent") else slips.begin(t("{count} downloads", "count" to rest.size))
        rest.forEach { begun[it.url] = "" }
        app.scope.launch {
            app.asks.storage()
            app.actions.settle()
            var why: Exception? = null
            var failed = 0
            for (f in rest) try {
                val c = f.capture
                val items = if (c != null) listOf(app.core.call { it.captureConfirm(CaptureAnswer(c.id, f.name.takeIf { f.asking }, null, null, null, Start.Now, signed, password.takeIf { signed != null }, false, if (c.exists) Conflict.RENAME else null, if (how == How.Wifi) true else null, null, how == How.Mobile)) })
                else when (val s = app.core.call { it.openFromPage(f.url, null, session(offer.tab, f.url)) }) {
                    is ShareState.Started -> s.items
                    is ShareState.Already -> listOf(s.item)
                    // Deleted again before its server had answered.
                    is ShareState.Working -> emptyList()
                    else -> error("a torrent of a page asks for more")
                }
                items.singleOrNull()?.let { begun[f.url] = it.id }
                slips.went(slip, items)
                said(items, how)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w("Prism", "a file of a page isn't downloaded", e)
                failed++
                why = e
            } finally {
                f.capture?.let { looks.remove(it.id) }
                if (begun[f.url] == "") begun -= f.url
            }
            val e = why
            if (e == null) {
                if (slip.ids.isEmpty()) slips.drop(slip)
                return@launch
            }
            if (one != null) slips.fail(slip, Problem.of(e).fixable(null)) { fix -> solve(fix, offer.tab, one.url, null) }
            else {
                if (slip.ids.isEmpty()) slips.drop(slip)
                b.say(t("{count} files couldn't be downloaded", "count" to failed), "status-error", Tone.Danger)
            }
        }
    }

    // ----- to the core ----------------------------------------------------------------------------

    /**
     * Downloads one address. The core says what it is; when it takes long, a message says that
     * the tap was heard. Only for what the user picked: what a page wants to give goes through [offer].
     */
    fun take(tab: BrowserTab?, url: String, title: String? = null, again: Boolean = false, gate: Gate? = null, how: How = How.Plain) {
        if (!again && !once(url)) return
        val session = session(tab, url)
        val find = tab?.finds?.firstOrNull { it.url == url }
        val video = find?.kind == FindKind.VIDEO_PAGE || find?.kind == FindKind.STREAM
        val torrent = isTorrent(url)
        val name = if (torrent) torrentName(url) else title?.ifEmpty { null } ?: Addresses.fileName(url).ifEmpty { Addresses.host(url) }
        val slip = slips.begin(name, find?.icon ?: if (torrent) "torrent" else "download", if (video) "type-video" else find?.tint ?: "accent")
        begun[url] = ""
        app.scope.launch {
            try {
                app.asks.storage()
                val stream = tab?.finds?.any { it.url == url && it.kind == FindKind.STREAM } == true && app.store.settings.value?.askBeforeDownload != true
                // The files of a torrent show first, as when another app opens one in Prism: there can be many, and big.
                app.actions.settle()
                val state = if (stream) ShareState.Started(listOf(stream(url, title, session))) else app.core.call { it.openFromPage(url, title, session, torrentsAsk = true) }
                told(state, tab, url, session, slip, gate)
                (state as? ShareState.Started)?.let { said(it.items, how) }
            } catch (e: CancellationException) {
                slips.drop(slip)
                throw e
            } catch (e: Exception) {
                slips.fail(slip, Problem.of(e).fixable(null)) { fix -> solve(fix, tab, url, title) }
            } finally {
                if (begun[url] == "") begun -= url
            }
        }
    }

    private fun solve(fix: Fix, tab: BrowserTab?, url: String, title: String?) {
        when (fix) {
            Fix.FREE_SPACE -> b.go(Route("storage"))
            Fix.NETWORK_SETTINGS -> app.openSettings(fix)
            else -> take(tab, url, title, again = true)
        }
    }

    private fun told(state: ShareState, tab: BrowserTab?, url: String, session: WebSession, slip: Slip, gate: Gate?) {
        when (state) {
            is ShareState.Started -> {
                state.items.singleOrNull()?.let { i ->
                    begun[url] = i.id
                    if (tab != null && url == tab.url) watch(tab, i, session)
                }
                slips.went(slip, state.items)
            }
            is ShareState.Already -> {
                if (tab != null && url == tab.url && state.item.status != Status.COMPLETED) watch(tab, state.item, session)
                begun[url] = state.item.id
                slips.here(slip, state.item)
            }
            is ShareState.Asking -> {
                slips.drop(slip)
                asking = Asking(state.ask, session, gate)
                b.go(Route(ANSWER))
            }
            is ShareState.Page -> slips.fail(slip, Problem(Problem.plain(A_PAGE)))
            is ShareState.Failed -> slips.fail(slip, Problem(state.text, state.fix).fixable(null)) { fix -> solve(fix, tab, url, null) }
            else -> slips.drop(slip)
        }
    }

    /** A stream is called as its page: its own address says only "playlist.m3u8". */
    private suspend fun stream(url: String, title: String?, session: WebSession): Item {
        val name = clean(title.orEmpty()).ifEmpty { Addresses.host(url) }
        val capture = app.core.call { it.captureOpen(url, session) }
        return app.core.call { it.captureConfirm(CaptureAnswer(capture.id, "$name.mp4", videos(), "video", null, Start.Now, null, null, false, Conflict.RENAME, null, null)) }
    }

    /** The folder of videos: the core sorts by the address, which doesn't say that a stream is one. */
    private fun videos(): String? {
        val kind = app.store.categories.value.firstOrNull { it.id == "video" } ?: return null
        val settings = app.store.settings.value ?: return kind.saveDir
        val sorted = runCatching { JSONObject(settings.json).getJSONObject("downloads").getBoolean("useCategoryFolders") }.getOrDefault(true)
        return kind.saveDir ?: if (sorted) "${settings.downloadDir}/${kind.name}" else settings.downloadDir
    }

    /**
     * Some sites don't give their videos to anybody but their own player. What the player on the
     * page plays is downloaded then; without it the user hears about it here, not only in the list.
     */
    private fun watch(tab: BrowserTab, item: Item, session: WebSession) = app.scope.launch {
        val url = tab.url
        val end = withTimeoutOrNull(120_000) {
            app.store.items.mapNotNull { it[item.id] }.first { it.status == Status.FAILED || it.status == Status.COMPLETED || it.downloaded > 0u }
        } ?: return@launch
        if (end.status != Status.FAILED) return@launch
        val found = tab.finds.firstOrNull { it.kind == FindKind.STREAM }?.takeIf { tab.url == url && tab in b.tabs }
        try {
            val find = checkNotNull(found) { "no stream" }
            val s = stream(find.url, tab.title, session(tab, find.url).copy(referer = session.referer))
            // The slip of the new one is on already.
            begun[url] = s.id
            app.core.call { it.deleteItems(listOf(item.id), true, true) }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            b.say(end.error?.tr() ?: t("The video couldn't be downloaded"), "status-error", Tone.Danger, t("Show")) { b.go(Route("item", "id" to item.id)) }
        }
    }

    /**
     * Downloads what was picked from a page, without asking about each: the user just chose
     * them. What can't go without an answer (a playlist, a password) is asked at the end.
     */
    fun takeAll(tab: BrowserTab?, finds: List<PageFind>, how: How = How.Plain) {
        if (finds.isEmpty()) return
        if (finds.size == 1) return take(tab, finds[0].url, title(tab, finds[0]), again = true, how = how)
        val slip = slips.begin(t("{count} downloads", "count" to finds.size))
        finds.forEach { begun[it.url] = "" }
        val jobs = finds.map { it to session(tab, it.url) }
        app.scope.launch {
            app.asks.storage()
            app.actions.settle()
            val few = Semaphore(4)
            val open = coroutineScope {
                jobs.map { (find, session) -> async { few.withPermit { one(find, title(tab, find), session) } } }.awaitAll()
            }
            finds.forEach { if (begun[it.url] == "") begun -= it.url }
            slips.went(slip, emptyList())
            if (slip.ids.isEmpty()) slips.drop(slip)
            val failed = open.count { it is Left.Failed }
            if (failed > 0) b.say(t("{count} files couldn't be downloaded", "count" to failed), "status-error", Tone.Danger)
            app.store.items.value.let { all -> said(slip.ids.mapNotNull { all[it] }, how) }
            asks += open.filterIsInstance<Left.Asks>().map { it.asking }
            answered()
        }
    }

    /** What the tap said about mobile data goes with what it began. */
    private suspend fun said(items: List<Item>, how: How) {
        if (how == How.Wifi) app.core.call { core -> items.filter { !it.wifiOnly }.forEach { core.changeItem(it.id, change(wifiOnly = true)) } }
        if (how == How.Mobile && items.isNotEmpty()) app.asks.mobileData(MobileDataQuestion(items.map { it.id }, null), true)
    }

    /** Questions that wait for the one on the screen. */
    private val asks = ArrayDeque<Asking>()

    /** The sheet of a question has closed: the next one, if any waits. */
    fun answered() {
        asking = asks.removeFirstOrNull() ?: return
        b.go(Route(ANSWER))
    }

    private sealed interface Left {
        data object Nothing : Left
        data object Failed : Left
        class Asks(val asking: Asking) : Left
    }

    private suspend fun one(find: PageFind, title: String?, session: WebSession): Left = try {
        if (find.kind == FindKind.STREAM) stream(find.url, title, session).let {
            begun[find.url] = it.id
            Left.Nothing
        } else when (val s = app.core.call { it.openFromPage(find.url, title, session) }) {
            is ShareState.Asking -> {
                val ask = s.ask
                if (ask is Ask.File && !ask.capture.needsAuth) {
                    app.core.call { it.captureConfirm(CaptureAnswer(ask.capture.id, null, null, null, null, Start.Now, null, null, false, null, null, null)) }
                    Left.Nothing
                } else Left.Asks(Asking(ask, session))
            }
            is ShareState.Failed, is ShareState.Page -> Left.Failed
            is ShareState.Started -> {
                s.items.singleOrNull()?.let { begun[find.url] = it.id }
                Left.Nothing
            }
            is ShareState.Already -> {
                begun[find.url] = s.item.id
                Left.Nothing
            }
            else -> Left.Nothing
        }
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        Log.w("Prism", "a file of a page isn't downloaded", e)
        Left.Failed
    }

    /** A video's own page has its title in the tab; the rest are named by the server. */
    private fun title(tab: BrowserTab?, find: PageFind) = if (find.kind == FindKind.VIDEO_PAGE || find.kind == FindKind.STREAM) tab?.title?.ifEmpty { null } else null

    // ----- files the page made itself ---------------------------------------------------------------

    private class Coming(val url: String, var frame: JavaScriptReplyProxy? = null) {
        val info = CompletableDeferred<JSONObject>()
        val parts = kotlinx.coroutines.channels.Channel<JSONObject>(2)
        var refused = 0
        var asked = 0
    }

    private val coming = HashMap<String, Coming>()

    /** Everything the script of a page's frame says. It comes on the main thread and is untrusted. */
    fun heard(tab: BrowserTab, text: String, origin: String, main: Boolean, frame: JavaScriptReplyProxy) {
        val m = PageScript.read(text) ?: return
        when (m.optString("t")) {
            "here" -> if (tab.frames.none { it.way === frame }) {
                // The page itself is the most likely one to have a file.
                if (tab.frames.size < 60) tab.frames.add(if (main) 0 else tab.frames.size, BrowserTab.Frame(origin, frame, SystemClock.uptimeMillis()))
            }
            "links" -> {
                val now = SystemClock.uptimeMillis()
                val links = PageScript.links(m.optJSONArray("l") ?: return)
                // Not `any`: every link has to be added.
                if (links.count { tab.links.add(it, now) } > 0) b.count(tab)
            }
            "tap" -> tab.gate.tapped()
            "full" -> tab.fullWide = m.optInt("w") > m.optInt("h")
            "file" -> coming[m.optString("id")]?.let { c ->
                if (c.frame == null) {
                    c.frame = frame
                    c.info.complete(m)
                }
            }
            "part" -> coming[m.optString("id")]?.let { if (it.frame === frame) it.parts.trySend(m) }
            "name" -> names[m.optString("id")]?.let { if (m.optString("name").isNotEmpty()) it.complete(m.optString("name")) }
            "none" -> coming[m.optString("id")]?.let { c ->
                if (c.frame === frame) c.parts.close()
                else if (++c.refused >= c.asked) c.info.completeExceptionally(IllegalStateException("no frame has the file"))
            }
        }
    }

    /**
     * A `blob:` or `data:` address: nobody but the page has the file. Its name and size are asked
     * for first; the rest comes from the page after a yes ([picked]: the user said it already).
     */
    private fun made(tab: BrowserTab, url: String, disposition: String?, mime: String?, picked: Boolean = false) {
        app.scope.launch {
            if (!picked && !tab.gate.heard(url)) return@launch
            trouble {
                val f = if (url.startsWith("data:")) data(tab, url, disposition) else blob(tab, url, disposition, mime)
                val made = f.made!!
                if (picked) save(made)
                else {
                    val offer = offers.add(tab.gate, tab, f)
                    if (offer == null || f !in offer.files) return@trouble made.drop()
                    delay(250)
                    offer.ready = true
                }
            }
        }
    }

    private fun keep(file: Offered.Made) {
        app.scope.launch { trouble { save(file) } }
    }

    private suspend fun save(file: Offered.Made) {
        app.asks.storage()
        val saved = file.save()
        b.say(t("{name} saved", "name" to shown(saved.name)), "check", action = t("Show")) { b.go(Route("files")) }
        Folders.announce(app, saved.path)
    }

    /** Runs work with a file of a page and says what went wrong with it. */
    private suspend fun trouble(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: TimeoutCancellationException) {
            // The page went away or stopped answering; it isn't this work that was cancelled.
            b.problem(Problem(Problem.plain(NOT_GIVEN), Fix.NONE))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w("Prism", "a file made by a page isn't saved", e)
            val full = e is java.io.IOException && app.filesDir.usableSpace < (32 shl 20)
            b.problem(Problem(Problem.plain(if (full) NO_SPACE else NOT_GIVEN), Fix.NONE))
        }
    }

    private suspend fun data(tab: BrowserTab, url: String, disposition: String?): Offered {
        val head = url.substringBefore(',').removePrefix("data:")
        val type = head.substringBefore(';').ifEmpty { "text/plain" }
        val name = named(asked(tab, url), disposition, type, tab)
        val bytes = withContext(Dispatchers.IO) {
            val body = url.substringAfter(',')
            if (head.endsWith(";base64")) Base64.decode(Uri.decode(body), Base64.DEFAULT) else Uri.decode(body).toByteArray()
        }
        return Offered(url, name, bytes.size.toULong(), tab.host, object : Offered.Made {
            override suspend fun save() = withContext(Dispatchers.IO) { place(name) { it.writeBytes(bytes) } }
            override fun drop() = Unit
        })
    }

    private val names = HashMap<String, CompletableDeferred<String>>()

    /** What the page's link calls the file; empty when nobody says it soon. */
    private suspend fun asked(tab: BrowserTab, url: String): String {
        val id = UUID.randomUUID().toString()
        val name = CompletableDeferred<String>()
        names[id] = name
        try {
            tab.frames.toList().forEach { it.way.postMessage(JSONObject().put("t", "name").put("id", id).put("url", url.take(200)).toString()) }
            return withTimeoutOrNull(800) { name.await() }.orEmpty()
        } finally {
            names.remove(id)
        }
    }

    private suspend fun blob(tab: BrowserTab, url: String, disposition: String?, mime: String?): Offered {
        val id = UUID.randomUUID().toString()
        val c = Coming(url)
        coming[id] = c
        try {
            val origin = Addresses.origin(url.removePrefix("blob:"))
            // A window opened only for the file has nothing: the page that opened it does.
            val frames = (tab.frames + b.tabs.firstOrNull { it.id == tab.opener }?.frames.orEmpty()).let { all -> all.filter { it.origin == origin }.ifEmpty { all } }
            check(frames.isNotEmpty()) { "the page can't be asked" }
            c.asked = frames.size
            frames.forEach { it.way.postMessage(JSONObject().put("t", "blob").put("id", id).put("url", url).toString()) }
            val info = withTimeout(8_000) { c.info.await() }
            val frame = c.frame!!
            val name = named(info.optString("name"), disposition, info.optString("type").ifEmpty { mime.orEmpty() }, tab)
            val size = info.optLong("size")
            return Offered(url, name, size.toULong(), tab.host.ifEmpty { Addresses.host(url.removePrefix("blob:")) }, object : Offered.Made {
                override suspend fun save(): File = try {
                    if (size > (4 shl 20)) b.say(t("Saving {name}…", "name" to shown(name)), "download", Tone.Info)
                    parts(id, c, frame, name)
                } finally {
                    coming.remove(id)
                }

                override fun drop() {
                    coming.remove(id)
                    runCatching { frame.postMessage(JSONObject().put("t", "stop").put("id", id).toString()) }
                }
            })
        } catch (e: Exception) {
            coming.remove(id)
            throw e
        }
    }

    private suspend fun parts(id: String, c: Coming, frame: JavaScriptReplyProxy, name: String): File {
        val more = JSONObject().put("t", "more").put("id", id).toString()
        return withContext(Dispatchers.IO) {
            place(name) { to ->
                to.outputStream().buffered().use { out ->
                    while (true) {
                        withContext(Dispatchers.Main) { frame.postMessage(more) }
                        val part = withTimeout(20_000) { c.parts.receive() }
                        out.write(Base64.decode(part.optString("b"), Base64.DEFAULT))
                        if (part.optBoolean("end")) break
                    }
                }
            }
        }
    }

    /** The name the page gave, made safe, with an ending that fits what it is. */
    private fun named(given: String, disposition: String?, mime: String, tab: BrowserTab): String {
        val type = mime.substringBefore(';').trim()
        val wanted = given.ifEmpty { URLUtil.guessFileName("https://${tab.host}/", disposition, type).takeIf { disposition?.contains("filename") == true }.orEmpty() }
            .ifEmpty { tab.title.ifEmpty { tab.host }.take(60) }
        val clean = clean(wanted).ifEmpty { "download" }
        if (clean.substringAfterLast('.', "").length in 1..5) return clean
        return MimeTypeMap.getSingleton().getExtensionFromMimeType(type)?.let { "$clean.$it" } ?: clean
    }

    /** A name any file system takes. */
    private fun clean(name: String) = name.map { if (it in "\\/:*?\"<>|" || it < ' ') '_' else it }.joinToString("").trim('.', ' ').take(120).trim()

    /** Writes the file under a free name in the folder for downloads; half a file never stays there. */
    private suspend fun place(name: String, write: suspend (File) -> Unit): File {
        val dir = File(app.store.settings.value?.downloadDir ?: Folders.default(app).path).apply { mkdirs() }
        val part = File.createTempFile("browser", ".part", app.cacheDir)
        try {
            write(part)
            val stem = name.substringBeforeLast('.', name)
            val end = name.removePrefix(stem)
            var to = File(dir, name)
            var n = 1
            while (!to.createNewFile()) to = File(dir, "$stem (${n++})$end")
            try {
                part.copyTo(to, overwrite = true)
            } catch (e: java.io.IOException) {
                to.delete()
                throw e
            }
            return to
        } finally {
            part.delete()
        }
    }

    // ----- other apps -------------------------------------------------------------------------------

    /** A link that isn't a page: a magnet goes to the core, others to their apps after a question. */
    fun outside(tab: BrowserTab?, url: String, touched: Boolean, sure: Boolean = false) {
        if (Addresses.scheme(url) == "magnet") return if (tab == null) take(null, url) else offer(tab, url)
        if (!Addresses.mayLeave(url)) return
        val intent = intent(url) ?: return
        // It was just chosen from the menu of a held link.
        if (sure) return leave(tab, intent, url)
        // One question at a time, and none from a page nobody sees.
        if (tab != null && (tab !== b.current || tab.asks.any { it is PageAsk.Outside } || !touched && !tab.guard.next())) return
        val label = runCatching { app.packageManager.resolveActivity(intent, 0)?.loadLabel(app.packageManager)?.toString() }.getOrNull()
        val ask = PageAsk.Outside(tab?.host.orEmpty(), url, Addresses.outside(url), label?.takeIf { it != "Android" }?.let(::shown)) { leave(tab, intent, url) }
        if (tab != null) tab.asks += ask else b.asks += ask
    }

    private fun leave(tab: BrowserTab?, intent: Intent, url: String) {
        try {
            app.startActivity(intent)
        } catch (e: ActivityNotFoundException) {
            nobody(tab, url)
        } catch (e: SecurityException) {
            nobody(tab, url)
        }
    }

    /** No app for it. Some links say what to open on the web instead. */
    private fun nobody(tab: BrowserTab?, url: String) {
        val instead = runCatching { Intent.parseUri(url, Intent.URI_INTENT_SCHEME).getStringExtra("browser_fallback_url") }.getOrNull()
        if (instead != null && Addresses.isWeb(instead)) b.load(instead, tab?.private == true, tab)
        else b.say(t("No app on this device can open this link."), "info", Tone.Info)
    }

    /** Only what any app may be asked to open: nothing aimed at one of its inner screens. */
    private fun intent(url: String): Intent? = runCatching {
        val i = if (url.startsWith("intent:", true)) Intent.parseUri(url, Intent.URI_INTENT_SCHEME) else Intent(Intent.ACTION_VIEW, Uri.parse(url))
        if (i.data?.scheme.orEmpty().lowercase() in setOf("file", "content", "javascript")) return null
        i.component = null
        i.selector = null
        i.clipData = null
        i.addCategory(Intent.CATEGORY_BROWSABLE)
        i.flags = Intent.FLAG_ACTIVITY_NEW_TASK
        i.takeIf { it.`package` != app.packageName }
    }.getOrNull()

    private companion object {
        val A_PAGE = tk("There is a web page at this address, not a file.")
        val PAGE_CAME = tk("The server sent a web page instead of the file.")
        val NOT_GIVEN = tk("The page didn't give the file. Try it again on the page.")
        val NO_SPACE = tk("There isn't enough space on the device.")
    }
}
