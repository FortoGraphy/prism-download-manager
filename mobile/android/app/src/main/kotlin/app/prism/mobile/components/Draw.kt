package app.prism.mobile.components

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay

internal fun Modifier.drawSlider(share: Float, on: Color, track: Color, knob: Color, line: Color) = drawBehind {
    val r = 13.dp.toPx()
    val y = size.height / 2
    val x = r + (size.width - 2 * r) * share
    drawLine(track, Offset(r, y), Offset(size.width - r, y), 5.dp.toPx(), StrokeCap.Round)
    if (share > 0) drawLine(on, Offset(r, y), Offset(x, y), 5.dp.toPx(), StrokeCap.Round)
    drawCircle(Color.Black.copy(alpha = 0.18f), r + 0.5.dp.toPx(), Offset(x, y + 1.dp.toPx()))
    drawCircle(knob, r, Offset(x, y))
    drawCircle(line, r - 0.5.dp.toPx(), Offset(x, y), style = androidx.compose.ui.graphics.drawscope.Stroke(1.dp.toPx()))
}

/**
 * The progress of one download as a ray of light: colour, a soft glow, and a white tick at its
 * end. [fraction] `null` means that the size isn't known; a short piece then wanders along.
 */
@Composable
fun ProgressBeam(fraction: Float?, color: Color, modifier: Modifier = Modifier, height: Dp = 5.dp, active: Boolean = true, label: String? = null) {
    val c = Prism.colors
    val moves = Prism.motion.moves
    val share by rememberShare(fraction)
    val wander = if (fraction == null && active && moves) rememberClock(true, 40) else null
    Box(
        modifier.fillMaxWidth().height(height + 6.dp)
            .semantics { progressBarRangeInfo = if (fraction == null) ProgressBarRangeInfo.Indeterminate else ProgressBarRangeInfo(fraction, 0f..1f) }
            .drawBehind {
                val w = height.toPx()
                val y = size.height / 2
                val a = w / 2
                val b = size.width - w / 2
                drawLine(c.track, Offset(a, y), Offset(b, y), w, StrokeCap.Round)
                val from: Float
                val to: Float
                if (fraction == null) {
                    if (!active) return@drawBehind
                    val at = wander?.let { it.floatValue / 1.5f % 1f } ?: 0.35f
                    from = a + (b - a) * (at * 1.3f - 0.3f).coerceIn(0f, 1f)
                    to = a + (b - a) * (at * 1.3f).coerceIn(0f, 1f)
                } else {
                    if (share <= 0f) return@drawBehind
                    from = a
                    to = a + (b - a) * share
                }
                if (active) drawLine(color.copy(alpha = 0.22f), Offset(from, y), Offset(to, y), w * 2.1f, StrokeCap.Round)
                drawLine(color, Offset(from, y), Offset(to, y), w, StrokeCap.Round)
                if (active && fraction != null && share < 1f) drawLine(c.beamHead, Offset(to, y - w), Offset(to, y + w), w * 0.55f, StrokeCap.Round)
            },
    )
}

/**
 * The shape of something that is still loading. It shows only after 300 ms, so quick answers
 * don't blink.
 */
@Composable
fun Skeleton(modifier: Modifier = Modifier, shape: Shape = Radii.small) {
    var shown by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(300)
        shown = true
    }
    if (!shown) {
        Box(modifier)
        return
    }
    val c = Prism.colors
    if (!Prism.motion.moves) {
        Box(modifier.background(c.control, shape).clearAndSetSemantics { })
        return
    }
    val light by rememberInfiniteTransition(label = "skeleton").animateFloat(0.55f, 1f, infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "skeleton")
    Box(modifier.graphicsLayer { alpha = light }.background(c.control, shape).clearAndSetSemantics { })
}

/** The soft light in the corners behind every screen. */
fun Modifier.ambient(canvas: Color, one: Color, two: Color) = drawWithCache {
    val light = Ambient(size, canvas, one, two)
    onDrawBehind { with(light) { draw() } }
}

/** The same light for a screen that covers only a part of the window: it goes on where the one beside it ends. */
@Composable
fun Modifier.ambientHere(): Modifier {
    val c = Prism.colors
    val window = LocalWindowInfo.current.containerSize
    var at by remember { mutableStateOf(Offset.Zero) }
    return onPlaced { at = it.positionInRoot() }.clipToBounds().drawWithCache {
        val light = Ambient(Size(window.width.toFloat(), window.height.toFloat()), c.canvas, c.ambient1, c.ambient2)
        onDrawBehind { translate(-at.x, -at.y) { with(light) { draw() } } }
    }
}

/**
 * The same light once more over the top edge, fading out downwards: what scrolls under the clock
 * disappears there instead of mixing with it, and at rest nothing of this can be seen.
 *
 * @param window The size [ambient] was drawn in; this stands in its top left corner.
 * @param solid The part of the height that covers everything.
 */
internal fun Modifier.ambientEdge(window: Size, canvas: Color, one: Color, two: Color, solid: Float = 0.7f) =
    graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithCache {
        val light = Ambient(window, canvas, one, two)
        val mask = Brush.verticalGradient(0f to Color.Black, solid to Color.Black, 1f to Color.Transparent)
        onDrawBehind {
            with(light) { draw() }
            drawRect(mask, blendMode = BlendMode.DstIn)
        }
    }

/**
 * The same light over the bottom edge: what scrolls under the bar is gone where the bar begins.
 * This stands at the bottom of the window; the first [fades] of its height is the way there.
 */
internal fun Modifier.ambientFoot(window: Size, canvas: Color, one: Color, two: Color, fades: Dp) =
    graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithCache {
        val light = Ambient(window, canvas, one, two)
        val mask = Brush.verticalGradient(0f to Color.Transparent, (fades.toPx() / size.height).coerceIn(0f, 1f) to Color.Black, 1f to Color.Black)
        onDrawBehind {
            translate(0f, size.height - window.height) { with(light) { draw() } }
            drawRect(mask, blendMode = BlendMode.DstIn)
        }
    }

private class Ambient(private val window: Size, private val canvas: Color, one: Color, two: Color) {
    private val a = Brush.radialGradient(listOf(one, Color.Transparent), Offset(window.width * 0.18f, -window.height * 0.02f), window.maxDimension * 0.55f)
    private val b = Brush.radialGradient(listOf(two, Color.Transparent), Offset(-window.width * 0.05f, window.height * 1.02f), window.maxDimension * 0.5f)

    fun DrawScope.draw() {
        drawRect(canvas, size = window)
        drawRect(a, size = window)
        drawRect(b, size = window)
    }
}

/** What scrolls under a title fades away there instead of being cut. [scrolled]: how far it is from its beginning, in px. */
internal fun Modifier.fadeTop(scrolled: () -> Int): Modifier =
    graphicsLayer { compositingStrategy = if (scrolled() > 0) CompositingStrategy.Offscreen else CompositingStrategy.Auto }.drawWithContent {
        drawContent()
        val at = scrolled()
        val high = 24.dp.toPx()
        if (at > 0) drawRect(Brush.verticalGradient(0f to Color.Black.copy(alpha = (1f - at / high).coerceIn(0f, 1f)), (high / size.height).coerceIn(0f, 1f) to Color.Black), blendMode = BlendMode.DstIn)
    }

/** The lower edge of what stays over a list: the rows under it don't end in a straight cut. */
internal fun Modifier.fadeBottom(high: Dp): Modifier = graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithContent {
    drawContent()
    val from = (1f - high.toPx() / size.height).coerceIn(0f, 1f)
    drawRect(Brush.verticalGradient(from to Color.Black, 1f to Color.Transparent), blendMode = BlendMode.DstIn)
}

/** The same for a long list. */
internal fun LazyListState.scrolled(): Int = if (firstVisibleItemIndex > 0) Int.MAX_VALUE / 2 else firstVisibleItemScrollOffset
