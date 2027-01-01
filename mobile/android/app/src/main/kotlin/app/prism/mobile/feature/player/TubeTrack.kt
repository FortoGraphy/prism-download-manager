package app.prism.mobile.feature.player

import android.content.Context
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.nav.Route
import app.prism.mobile.prism

/**
 * A video of Prism Tube for the player: the core finds its addresses and keeps the position.
 * @param page the video's own page, opened from the small player.
 * @param next what to play when the queue is over (the first of the related videos).
 */
fun tubeTrack(context: Context, video: TubeStored, page: Route? = null, music: Boolean = video.music, next: (suspend () -> Track?)? = null): Track {
    val app = context.prism
    return Track(
        id = video.id, title = video.title, by = video.channelName, picture = video.thumbnail.takeIf { it.isNotBlank() }, seconds = video.duration?.toDouble(), music = music, page = page,
        source = Source.Online { caps, fresh -> app.core.call { it.tubePlay(video.id, caps, fresh) } },
        listener = object : TrackListener {
            override fun onPosition(track: Track, seconds: Int) = app.core.tell { it.tubeSavePosition(video, seconds.coerceAtLeast(0).toUInt()) }
            override suspend fun next(track: Track): Track? = next?.invoke()
        },
    )
}
