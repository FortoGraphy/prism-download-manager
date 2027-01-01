package app.prism.mobile.feature.send

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.compose.currentStateAsState
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.Presence
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberClock
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Device
import app.prism.mobile.core.ffi.DeviceKind
import app.prism.mobile.core.ffi.Transfer
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin
import kotlinx.coroutines.delay

/** Where the others stand around this device: the angle and the distance for a phone 390 dp wide. */
private val PLACES = listOf(-133.0 to 126f, -45.0 to 128f, 36.0 to 124f, 174.0 to 112f, -90.0 to 134f)

/** The outer ring for the same width, and the half of the height with the marks around it. */
private const val FAR = 148f
private const val HALF = 172f

/** Seconds for one turn of the light, which begins at the top. */
internal const val TURN = 4f

/** A screen that is left open must not draw for good. */
private const val PATIENCE = 30_000L

/** Seconds until the light that has turned by [turned] degrees comes over a device at [angle]. */
internal fun wait(angle: Double, turned: Float): Float = ((angle + 90 - turned).mod(360.0) / 360 * TURN).toFloat()

/** More devices than this are listed under the radar. */
internal val ON_RADAR = PLACES.size

internal fun DeviceKind.icon() = when (this) {
    DeviceKind.PHONE -> "phone"
    DeviceKind.COMPUTER -> "monitor"
    DeviceKind.OTHER -> "wifi"
}

internal fun Transfer.fraction(): Float = if (total == 0uL) 0f else (done.toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f)

/**
 * This device in the middle, the others around it. While Prism looks for them a light goes around;
 * another one runs along the line to the device that is being sent to.
 */
@Composable
internal fun Radar(state: Sent, pick: (Device) -> Unit, modifier: Modifier = Modifier) {
    val c = Prism.colors
    val moves = Prism.motion.moves
    val via by LocalApp.current.monitors.via.collectAsStateWithLifecycle()
    val looking = state.phase == Sent.Phase.On && state.status?.problem == null
    // Without any connection there is nobody to find.
    val alone = via == Via.None && state.devices.isEmpty()
    val live = (looking || state.phase == Sent.Phase.Starting) && !alone
    val dim by animateFloatAsState(if (live) 1f else 0.45f, Prism.motion.fade(), label = "radar")
    val shown = state.devices.take(ON_RADAR)
    val running = shown.map { state.running(it) != null }
    // Without movement there is no clock for the lines.
    val seconds = rememberClock(moves && running.any { it }, 15)
    val clock = seconds.takeIf { moves && !Presence.calm }
    val seen by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val turns = rememberTurns(looking && !alone && moves && seen == Lifecycle.State.RESUMED, state.round)
    BoxWithConstraints(modifier.fillMaxWidth().graphicsLayer { alpha = dim }) {
        val k = (maxWidth / 390.dp).coerceAtMost(1.2f)
        val x = maxWidth / 2
        val y = HALF.dp * k
        Box(Modifier.fillMaxWidth().height(y * 2)) {
            Rings(k, Modifier.align(Alignment.Center))
            if (turns.there) Sweep(turns, k, Modifier.align(Alignment.Center))
            Box(
                Modifier.matchParentSize().drawBehind {
                    val middle = Offset(x.toPx(), y.toPx())
                    shown.forEachIndexed { i, _ ->
                        if (!running[i]) return@forEachIndexed
                        val to = Offset(middle.x + dx(i, k).toPx(), middle.y + dy(i, k).toPx())
                        beam(middle, to, c.ray(i), if (clock == null) 0f else clock.floatValue / 0.72f % 1f)
                    }
                },
            )
            Plate(Modifier.align(Alignment.Center))
        }
        shown.forEachIndexed { i, d ->
            key(d.id) {
                Node(d, c.ray(i), state.running(d), turns, PLACES[i].first, { pick(d) }, Modifier.offset(x = x + dx(i, k) - NODE / 2).layout { m, space ->
                    val p = m.measure(space.copy(minHeight = 0))
                    val at = (y + dy(i, k)).roundToPx()
                    layout(p.width, p.height) { p.place(0, at - (32.dp + RIM).roundToPx()) }
                })
            }
        }
    }
}

/** The light that goes around: how far it is, how strong, and which start of it this is. */
@Stable
internal class Turns {
    var on by mutableStateOf(false)
    val light = Animatable(0f)

    /** Degrees from the top. */
    var angle by mutableFloatStateOf(0f)
    var start by mutableIntStateOf(0)
    val there by derivedStateOf { on || light.value > 0f }
}

/** Turns while [runs], and at most for a while after [round] has changed. */
@Composable
private fun rememberTurns(runs: Boolean, round: Int): Turns {
    val turns = remember { Turns() }
    LaunchedEffect(runs, round) {
        turns.on = runs
        delay(PATIENCE)
        turns.on = false
    }
    LaunchedEffect(turns.on) { turns.light.animateTo(if (turns.on) 1f else 0f, tween(if (turns.on) 400 else 1200)) }
    LaunchedEffect(turns.there) {
        if (!turns.there) return@LaunchedEffect
        turns.angle = 0f
        turns.start++
        val from = withFrameNanos { it }
        while (true) withFrameNanos { turns.angle = (it - from) / 1e9f / TURN * 360 }
    }
    return turns
}

/** What doesn't move: three rings, the cross and the marks around it. The system keeps it as a picture. */
@Composable
private fun Rings(k: Float, modifier: Modifier) {
    val c = Prism.colors
    val ink = c.accent
    val dark = c.dark
    Box(
        modifier.size(HALF.dp * 2 * k).graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawBehind {
            val r = FAR.dp.toPx() * k
            val thin = 1.dp.toPx()
            drawCircle(Brush.radialGradient(listOf(ink.copy(alpha = if (dark) 0.2f else 0.15f), ink.copy(alpha = if (dark) 0.05f else 0.04f)), center, r), r)
            val cross = ink.copy(alpha = if (dark) 0.16f else 0.2f)
            drawLine(cross, Offset(center.x - r, center.y), Offset(center.x + r, center.y), thin)
            drawLine(cross, Offset(center.x, center.y - r), Offset(center.x, center.y + r), thin)
            for (part in listOf(0.5f, 0.75f)) drawCircle(ink.copy(alpha = if (dark) 0.3f else 0.36f), r * part, style = Stroke(thin))
            drawCircle(ink.copy(alpha = if (dark) 0.55f else 0.6f), r, style = Stroke(1.2.dp.toPx()))
            for (i in 0 until 72) {
                val main = i % 6 == 0
                val a = i * PI / 36
                val way = Offset(cos(a).toFloat(), sin(a).toFloat())
                val from = r + 3.dp.toPx()
                drawLine(ink.copy(alpha = if (main) (if (dark) 0.75f else 0.8f) else if (dark) 0.4f else 0.45f), center + way * from, center + way * (from + (if (main) 9 else 5).dp.toPx()), 1.2.dp.toPx(), StrokeCap.Round)
            }
        },
    )
}

/** The light. It is drawn once, and the system only turns the picture. */
@Composable
private fun Sweep(turns: Turns, k: Float, modifier: Modifier) {
    val ink = Prism.colors.accent
    val most = if (Prism.colors.dark) 0.5f else 0.36f
    Box(
        modifier.testTag("send.sweep").size(FAR.dp * 2 * k).graphicsLayer {
            // Its edge in front points to the right.
            rotationZ = turns.angle - 90
            alpha = turns.light.value
            compositingStrategy = CompositingStrategy.Offscreen
        }.drawBehind {
            val begin = 290f / 360
            drawCircle(Brush.sweepGradient(0f to ink.copy(alpha = 0f), begin to ink.copy(alpha = 0f), begin + (1 - begin) * 0.6f to ink.copy(alpha = most * 0.3f), 1f to ink.copy(alpha = most)))
            val end = Offset(size.width, center.y)
            drawLine(Brush.linearGradient(listOf(ink.copy(alpha = 0.2f), ink), center, end), center, end, 2.dp.toPx())
        },
    )
}

/** This device. */
@Composable
private fun Plate(modifier: Modifier) {
    val c = Prism.colors
    val shines = Prism.motion.shadows
    Box(
        modifier.size(76.dp).drawBehind {
            val r = size.width / 2
            if (shines) drawCircle(Brush.radialGradient(0.6f to c.accent.copy(alpha = if (c.dark) 0.45f else 0.3f), 1f to c.accent.copy(alpha = 0f), center = center, radius = r * 1.5f), r * 1.5f)
            drawCircle(if (c.dark) c.overlay else c.raised, r)
            drawCircle(c.accent, r - 0.75.dp.toPx(), style = Stroke(1.5.dp.toPx()))
            val prism = Path().apply {
                moveTo(center.x, center.y - 20.dp.toPx())
                lineTo(center.x + 19.dp.toPx(), center.y + 14.dp.toPx())
                lineTo(center.x - 19.dp.toPx(), center.y + 14.dp.toPx())
                close()
            }
            drawPath(prism, c.prismBody)
            drawPath(prism, c.prismGlass, style = Stroke(2.4.dp.toPx(), join = StrokeJoin.Round))
        },
    )
}

private val NODE: Dp = 108.dp

/** Room around a device for the ring of its progress. */
private val RIM: Dp = 6.dp

private fun dx(i: Int, k: Float): Dp = PLACES[i].let { (a, far) -> (cos(a * PI / 180) * far * k).toFloat().dp }
private fun dy(i: Int, k: Float): Dp = PLACES[i].let { (a, far) -> (sin(a * PI / 180) * far * k).toFloat().dp }

private fun DrawScope.beam(from: Offset, to: Offset, color: Color, phase: Float) {
    val way = to - from
    val long = hypot(way.x, way.y).coerceAtLeast(1f)
    val start = from + way * (44.dp.toPx() / long)
    val end = to - way * (36.dp.toPx() / long)
    drawLine(color.copy(alpha = 0.5f), start, end, 2.5.dp.toPx(), StrokeCap.Round)
    val dash = floatArrayOf(10.dp.toPx(), 14.dp.toPx())
    drawLine(color, start, end, 6.dp.toPx(), StrokeCap.Round, PathEffect.dashPathEffect(dash, -phase * (dash[0] + dash[1])))
}

/** The radar as a picture, for who opens Prism Send the first time: the light goes around over a phone, a tablet and a computer. */
@Composable
internal fun RadarPicture(modifier: Modifier = Modifier) {
    val c = Prism.colors
    val k = 94 / FAR
    val turns = rememberTurns(Prism.motion.moves, 0)
    Box(modifier.size(HALF.dp * 2 * k), Alignment.Center) {
        Rings(k, Modifier)
        if (turns.there) Sweep(turns, k, Modifier)
        SHOWN.forEachIndexed { i, (icon, angle) ->
            val ray = c.ray(i)
            Box(
                Modifier.offset((cos(angle * PI / 180) * 82).dp, (sin(angle * PI / 180) * 82).dp).size(46.dp).background(if (c.dark) c.overlay else c.raised, CircleShape)
                    .background(ray.copy(alpha = if (c.dark) 0.24f else 0.16f), CircleShape).border(1.5.dp, ray, CircleShape),
                Alignment.Center,
            ) { if (icon != null) Icon(icon, null, size = 21.dp, tint = c.text) else Tablet(c.text) }
        }
        Plate(Modifier.scale(0.8f))
    }
}

/** Which devices, and where; `null` is the tablet, which has no icon of its own. */
private val SHOWN = listOf("phone" to -145.0, "monitor" to -38.0, null to 62.0)

@Composable
private fun Tablet(ink: Color) = Box(Modifier.size(21.dp).drawBehind {
    val u = size.width / 24
    val line = Stroke(1.75f * u, cap = StrokeCap.Round)
    drawRoundRect(ink, Offset(4 * u, 2.5f * u), Size(16 * u, 19 * u), CornerRadius(2.5f * u), line)
    drawLine(ink, Offset(10.5f * u, 18 * u), Offset(13.5f * u, 18 * u), 1.75f * u, StrokeCap.Round)
})

/** What a long press on a device offers. */
@Composable
internal fun DeviceMenu(open: Boolean, onClose: () -> Unit, d: Device, desk: SendDesk) = Menu(open, onClose) {
    MenuItem(if (d.favourite) t("Remove from favourites") else t("Add to favourites"), { onClose(); desk.favourite(d, !d.favourite) }, "star")
    if (d.manual) MenuItem(t("Remove"), { onClose(); desk.forget(d) }, "trash", danger = true)
}

@Composable
private fun Node(d: Device, color: Color, transfer: Transfer?, turns: Turns, angle: Double, pick: () -> Unit, modifier: Modifier) {
    val c = Prism.colors
    // A ring goes out from it once, when the light comes over it.
    val lit = remember { Animatable(0f) }
    LaunchedEffect(turns.start) {
        lit.snapTo(0f)
        if (!turns.on) return@LaunchedEffect
        delay((wait(angle, turns.angle) * 1000).toLong())
        lit.animateTo(1f, tween(900, easing = LinearOutSlowInEasing))
    }
    val desk = app.prism.mobile.LocalApp.current.send
    var menu by remember { mutableStateOf(false) }
    val name = shown(d.name)
    val said = listOfNotNull(name, d.model, d.address, if (d.favourite) t("Favourite") else null).joinToString(", ")
    val star = if (d.favourite) t("Remove from favourites") else t("Add to favourites")
    val hint = t("Sends something to it")
    Column(
        modifier.width(NODE).testTag("send.device.${d.id}").press(Radii.card, label = hint, longLabel = t("More"), onLongClick = { menu = true }, onClick = pick)
            .semantics(mergeDescendants = true) {
                contentDescription = said
                role = Role.Button
                customActions = listOf(CustomAccessibilityAction(star) { desk.favourite(d, !d.favourite); true })
            },
        Arrangement.spacedBy(5.dp), Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier.padding(top = RIM).size(64.dp).drawBehind {
                val way = lit.value
                if (way > 0f && way < 1f) drawCircle(color, size.width / 2 * (1 + 0.8f * way), alpha = 1 - way, style = Stroke(2.5.dp.toPx()))
            }.drawWithContent {
                drawContent()
                if (transfer != null && transfer.total > 0uL) {
                    val w = 5.dp.toPx()
                    drawArc(color, -90f, 360f * transfer.fraction(), false, Offset(-w / 2, -w / 2), Size(size.width + w, size.height + w), style = Stroke(w, cap = StrokeCap.Round))
                }
            }.background(if (c.dark) c.overlay else c.raised, CircleShape).background(color.copy(alpha = if (c.dark) 0.24f else 0.16f), CircleShape).border(1.5.dp, color, CircleShape),
            Alignment.Center,
        ) {
            Icon(d.kind.icon(), null, size = 27.dp, tint = c.text)
            if (d.favourite) Icon("star", null, Modifier.align(Alignment.TopEnd).offset(6.dp, (-4).dp), size = 16.dp, tint = c.warning)
            DeviceMenu(menu, { menu = false }, d, desk)
        }
        // Rings and light pass behind the name.
        Text(name, Modifier.clearAndSetSemantics {}.background(c.canvas.copy(alpha = 0.74f), Radii.pill).padding(horizontal = 7.dp, vertical = 1.dp), style = Prism.type.smallStrong, maxLines = 1, align = TextAlign.Center)
    }
}
