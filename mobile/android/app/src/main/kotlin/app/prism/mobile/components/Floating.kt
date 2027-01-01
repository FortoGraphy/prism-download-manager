package app.prism.mobile.components

import androidx.compose.animation.core.animateOffsetAsState
import androidx.compose.animation.core.snap
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.i18n.t
import app.prism.mobile.theme.Prism
import kotlin.math.abs

/** What floats stands this high over the bar. */
val OVER_BAR = 14.dp

/**
 * The plate of what stands over the bar for a while: a message, the slip of a download, the buttons
 * of a selection, the small player. It is solid, so its words are read over a list and any web page.
 */
@Composable
fun Modifier.floats(shape: Shape): Modifier {
    val c = Prism.colors
    // On a light ground a full shadow would lie over the bar under it like a stain.
    val dim = if (c.dark) Color.Black else Color.Black.copy(alpha = 0.45f)
    return (if (Prism.motion.shadows) shadow(if (c.dark) 14.dp else 10.dp, shape, clip = false, ambientColor = dim, spotColor = dim) else this)
        .clip(shape).background(c.overlay).border(1.dp, c.line2, shape)
}

/** Pulled down or aside it goes away; a tap on it does nothing. */
@Composable
internal fun Modifier.putAway(what: Any?, onAway: () -> Unit): Modifier {
    var pull by remember(what) { mutableStateOf(Offset.Zero) }
    var held by remember(what) { mutableStateOf(false) }
    val at by animateOffsetAsState(pull, if (held) snap() else Prism.motion.move(), label = "pull")
    val away by rememberUpdatedState(onAway)
    return graphicsLayer {
        translationX = at.x
        translationY = at.y.coerceAtLeast(0f)
        alpha = 1 - ((abs(at.x) + at.y.coerceAtLeast(0f)) / 260.dp.toPx()).coerceAtMost(0.7f)
    }.pointerInput(what) {
        detectDragGestures(
            { held = true },
            {
                held = false
                if (pull.y > 26.dp.toPx() || abs(pull.x) > 72.dp.toPx()) away() else pull = Offset.Zero
            },
            {
                held = false
                pull = Offset.Zero
            },
        ) { change, by ->
            change.consume()
            pull += by
        }
    }
}

/** The cross at the end of what floats: everybody sees that it can be put away. */
@Composable
internal fun FloatClose(onClick: () -> Unit) = IconButton("close", t("Close"), onClick, Modifier.testTag("float.close"), iconSize = 18.dp, size = 44.dp)
