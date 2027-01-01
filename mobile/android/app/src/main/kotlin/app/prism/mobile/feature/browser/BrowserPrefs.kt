package app.prism.mobile.feature.browser

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** Where links to YouTube open. [Ask] until the user chose once. */
internal enum class YouTube { Ask, Tube, Web }

/** Choices from the browser's own menu that the core has no setting for. */
internal class BrowserPrefs(context: Context) {
    private val prefs = context.getSharedPreferences("browser", Context.MODE_PRIVATE)

    private var size by mutableIntStateOf(prefs.getInt("textSize", 100))
    private var dark by mutableStateOf(prefs.getBoolean("darkPages", false))
    private var tube by mutableStateOf(YouTube.entries.firstOrNull { it.name == prefs.getString("youtube", null) } ?: YouTube.Ask)

    /** Percent, on top of the system's text size. */
    var textSize: Int
        get() = size
        set(v) {
            size = v.coerceIn(50, 200)
            prefs.edit().putInt("textSize", size).apply()
        }

    /** Pages without a dark look of their own are darkened too. */
    var darkPages: Boolean
        get() = dark
        set(v) {
            dark = v
            prefs.edit().putBoolean("darkPages", v).apply()
        }

    var youTube: YouTube
        get() = tube
        set(v) {
            tube = v
            prefs.edit().putString("youtube", v.name).apply()
        }

    /** Private tabs were open: the next start deletes what they left behind. */
    var leftovers: Boolean
        get() = prefs.getBoolean("leftovers", false)
        set(v) = prefs.edit().putBoolean("leftovers", v).apply()
}
