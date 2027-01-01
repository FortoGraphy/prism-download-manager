package app.prism.mobile.nav

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberShare
import app.prism.mobile.core.PrismStore
import app.prism.mobile.core.isActive
import app.prism.mobile.feature.send.send
import app.prism.mobile.format.numbers
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** How much of everything that runs is here: by the bytes, or by the shares when a size isn't known. */
private fun PrismStore.whole(): Float {
    val running = items.value.all.filter { it.status.isActive() && it.hold == null }.map { numbers(it, progress(it.id).value) }
    if (running.isEmpty()) return 0f
    val bytes = running.sumOf { it.total ?: 0L }
    return if (bytes > 0 && running.all { it.total != null }) (running.sumOf { it.done }.toDouble() / bytes).toFloat().coerceIn(0f, 1f)
    else running.sumOf { (it.fraction ?: 0f).toDouble() }.toFloat() / running.size
}

/**
 * The icon of Downloads: how many run, a thin ring with how far they are, and a ray that flies to
 * it when a new one begins. Without movement it only lights up.
 */
@Composable
internal fun DownloadsIcon(ink: Color) {
    val app = LocalApp.current
    val c = Prism.colors
    val motion = Prism.motion
    val a by app.store.activity.collectAsStateWithLifecycle()
    val count = a.downloading.toInt()
    var part by remember { mutableFloatStateOf(0f) }
    val life = LocalLifecycleOwner.current
    LaunchedEffect(count > 0, life) {
        if (count > 0) life.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            app.store.beat.collect { part = app.store.whole() }
        }
    }
    val there by animateFloatAsState(if (count > 0) 1f else 0f, motion.fade(), label = "ring")
    val arc by rememberShare(part)
    val ray = remember { Animatable(1f) }
    val glow = remember { Animatable(0f) }
    val beat = app.slips.beat
    var seen by rememberSaveable { mutableIntStateOf(beat) }
    LaunchedEffect(beat) {
        if (beat == seen) return@LaunchedEffect
        seen = beat
        if (motion.moves) {
            ray.snapTo(0f)
            ray.animateTo(1f, tween(520))
        }
        glow.snapTo(1f)
        glow.animateTo(0f, tween(if (motion.moves) 700 else 1200))
    }
    Box(Modifier.size(36.dp, 32.dp), Alignment.Center) {
        Canvas(Modifier.size(32.dp)) {
            ring(there, arc, c.track, c.accent)
            val r = size.minDimension / 2 - 1.dp.toPx()
            if (glow.value > 0f) drawCircle(Brush.radialGradient(listOf(c.accent.copy(alpha = 0.55f * glow.value), Color.Transparent), center, r * 1.7f), r * 1.7f)
            val t = ray.value
            if (t < 1f) {
                // From the slip over the bar down into the icon.
                val from = Offset(center.x + 150.dp.toPx(), center.y - 110.dp.toPx())
                fun on(x: Float) = Offset(from.x + (center.x - from.x) * x, from.y + (center.y - from.y) * x)
                val head = on(t)
                val tail = on((t - 0.35f).coerceAtLeast(0f))
                drawLine(Brush.linearGradient(listOf(Color.Transparent, c.accent), tail, head), tail, head, 3.dp.toPx(), StrokeCap.Round)
                drawCircle(if (c.dark) Color.White else c.accent, 2.5.dp.toPx(), head)
            }
        }
        Icon("download", null, size = (23 - 5 * there).dp, tint = if (count > 0) c.accent else ink)
        if (count > 0) Box(
            Modifier.align(Alignment.TopEnd).offset(x = 5.dp, y = (-3).dp).clearAndSetSemantics { }.testTag("tab.downloads.count").defaultMinSize(16.dp, 16.dp).background(c.accentSolid, Radii.pill).border(1.5.dp, c.overlay, Radii.pill).padding(horizontal = 4.dp),
            Alignment.Center,
        ) { Text(if (count > 99) "99" else "$count", style = Prism.type.caption.copy(fontSize = 10.sp, lineHeight = 14.sp), color = c.onAccent, maxLines = 1) }
    }
}

/** A thin ring with how far something is; [there] is how much of the ring itself is on the screen. */
private fun DrawScope.ring(there: Float, part: Float, track: Color, ink: Color) {
    if (there <= 0f) return
    val r = size.minDimension / 2 - 1.dp.toPx()
    val line = 2.5.dp.toPx()
    val box = Size(2 * r, 2 * r)
    val at = Offset(center.x - r, center.y - r)
    drawArc(track.copy(alpha = track.alpha * there), 0f, 360f, false, at, box, style = Stroke(line))
    // A little is always there, so it's seen that something runs.
    drawArc(ink.copy(alpha = there), -90f, 360f * part.coerceIn(0.04f, 1f), false, at, box, style = Stroke(line, cap = StrokeCap.Round))
}

/** The icon of Prism Send: the same ring while files come or go, also under the other tabs. */
@Composable
internal fun SendIcon(ink: Color) {
    val c = Prism.colors
    val state by LocalApp.current.send.state.collectAsStateWithLifecycle()
    val part = state.part
    val there by animateFloatAsState(if (part != null) 1f else 0f, Prism.motion.fade(), label = "ring")
    val arc by animateFloatAsState(part ?: 0f, Prism.motion.move(), label = "part")
    // As large as the other icons, so nothing around it moves; the ring reaches over it.
    Box(Modifier.size(23.dp).then(if (part != null) Modifier.testTag("tab.send.busy") else Modifier), Alignment.Center) {
        Canvas(Modifier.requiredSize(32.dp)) { ring(there, arc, c.track, c.accent) }
        Icon(Tab.Send.icon, null, size = (23 - 5 * there).dp, tint = if (part != null) c.accent else ink)
    }
}
