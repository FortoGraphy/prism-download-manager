package app.prism.mobile.feature.player

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Cue
import app.prism.mobile.format.formatClock
import app.prism.mobile.i18n.I18n
import java.util.Locale

enum class Phase {
    /** The addresses or the file are being found; nothing to show yet. */
    Loading,
    Playing, Paused,
    /** Waits for data. */
    Buffering,
    /** The connection is gone; goes on by itself when it is back. */
    Offline,
    Ended, Failed,
}

/** Why a file can't be played whole, although nothing is wrong with it. */
enum class Lack { Picture, Sound, Both }

enum class Repeat { Off, All, One }

/** When to stop by itself. */
sealed interface Sleep {
    /** [at] is the time of the phone since its start. */
    data class At(val at: Long) : Sleep
    data object EndOfTrack : Sleep
}

@Immutable
data class SoundChoice(val label: String, val language: String?, val from: From) {
    sealed interface From {
        data class Core(val index: Int) : From
        /** A track of the file: its group and its place in it. */
        data class Inside(val group: Int, val track: Int) : From
    }
}

@Immutable
data class CaptionChoice(val label: String, val detail: String?, val language: String?, val from: From) {
    sealed interface From {
        data class Core(val index: Int) : From
        data class File(val path: String) : From
        data class Inside(val group: Int, val track: Int) : From
    }
}

/** One size of the picture. [lines] `null` = automatic, 0 = only the sound; the screen names these two. */
@Immutable
data class QualityChoice(val label: String, val lines: Int?)

/** What is being played, with everything a screen shows but the position. */
@Immutable
data class Playing(
    val track: Track,
    val queue: List<Track>,
    val at: Int,
    val phase: Phase = Phase.Loading,
    /** The user wants it to run; it runs as soon as it can. */
    val wants: Boolean = true,
    val problem: Problem? = null,
    /** The phone can't decode the file: it can be converted or opened elsewhere. */
    val lack: Lack? = null,
    /** What the core says about an online video that plays, but not whole. */
    val notice: app.prism.mobile.core.ffi.Text? = null,
    /** Milliseconds, 0 = not known. */
    val length: Long = 0,
    val live: Boolean = false,
    /** Width by height of the picture, `null` when there is none (yet). */
    val ratio: Float? = null,
    val hasPicture: Boolean = false,
    /** What is inside is known: before that a video is taken for one with a picture. */
    val known: Boolean = false,
    val qualities: List<QualityChoice> = emptyList(),
    /** The index in [qualities]. */
    val quality: Int = -1,
    /** "720p" that is on the screen when the quality is automatic. */
    val shown: String? = null,
    /** Another quality or sound is on its way. */
    val changing: Boolean = false,
    val sounds: List<SoundChoice> = emptyList(),
    val sound: Int = 0,
    val captions: List<CaptionChoice> = emptyList(),
    /** The index in [captions], -1 = off. */
    val caption: Int = -1,
    val speed: Float = 1f,
    val muted: Boolean = false,
    val repeat: Repeat = Repeat.Off,
    val shuffled: Boolean = false,
    val sleep: Sleep? = null,
    val skips: List<SkipPart> = emptyList(),
    val chapters: List<Chapter> = emptyList(),
) {
    val running: Boolean get() = phase == Phase.Playing || phase == Phase.Buffering && wants
    /** Whether a picture belongs on the screen, also while it is still being found. */
    val picture: Boolean get() = hasPicture || !known && !track.music
    val hasNext: Boolean get() = at < queue.lastIndex || repeat == Repeat.All && queue.size > 1
    val hasPrevious: Boolean get() = at > 0 || repeat == Repeat.All && queue.size > 1
    val nextTrack: Track? get() = queue.getOrNull(at + 1) ?: if (repeat == Repeat.All && queue.size > 1) queue.first() else null
    val file: String? get() = (track.source as? Source.File)?.path
}

/** The lines of captions to draw: from the core with their times, or as the file gives them. */
sealed interface Lines {
    data object None : Lines
    class Timed(val cues: List<Cue>) : Lines {
        /** Several lines can stand at the same moment (a dialogue, a sign in the picture). */
        fun at(ms: Long): String? {
            var lo = 0
            var hi = cues.size
            // The first one that starts after the moment.
            while (lo < hi) {
                val mid = (lo + hi) ushr 1
                if (cues[mid].startMs.toLong() <= ms) lo = mid + 1 else hi = mid
            }
            var text: String? = null
            // Lines last a few seconds: twenty before it are more than can still be shown.
            for (i in (lo - 1) downTo maxOf(0, lo - 20)) {
                val c = cues[i]
                if (c.endMs.toLong() > ms) text = if (text == null) c.text else c.text + "\n" + text
            }
            return text
        }
    }
    class Now(val cues: List<androidx.media3.common.text.Cue>) : Lines
}

/** "4:05" of milliseconds. */
internal fun clock(ms: Long): String = formatClock((ms.coerceAtLeast(0) / 1000).toDouble())

/** "Czech" for "cs" in the language of the app; the code itself when nobody knows it. */
internal fun languageName(code: String?): String? {
    if (code.isNullOrBlank() || code == "und") return null
    val app = Locale.forLanguageTag(I18n.language)
    val locale = Locale.forLanguageTag(code.replace('_', '-'))
    val name = locale.getDisplayName(app).ifBlank { code }
    return name.replaceFirstChar { it.titlecase(app) }
}
