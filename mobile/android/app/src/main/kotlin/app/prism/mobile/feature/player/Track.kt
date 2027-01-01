package app.prism.mobile.feature.player

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.ffi.Playback
import app.prism.mobile.core.ffi.PlayerCaps
import app.prism.mobile.nav.Route

/**
 * One thing to play. It holds nothing heavy, so a queue may have thousands of them.
 */
@Immutable
class Track(
    /** Its name for good: the path of a file, the id of a video. */
    val id: String,
    val title: String,
    val source: Source,
    /** Under the title: the channel or the artist. */
    val by: String? = null,
    /** What Coil can load: an address, a file. Files get their thumbnail by themselves. */
    val picture: Any? = null,
    val seconds: Double? = null,
    /** Only sound. A video in the music part of Prism Tube is music too: its picture isn't loaded. */
    val music: Boolean = false,
    /** Where the small player and the notification lead. Without it to the player itself. */
    val page: Route? = null,
    /** Told on the main thread, also while no screen is open: hold no screen in it. */
    val listener: TrackListener? = null,
)

/** What to call it. Of a video opened by its address only the site is known for a while. */
val Track.called: String get() = title.ifBlank { if (source is Source.Online) "youtube.com" else id.substringAfterLast('/') }

sealed interface Source {
    /** A file on this phone. */
    data class File(val path: String) : Source

    /**
     * Something the core finds the addresses of. The player asks by itself: before playing, once
     * more with `fresh` when the addresses stop working, and a moment ahead for the next one in the
     * queue. Never two such questions at a time.
     */
    class Online(val load: suspend (caps: PlayerCaps, fresh: Boolean) -> Playback) : Source
}

interface TrackListener {
    /** Every ten seconds of playing, and whenever it pauses, jumps or ends. In seconds. */
    fun onPosition(track: Track, seconds: Int) {}

    /** The whole track was played. */
    fun onEnd(track: Track) {}

    /** The queue is over and more should come: what to play then. Asked shortly before the end. */
    suspend fun next(track: Track): Track? = null
}

/** A part to jump over (SponsorBlock), in seconds. [label] is what the screen says about it. */
@Immutable
data class SkipPart(val start: Double, val end: Double, val label: String)

/** A chapter; it lasts until the next one. */
@Immutable
data class Chapter(val start: Int, val title: String)
