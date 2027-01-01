package app.prism.mobile.feature.browser

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.PageFind
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first

/** What a page has to download, and the one of it that plays, or the page itself when it is a video. */
@Immutable
internal data class Found(val finds: List<PageFind> = emptyList(), val video: PageFind? = null)

/**
 * Videos, sound and files; pictures are on every page, so the button doesn't count them, and the
 * stream of a page that is a video is that same video once more.
 */
internal fun counted(finds: List<PageFind>): List<PageFind> {
    val video = finds.any { it.kind == FindKind.VIDEO_PAGE }
    return finds.filter { it.kind != FindKind.IMAGE && !(video && it.kind == FindKind.STREAM) }
}

/**
 * On YouTube only the page itself is something to download, when it is a video, a playlist or a
 * channel: in its lists the previews play by themselves, one after another, and the player of a
 * video's page asks for that same video.
 */
internal fun worth(finds: List<PageFind>, url: String): List<PageFind> =
    if (Addresses.isYouTube(url)) finds.filter { it.kind != FindKind.VIDEO && it.kind != FindKind.STREAM && it.kind != FindKind.AUDIO } else finds

/** What the button over a page is about: its one [video], or everything that was found ([video] is `null`). */
@Immutable
internal data class Subject(val video: PageFind?, val count: Int)

internal fun subject(found: Found): Subject? {
    val all = counted(found.finds)
    return when {
        all.isEmpty() -> null
        // A page that is a video is only about it: the button says the same whatever else is found there.
        found.video?.kind == FindKind.VIDEO_PAGE || all.size == 1 -> Subject(found.video, all.size)
        else -> Subject(null, all.size)
    }
}

/**
 * Pages make and take away their players all the time. What was found stays until another page is
 * there, or until it hasn't been there for a while.
 */
internal class Kept {
    private var page: String? = null
    private var gone: Long? = null
    private var turned: Long? = null
    private var before = emptySet<String>()
    private val old = MutableStateFlow(false)

    /**
     * What is shown is still of the page before. A site that puts another video there without loading
     * (YouTube's next one) has nothing for a moment, and the button must neither blink then nor take
     * the last video.
     */
    val late get() = old.value

    /** How long until it has to be looked at once more, because something is missing now; `null` = it hasn't. */
    fun waits(now: Long): Long? = turned?.let { it + TURN - now } ?: gone?.let { it + PATIENCE - now }

    /** Another page loads: nothing of the last one stays. */
    fun reset() {
        page = null
        gone = null
        turned = null
        before = emptySet()
        old.value = false
    }

    /** The page's address changed, without loading as long as there was no [reset]; until now it said [shown]. */
    fun page(page: String, shown: Found, now: Long) {
        if (page == this.page) return
        if (this.page != null) {
            turned = now
            gone = null
            before = shown.finds.filter { it.kind in PLAYED }.mapTo(HashSet()) { it.url }
            old.value = true
        }
        this.page = page
    }

    /** [finds] without what the page before played: its player can stand there for a moment more. */
    fun fresh(finds: List<PageFind>): List<PageFind> = if (turned == null) finds else finds.filter { it.url !in before }

    /** What [take] said is on the screen now. */
    fun settle() {
        old.value = turned != null
    }

    /** What a tap on "Download video" takes: the video of the page that is there [now], also when it has yet to be found. */
    suspend fun video(now: () -> Found): PageFind? {
        old.first { !it }
        return subject(now())?.video
    }

    /**
     * @param sure The address alone says what is there.
     * @return what the page is to say it has, when it said [shown] and has [new] now.
     */
    fun take(page: String, shown: Found, new: Found, now: Long, sure: Boolean = false): Found {
        page(page, shown, now)
        turned?.let {
            val fresh = counted(fresh(new.finds))
            if (!sure && now - it < TURN && (fresh.isEmpty() || shown.video != null && new.video !in fresh)) return shown
            // Nothing else came: the same video plays there too.
            turned = null
            before = emptySet()
            return new
        }
        val less = counted(new.finds).isEmpty() && counted(shown.finds).isNotEmpty() || new.video == null && shown.video != null
        if (!sure && less) {
            val since = gone ?: now.also { gone = it }
            if (now - since < PATIENCE) return shown
        }
        gone = null
        return new
    }

    companion object {
        /** Milliseconds. */
        const val PATIENCE = 2500L

        /**
         * A site takes up to half a second for its new player. In that time the script tells every
         * 350 ms what is there, and the counting takes as long again: this is longer than all of it.
         */
        const val TURN = 1600L
        private val PLAYED = setOf(FindKind.VIDEO, FindKind.STREAM, FindKind.AUDIO)
    }
}

/**
 * The words beside the button over a page. They fold away once, when the page is read on for the
 * first time, and come back only with another page: going up and down doesn't move anything.
 */
@Stable
internal class Words {
    var shown by mutableStateOf(true)
        private set
    private var page: String? = null
    private var moved = 0
    private var since = 0L
    private var late = false
    private var push = 0L

    /**
     * This page is there now, at [at] pixels from its beginning. A page that only changes its
     * address while one reads on in it (the next part of a long list) isn't another one for the eyes,
     * nor is the next short video that the finger pushed there: [touchedAt], when it was last put down.
     */
    fun page(page: String, at: Int, now: Long, touchedAt: Long = 0) {
        if (page == this.page) return
        this.page = page
        if (push > 0 && touchedAt == push && now - push < NEXT) return
        if (at <= 0) begin(now) else late = true
    }

    private fun begin(now: Long) {
        late = false
        shown = true
        moved = 0
        since = now
    }

    /** The page moved [by] pixels to [at]; [touchedAt]: when a finger was last put on it, for pages move by themselves too. */
    fun moved(by: Int, at: Int, step: Int, touchedAt: Long, now: Long) {
        if (late && at <= 0) begin(now)
        if (!shown || late || touchedAt < since) return
        moved = if (moved > 0 == by > 0) moved + by else by
        if (moved > step) shown = false
    }

    /** A finger put down at [touchedAt] pushed the page up. Pages that move only a part of themselves, like a video on YouTube, say nothing about it. */
    fun pushed(touchedAt: Long) {
        push = touchedAt
        if (!late && touchedAt >= since) shown = false
    }

    private companion object {
        /** Milliseconds from the finger to the next video, with the time until it is found. */
        const val NEXT = 4000L
    }
}
