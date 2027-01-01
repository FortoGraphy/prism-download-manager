package app.prism.mobile.nav

import android.app.Activity
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker

/** How the width of the window (never the kind of device) decides the layout. */
enum class Width {
    /** Under 600 dp: the bar at the bottom, sheets from the bottom. */
    Compact,

    /** 600–839 dp: a rail with icons, dialogs in the middle. */
    Medium,

    /** From 840 dp: a rail with names and two columns. */
    Expanded;

    companion object {
        fun of(width: Dp) = if (width < 600.dp) Compact else if (width < 840.dp) Medium else Expanded
    }
}

/**
 * The window a screen is in. [hinge] is where its display folds, in the window's pixels, also
 * when it lies flat: two columns meet there. [tabletop] is it half open and lying (picture
 * above, controls below), [book] half open and held like a book.
 */
@Immutable
data class Window(
    val width: Width = Width.Compact,
    /** A phone on its side: little height, so the prism goes to the left of the list. */
    val low: Boolean = false,
    val hinge: android.graphics.Rect? = null,
    val tabletop: Boolean = false,
    val book: Boolean = false,
)

val LocalWindow = compositionLocalOf { Window() }

/**
 * What the screen must leave free: the system's bars, the app's own bar and the small player.
 * Lists give it to `contentPadding`, so their rows still run under the glass.
 */
val LocalSpace = compositionLocalOf { PaddingValues(0.dp) }

@Composable
internal fun rememberFold(activity: Activity?): FoldingFeature? {
    if (activity == null) return null
    val fold by produceState<FoldingFeature?>(null, activity) {
        WindowInfoTracker.getOrCreate(activity).windowLayoutInfo(activity).collect { info ->
            value = info.displayFeatures.filterIsInstance<FoldingFeature>().firstOrNull()
        }
    }
    return fold
}
