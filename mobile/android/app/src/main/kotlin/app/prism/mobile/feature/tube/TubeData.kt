package app.prism.mobile.feature.tube

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Notice
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeKind
import app.prism.mobile.core.ffi.TubeList
import app.prism.mobile.core.ffi.TubeMark
import app.prism.mobile.core.ffi.TubeOwnPlaylist
import app.prism.mobile.core.ffi.TubeSong
import app.prism.mobile.core.ffi.TubeSponsorAction
import app.prism.mobile.core.ffi.TubeSponsorCategory
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.core.ffi.TubeSubscription
import app.prism.mobile.core.ffi.TubeVideo
import app.prism.mobile.core.ffi.TubeWatched
import app.prism.mobile.feature.player.SkipPart
import app.prism.mobile.feature.player.Source
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.formatAgo
import app.prism.mobile.format.inside
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.Route
import app.prism.mobile.prism
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout

/** A video or a song in a list, wherever it came from. */
@Immutable
internal data class Clip(
    val video: TubeStored,
    /** "1,2 mil. zhlédnutí · před 3 dny" */
    val detail: String? = null,
    /** The large picture, for cards. */
    val large: String? = null,
    val live: Boolean = false,
    val upcoming: Boolean = false,
) {
    val id get() = video.id
}

private fun line(vararg parts: String?) = parts.filter { !it.isNullOrBlank() }.joinToString(" · ").ifEmpty { null }

internal fun TubeVideo.stored() = TubeStored(id, title, channel?.id, channel?.name, duration, thumbnail.small, false)

/** The feed knows only the moment, the rest of YouTube only the words for it. */
internal fun TubeVideo.clip() = Clip(stored(), line(viewsText, publishedText ?: publishedAt?.let { formatAgo(it).inside() }), thumbnail.large, kind == TubeKind.LIVE, kind == TubeKind.UPCOMING)

internal fun TubeSong.stored() = TubeStored(id, title, artists.firstOrNull()?.id, artists.joinToString(", ") { it.name }.ifEmpty { null }, duration, thumbnail.small, true)

internal fun TubeSong.clip() = Clip(stored(), line(album?.name, playsText), thumbnail.large)

internal fun TubeItem.clip(): Clip? = when (this) {
    is TubeItem.Video -> v1.clip()
    is TubeItem.Song -> v1.clip()
    else -> null
}

internal val TubeItem.short: Boolean get() = this is TubeItem.Video && v1.kind == TubeKind.SHORT

/** One name for one row, so a repeated one is found and a list keeps its place. */
internal val TubeItem.key: String
    get() = when (this) {
        is TubeItem.Video -> "v:${v1.id}"
        is TubeItem.Song -> "v:${v1.id}"
        is TubeItem.Channel -> "c:${v1.id}"
        is TubeItem.Playlist -> "p:${v1.id}"
        is TubeItem.Album -> "a:${v1.id}"
        is TubeItem.Artist -> "r:${v1.id}"
    }

/** A route carries only texts: a video as one, and back. */
internal fun TubeStored.route(name: String, vararg more: Pair<String, String?>) = Route(
    name, "id" to id, "title" to title, "by" to channelName, "from" to channelId, "secs" to duration?.toString(),
    "pic" to thumbnail.ifBlank { null }, "music" to if (music) "1" else null, *more,
)

internal fun Route.video(): TubeStored = TubeStored(
    this["id"].orEmpty(), this["title"].orEmpty(), this["from"], this["by"], this["secs"]?.toUIntOrNull(), this["pic"].orEmpty(), this["music"] != null,
)

/** The picture every video has, when a list or a link gave none. */
internal fun pictureOf(v: TubeStored): String = v.thumbnail.ifBlank { pictureOf(v.id) }

internal fun pictureOf(id: String) = "https://i.ytimg.com/vi/$id/mqdefault.jpg"

private val COVER = Regex("=w\\d+-h\\d+")

/** The same cover, large enough for the player: the size is a part of its address. */
internal fun largeOf(picture: String): String = if ("googleusercontent.com/" in picture) picture.replace(COVER, "=w720-h720") else picture

/**
 * Something that is read from YouTube or from the library: what came, why it didn't, and asking
 * again. Lives in a view model, so turning the phone or coming back asks nobody.
 */
@Stable
internal class Ask<T>(private val scope: CoroutineScope, private val limit: Long = 40_000, private val load: suspend () -> T) {
    var value by mutableStateOf<T?>(null)
    var problem by mutableStateOf<Problem?>(null)
        private set
    var busy by mutableStateOf(false)
        private set
    private var job: Job? = null

    /** Asks unless it knows or is asking already. */
    fun start() {
        if (value == null && problem == null && !busy) again()
    }

    fun again() {
        job?.cancel()
        busy = true
        problem = null
        job = scope.launch {
            val mine = coroutineContext[Job]
            try {
                val got = withTimeout(limit) { load() }
                value = got
            } catch (e: TimeoutCancellationException) {
                problem = Problem.of(e)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem = Problem.of(e)
            } finally {
                if (job === mine) busy = false
            }
        }
    }
}

/** A list without an end. Rows that come again on the next page are passed over. */
@Stable
internal class Pages(private val scope: CoroutineScope, private val app: PrismApp) {
    var items by mutableStateOf<List<TubeItem>>(emptyList())
        private set
    var next by mutableStateOf<String?>(null)
        private set
    var busy by mutableStateOf(false)
        private set
    var problem by mutableStateOf<Problem?>(null)
        private set
    private var job: Job? = null

    fun reset(first: List<TubeItem>, token: String?) {
        job?.cancel()
        busy = false
        problem = null
        items = first.distinctBy { it.key }
        next = token
        app.tube.know(items)
    }

    fun more() {
        val from = next ?: return
        if (busy) return
        busy = true
        problem = null
        job = scope.launch {
            val mine = coroutineContext[Job]
            try {
                var token: String? = from
                // A page can hold only what is here already: then the one after it, three at most.
                for (i in 0 until 3) {
                    val page: TubeList = withTimeout(30_000) { app.core.call { it.tubeMore(token!!) } }
                    val known = items.mapTo(HashSet()) { it.key }
                    val fresh = page.items.filter { known.add(it.key) }
                    items = items + fresh
                    app.tube.know(fresh)
                    token = page.next
                    next = token
                    if (fresh.isNotEmpty() || token == null) break
                    if (i == 2) next = null
                }
            } catch (e: TimeoutCancellationException) {
                problem = Problem.of(e)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem = Problem.of(e)
            } finally {
                if (job === mine) busy = false
            }
        }
    }
}

private val ID = Regex("[\\w-]{11}")

private val PARTS = mapOf(
    TubeSponsorCategory.SPONSOR to tk("Sponsor"), TubeSponsorCategory.SELF_PROMO to tk("Self-promotion"), TubeSponsorCategory.INTERACTION to tk("A call to subscribe"),
    TubeSponsorCategory.INTRO to tk("Intro"), TubeSponsorCategory.OUTRO to tk("Outro"), TubeSponsorCategory.PREVIEW to tk("Preview"), TubeSponsorCategory.HOOK to tk("Opening teaser"),
    TubeSponsorCategory.FILLER to tk("Filler"), TubeSponsorCategory.MUSIC_OFFTOPIC to tk("A part without music"),
)

/**
 * What the library on this phone holds, once for all screens of Prism Tube: it is read again after
 * every change the core tells about.
 */
@Stable
internal class TubeLibrary private constructor(private val app: PrismApp) {
    /** `null` until they are read. */
    var subscriptions by mutableStateOf<List<TubeSubscription>?>(null)
        private set
    var playlists by mutableStateOf<List<TubeOwnPlaylist>>(emptyList())
        private set
    var history by mutableStateOf<List<TubeWatched>?>(null)
        private set
    var notice by mutableStateOf<Notice?>(null)
        private set

    /** Changes whenever something in the library did: for screens that read more of it. */
    var version by mutableStateOf(0)
        private set
    val marks = mutableStateMapOf<String, TubeMark>()
    private val known = LinkedHashSet<String>()
    private var reading: Job? = null
    private var marking: Job? = null

    init {
        app.scope.launch {
            app.store.events.collect { if (it is Event.TubeChanged) changed() }
        }
        // A video that came, went or finished: the marks on its pictures.
        app.scope.launch {
            app.store.items.map { all -> all.all.filter { it.kind == ItemKind.VIDEO && !it.trashed }.map { it.id to it.status } }.distinctUntilChanged().drop(1).collect { mark() }
        }
        // Sponsored parts of whatever plays from YouTube. The core says none when skipping is off.
        app.scope.launch {
            app.player.state.map { it?.track }.distinctUntilChanged { a, b -> a?.id == b?.id }.collectLatest { track ->
                if (track == null || track.music || track.source !is Source.Online || !ID.matches(track.id)) return@collectLatest
                app.core.told { core ->
                    val parts = core.tubeSponsorParts(track.id).filter { it.action == TubeSponsorAction.SKIP }.map { SkipPart(it.start, it.end, t(PARTS[it.category] ?: "Sponsor")) }
                    if (parts.isNotEmpty()) app.scope.launch { app.player.skips(track.id, parts) }
                }
            }
        }
        changed()
    }

    private fun changed() {
        version++
        read()
        mark()
    }

    /** Also when a screen comes back: positions of videos change without a word. */
    fun read() {
        reading?.cancel()
        reading = app.scope.launch {
            delay(40)
            app.core.told { core ->
                val subs = core.tubeSubscriptions()
                val own = core.tubeOwnPlaylists()
                val seen = core.tubeHistory(null, 0u, 200u)
                val word = core.tubeNotice()
                app.scope.launch {
                    subscriptions = subs
                    playlists = own
                    history = seen
                    notice = word
                }
            }
        }
    }

    /** These videos are on a screen: their marks are wanted from now on. */
    fun know(items: List<TubeItem>) = knowIds(items.mapNotNull { it.clip()?.id })

    fun knowIds(ids: List<String>) {
        var new = false
        for (id in ids) if (known.add(id)) new = true
        // Enough for every list that can be open; the oldest go first.
        while (known.size > 1500) known.remove(known.first())
        if (new) mark()
    }

    fun mark() {
        marking?.cancel()
        marking = app.scope.launch {
            delay(60)
            val ids = known.toList()
            if (ids.isEmpty()) return@launch
            app.core.told { core ->
                val found = core.tubeMarks(ids).associateBy { it.videoId }
                app.scope.launch {
                    for (id in ids) {
                        // The file of a hidden one was just deleted.
                        val m = found[id]?.let { if (it.downloaded && app.store.items.value[it.itemId.orEmpty()] == null) it.copy(itemId = null, downloaded = false) else it }
                        if (m == null) marks.remove(id) else if (marks[id] != m) marks[id] = m
                    }
                }
            }
        }
    }

    fun isSubscribed(channel: String?): Boolean = channel != null && subscriptions?.any { it.channelId == channel } == true

    /** The finished download of a video, when its file is there. */
    fun file(id: String): Item? = marks[id]?.takeIf { it.downloaded }?.itemId?.let { app.store.items.value[it] }?.takeIf { it.status == Status.COMPLETED && File(it.path).exists() }

    companion object {
        @Volatile private var one: TubeLibrary? = null

        fun of(app: PrismApp): TubeLibrary = one ?: TubeLibrary(app).also { one = it }
    }
}

internal val PrismApp.tube: TubeLibrary get() = TubeLibrary.of(this)

/** "sponsor" of an album or a channel is data from outside: nothing in it may turn the text around. */
internal fun String?.clean(): String = this?.let(::shown).orEmpty()
