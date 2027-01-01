package app.prism.mobile.feature.browser

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.core.ffi.Capture
import kotlinx.coroutines.delay

/**
 * Whether a page may ask to save a file. After a no it isn't heard until the user taps something
 * on it that does something, so a page that keeps trying gets one question. Windows a page opened
 * share it with the page.
 */
internal class Gate {
    var open = true
        private set

    /** Where the user goes by the browser's own buttons. Until it answers, the old page still runs. */
    private var going: String? = null

    /** How many pages the user went to have begun. */
    private var pages = 0

    /** A link or a button of the page was tapped. */
    fun tapped() {
        open = true
        going = null
    }

    /** The user goes to [url]. What was refused stays so; only the address may be a file itself. */
    fun goes(url: String) {
        going = url
    }

    /** The server sends the user on to [url]. */
    fun redirected(url: String) {
        if (!going.isNullOrEmpty()) going = url
    }

    /** A page begins in the tab. Whether the user went there and the page before it is over. */
    fun began(): Boolean {
        if (going == null) return false
        pages++
        tapped()
        return true
    }

    fun refused(urls: List<String> = emptyList()) {
        open = false
        // The address was that file; no other page comes.
        if (urls.any(::asked)) going = null
    }

    fun hears(url: String): Boolean = open || asked(url)

    /**
     * The word about a tap can come a moment after what the tap began. A new page can begin in that
     * moment too, and then the file is still the old page's.
     */
    suspend fun heard(url: String): Boolean {
        if (hears(url)) return true
        val page = pages
        delay(300)
        return page == pages && hears(url)
    }

    /** The very file the user went to; its address may be written a little differently. */
    private fun asked(url: String): Boolean {
        val to = going ?: return false
        return Addresses.isWeb(url) && Addresses.host(url) == Addresses.host(to) && Addresses.fileName(url) == Addresses.fileName(to)
    }
}

/** A file a page wants to give. Before the answer only its name and size are asked for, nothing of it is here. */
@Stable
internal class Offered(
    val url: String, name: String, size: ULong?, val host: String,
    /** Made by the page itself (`blob:`): nobody else can be asked for it. */
    val made: Made? = null,
    torrent: Boolean = made == null && isTorrent(url),
) {
    /** Also known only from what the server answers. */
    var torrent by mutableStateOf(torrent)
    var name by mutableStateOf(name)
    var size by mutableStateOf(size)

    /** The core's own question about it: what the server said. */
    var capture by mutableStateOf<Capture?>(null)

    /** The server is still being asked. */
    var asking by mutableStateOf(false)
    var picked by mutableStateOf(true)

    /** Why it can't be had, as a key of a text. */
    var wrong by mutableStateOf<String?>(null)
    /** The way to a file that only the page has; it waits there for the answer. */
    interface Made {
        suspend fun save(): java.io.File
        fun drop()
    }
}

/** "Download this file?", about everything one page gives before it is answered. */
@Stable
internal class Offer(val gate: Gate, val tab: BrowserTab?) {
    val files = mutableStateListOf<Offered>()

    /** Its names and sizes are known, or it took long enough: it may show. */
    var ready by mutableStateOf(false)

    /** The list of a torrent's files is the question then. */
    val torrent get() = files.size == 1 && files[0].torrent
}

/** The questions that wait. No Android here, so it can be tested. */
@Stable
internal class Offers {
    private val all = mutableStateListOf<Offer>()

    /** The one on the screen. */
    var shown by mutableStateOf<Offer?>(null)

    /** Adds a file to what its page is asked about. `null`: the page isn't heard now. */
    fun add(gate: Gate, tab: BrowserTab?, file: Offered): Offer? {
        if (!gate.hears(file.url)) return null
        val offer = all.firstOrNull { it.gate === gate } ?: Offer(gate, tab).also { all += it }
        // The same tap can be told twice, and no page gets to fill the screen.
        if (offer.files.none { it.url == file.url } && offer.files.size < MOST) offer.files += file
        return offer
    }

    /** What to ask next: nothing about a page that nobody sees. */
    fun next(seen: (BrowserTab?) -> Boolean): Offer? = all.firstOrNull { it.ready && seen(it.tab) }

    /** It turned out to be a page and no file. */
    fun without(offer: Offer, file: Offered) {
        offer.files -= file
        if (offer.files.isEmpty()) end(offer)
    }

    /** The user has left the page: nobody asks about its files any more, and nothing was refused. */
    fun left(gate: Gate): List<Offered> {
        val gone = all.filter { it.gate === gate }
        gone.forEach(::end)
        return gone.flatMap { it.files }.onEach { it.made?.drop() }
    }

    /** Answered with yes: gives what was picked. The page may go on with its next file. */
    fun take(offer: Offer): List<Offered> {
        if (offer !in all) return emptyList()
        end(offer)
        val (yes, no) = offer.files.partition { it.picked && it.wrong == null }
        no.forEach { it.made?.drop() }
        return yes
    }

    /** Answered with no, or left without an answer. */
    fun refuse(offer: Offer): List<Offered> {
        if (offer !in all) return emptyList()
        end(offer)
        offer.gate.refused(offer.files.map { it.url })
        offer.files.forEach { it.made?.drop() }
        return offer.files.toList()
    }

    operator fun contains(offer: Offer) = offer in all

    private fun end(offer: Offer) {
        all -= offer
        if (shown === offer) shown = null
    }

    private companion object {
        const val MOST = 60
    }
}
