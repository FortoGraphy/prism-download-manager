package app.prism.mobile.feature.player

import android.content.Context
import app.prism.mobile.core.ffi.AppSettings
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Small choices made right in the player; the rest is in the settings of the app. */
data class PlayerChoices(
    /** Captions in per cent of their usual size. */
    val captionSize: Int = 100,
    /** The user turned captions of files off, or chose this language last. */
    val captionsOff: Boolean = false,
    val captionLanguage: String? = null,
    /** On the full screen the picture fills it and its edges are cut off. */
    val fill: Boolean = false,
)

class PlayerPrefs(context: Context) {
    private val file by lazy { context.getSharedPreferences("player", Context.MODE_PRIVATE) }
    private val _now by lazy {
        MutableStateFlow(
            PlayerChoices(file.getInt("captionSize", 100).coerceIn(SIZES.first(), SIZES.last()), file.getBoolean("captionsOff", false), file.getString("captionLanguage", null), file.getBoolean("fill", false)),
        )
    }
    val now: StateFlow<PlayerChoices> get() = _now

    fun change(how: PlayerChoices.() -> PlayerChoices) {
        val new = _now.value.how()
        if (new == _now.value) return
        _now.value = new
        file.edit().putInt("captionSize", new.captionSize).putBoolean("captionsOff", new.captionsOff).putString("captionLanguage", new.captionLanguage).putBoolean("fill", new.fill).apply()
    }

    companion object {
        val SIZES = listOf(75, 100, 125, 150, 200)
    }
}

/** What the settings of the app say about playing. */
data class PlayerLook(
    val swipe: Boolean = true,
    /** Seconds of one skip. */
    val skip: Int = 10,
    /** The speed while a finger holds the picture, 0 = holding does nothing. */
    val hold: Float = 2f,
    val remember: Boolean = true,
    val background: Boolean = true,
    val tubeBackground: Boolean = true,
    val tubePip: Boolean = true,
    val autoplay: Boolean = true,
) {
    /** Leaving the app with a video: a small window. Files have one switch for all playing without the app. */
    fun pip(s: Playing) = if (s.track.source is Source.File) background else tubePip

    companion object {
        fun of(s: AppSettings?): PlayerLook {
            val p = s?.mobile?.player ?: return PlayerLook()
            val t = s.mobile.tube
            return PlayerLook(p.swipe, p.skipSecs.toInt().coerceIn(1, 600), p.holdSpeed.toFloat().coerceIn(0f, 4f), p.remember, p.background, t.background, t.pip, t.autoplay)
        }
    }
}
