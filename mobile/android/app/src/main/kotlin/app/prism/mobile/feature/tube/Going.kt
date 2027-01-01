package app.prism.mobile.feature.tube

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubePlaylistKind
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.core.ffi.TubeTarget
import app.prism.mobile.core.ffi.TubeVideoPage
import app.prism.mobile.core.ffi.tubeAddress
import app.prism.mobile.feature.player.Phase
import app.prism.mobile.feature.player.Source
import app.prism.mobile.feature.player.Track
import app.prism.mobile.feature.player.player
import app.prism.mobile.feature.player.tubeTrack
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

internal fun CoroutineScope.launchMain(block: suspend CoroutineScope.() -> Unit) = launch(Dispatchers.Main, block = block)

/** Everything a tap on a row of Prism Tube does. */
@Stable
internal class Going(private val app: PrismApp, private val nav: Nav) {
    /**
     * A video opens its page, which plays it; a song only starts to play, the small player shows
     * it. [list]: what it stands among and what comes after it.
     */
    fun play(v: TubeStored, list: List<TubeStored> = emptyList()) {
        val among = if (list.any { it.id == v.id }) list else listOf(v)
        if (v.music) return app.playSongs(among, among.indexOfFirst { it.id == v.id })
        // Among other videos of a search it plays alone; a playlist comes with its list.
        if (list.size > 1) app.player.play(among.map { app.clipTrack(it, alone = false) }, among.indexOfFirst { it.id == v.id })
        nav.open(v.route(VIDEO))
    }

    fun more(v: TubeStored, live: Boolean = false, from: String? = null) = nav.open(v.route(ACTIONS, "live" to if (live) "1" else null, "list" to from))

    fun channel(id: String, name: String?) = nav.open(CHANNEL, "id" to id, "name" to name)

    fun open(item: TubeItem) {
        when (item) {
            is TubeItem.Video -> play(item.v1.stored())
            is TubeItem.Song -> play(item.v1.stored())
            is TubeItem.Channel -> channel(item.v1.id, item.v1.name)
            is TubeItem.Playlist -> nav.open(PLAYLIST, "id" to item.v1.id, "name" to item.v1.title, "music" to if (item.v1.kind == TubePlaylistKind.ALBUM) "1" else null)
            is TubeItem.Album -> nav.open(ALBUM, "id" to item.v1.id, "name" to item.v1.title)
            is TubeItem.Artist -> nav.open(ARTIST, "id" to item.v1.id, "name" to item.v1.name)
        }
    }

    fun download(v: TubeStored) = nav.open("add", "url" to tubeAddress(v.id))
}

@Composable
internal fun rememberGoing(): Going {
    val app = LocalApp.current
    val nav = LocalNav.current
    return remember(app, nav) { Going(app, nav) }
}

/** The page of what an address of YouTube leads to; `null` when only YouTube knows. */
internal fun TubeTarget.route(): Route? = when (this) {
    is TubeTarget.Video -> Route(VIDEO, "id" to id, "start" to start?.toString(), "list" to playlistId)
    is TubeTarget.Channel -> Route(CHANNEL, "id" to id)
    is TubeTarget.Playlist -> Route(PLAYLIST, "id" to id)
    is TubeTarget.Album -> Route(ALBUM, "id" to id)
    is TubeTarget.Search -> Route(SEARCH, "q" to query, "music" to if (music) "1" else null)
    is TubeTarget.Lookup -> null
}

/** The last pages of videos: the page shows at once after coming back, and says what plays next. */
internal object VideoPages {
    private val kept = object : LinkedHashMap<String, TubeVideoPage>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, TubeVideoPage>?) = size > 12
    }

    @Synchronized fun get(id: String): TubeVideoPage? = kept[id]
    @Synchronized fun put(page: TubeVideoPage) { kept[page.id] = page }

    suspend fun of(app: PrismApp, id: String): TubeVideoPage = get(id) ?: app.core.call { it.tubeVideo(id) }.also(::put)
}

/** What was played by "next" lately, so two videos don't call each other forever. */
private val played = ArrayDeque<String>()

private val SOUNDS = setOf("m4a", "mp3", "opus", "ogg", "oga", "aac", "flac", "wav", "weba")

/** A video or a song for the player. A downloaded one plays from its file when it is chosen [alone]. */
internal fun PrismApp.clipTrack(v: TubeStored, alone: Boolean = true): Track {
    val page = if (v.music) null else v.copy(thumbnail = pictureOf(v)).route(VIDEO)
    val next: (suspend () -> Track?)? = if (v.music) null else {
        { nextOf(v.id)?.let { clipTrack(it) } }
    }
    val online = tubeTrack(this, v.copy(thumbnail = largeOf(pictureOf(v))), page, next = next)
    val offline = monitors.via.value == app.prism.mobile.core.Via.None
    // Only the sound of a video in the phone is no reason to go without the picture.
    val file = (if (alone || offline) tube.file(v.id) else null)?.takeIf { v.music || offline || it.path.substringAfterLast('.').lowercase() !in SOUNDS }
    if (file == null) return online
    return Track(v.id, v.title, Source.File(file.path), v.channelName, online.picture, online.seconds, v.music, page, online.listener)
}

private suspend fun PrismApp.nextOf(id: String): TubeStored? = try {
    played.addLast(id)
    while (played.size > 20) played.removeFirst()
    val related = VideoPages.of(this, id).related.filterIsInstance<TubeItem.Video>().map { it.v1.clip() }
    related.firstOrNull { it.id !in played && !it.live && !it.upcoming }?.video
} catch (e: CancellationException) {
    throw e
} catch (e: Exception) {
    android.util.Log.i("Prism", "nothing to play next", e)
    null
}

/** Songs play one after another; a single one gets the radio of similar ones behind it. */
internal fun PrismApp.playSongs(songs: List<TubeStored>, at: Int = 0, shuffled: Boolean = false) {
    val start = songs.getOrNull(at) ?: return
    val order = if (shuffled) songs.shuffled() else songs
    player.play(order.map { clipTrack(it, alone = songs.size == 1) }, if (shuffled) 0 else at)
    if (songs.size > 1) return
    scope.launchMain {
        try {
            val more = core.call { it.tubeMusicQueue(start.id) }.items.mapNotNull { it.clip()?.video }.filter { it.id != start.id }
            val now = player.state.value ?: return@launchMain
            if (now.track.id == start.id && now.queue.size == 1 && more.isNotEmpty()) {
                // Paused meanwhile, it stays so; when the song is over already, the next one plays.
                val over = now.phase == Phase.Ended
                player.play(listOf(now.track) + more.map { clipTrack(it.copy(music = true), alone = false) }, if (over) 1 else 0, start = over || now.wants)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            android.util.Log.i("Prism", "no radio for the song", e)
        }
    }
}
