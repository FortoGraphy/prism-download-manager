package app.prism.mobile.gallery

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import app.prism.mobile.core.ffi.Motion
import app.prism.mobile.core.ffi.Theme
import app.prism.mobile.i18n.I18n
import app.prism.mobile.theme.Look
import app.prism.mobile.theme.PrismTheme

/**
 * Every shared component with made-up data, to look at and to take pictures of:
 *
 *     adb shell am start -n app.prism.mobile/.gallery.GalleryActivity --es theme light --es accent amber --es part hero
 *
 * Extras: `theme` (dark, light), `accent`, `scale` (int), `lang` (cs, en), `part` (hero, controls, rows),
 * `still` (boolean: nothing moves), `beams` (int).
 */
class GalleryActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        I18n.use(assets, intent.getStringExtra("lang") ?: "cs")
        val look = Look(
            theme = when (intent.getStringExtra("theme")) {
                "light" -> Theme.LIGHT
                "dark" -> Theme.DARK
                else -> Theme.SYSTEM
            },
            accent = intent.getStringExtra("accent") ?: "prism",
            scale = intent.getIntExtra("scale", 100),
            motion = if (intent.getBooleanExtra("still", false)) Motion.REDUCED else Motion.FULL,
        )
        setContent { PrismTheme(look) { Gallery(intent.getStringExtra("part") ?: "hero", intent.getIntExtra("beams", 3)) } }
    }
}
