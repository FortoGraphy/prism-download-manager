package app.prism.mobile.hero

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Presence
import app.prism.mobile.components.press
import androidx.compose.foundation.shape.RoundedCornerShape
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberClock
import app.prism.mobile.format.speedParts
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.PrismColors
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * One beam from the prism: a running download. The numbers are read only while drawing, so a
 * new value draws the picture again and nothing else.
 */
@Stable
class Beam(val id: String, val ray: Int, seen: Boolean = false) {
    /** 0–1, or below 0 when the size isn't known. */
    var fraction by mutableFloatStateOf(-1f)
    var speed by mutableLongStateOf(0L)

    /** Bytes really come: only then light runs along the beam. */
    var flowing by mutableStateOf(false)

    /** It is all here: light runs along the beam once, to its end. */
    var ended by mutableStateOf(false)

    // How much of the way the beam has shot out, 0–1. New downloads start at 0; one that was seen already stands.
    internal val grown = Animatable(if (seen) 1f else 0f)
    internal val last = Animatable(0f)
    internal val path = Path()
    internal val measure = PathMeasure()
    internal var length = 0f
    internal var builtTo = Float.NaN
    internal var builtFor = 0L
}

/**
 * The sign of the app: white light enters the prism and leaves it as one beam for each running
 * download, which ends as its progress bar. [rows] are the texts of the downloads in the order
 * of [beams] (usually [BeamRow]); the drawing follows their height, so large text fits.
 *
 * Drawing allocates nothing: paths and brushes are kept and only rebuilt when their numbers
 * change, and frames are asked for only while something moves.
 *
 * @param dim offline: the light is weak.
 * @param still something lies over it, or the phone is warm: the light stands.
 */
@Composable
fun PrismHero(
    beams: List<Beam>,
    speed: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    dim: Boolean = false,
    still: Boolean = false,
    description: String = "",
    rows: @Composable (Int) -> Unit,
) {
    val colors = Prism.colors
    val motion = Prism.motion
    val density = LocalDensity.current
    val drawing = remember(colors, density) { HeroDrawing(colors, density.density) }
    // 15 pictures a second are enough for a soft flow, and the phone rests in between.
    val lit = motion.moves && !still
    val clock = rememberClock(lit && beams.any { it.flowing }, 60)
    // At rest a short fan of the spectrum leaves the prism; it turns into the beams of downloads.
    val fan = animateFloatAsState(if (beams.isEmpty() && !dim) 1f else 0f, if (motion.moves) tween(420, easing = app.prism.mobile.theme.Motion.OUT) else tween(100), label = "fan")
    for (b in beams) key(b.id) {
        LaunchedEffect(b) { if (motion.moves) b.grown.animateTo(1f, tween(320, easing = app.prism.mobile.theme.Motion.OUT)) else b.grown.snapTo(1f) }
        LaunchedEffect(b, b.ended) { if (b.ended && motion.moves && !still) b.last.animateTo(1f, tween(560, easing = LinearEasing)) }
    }
    Layout(
        contents = listOf({ Box(Modifier.clearAndSetSemantics { if (description.isNotEmpty()) contentDescription = description }) { speed() } }, { for (i in beams.indices) key(beams[i].id) { Box { rows(i) } } }),
        modifier = modifier.fillMaxWidth().drawBehind { with(drawing) { draw(beams, clock, dim, motion.moves, if (lit && !Presence.calm) 1f else 0.4f, fan) } },
    ) { (speedPart, rowParts), constraints ->
        // The design is 390 wide; a narrower phone gets the same picture a little smaller.
        val width = constraints.maxWidth
        val u = min(1f, width / (HeroGeometry.WIDTH * density.density)) * density.density
        val x0 = (HeroGeometry.X0 * u).roundToInt()
        val right = width - ((HeroGeometry.WIDTH - HeroGeometry.X1) * u).roundToInt()
        val speedX = ((HeroGeometry.PX + 72) * u).roundToInt()
        val speedPlaced = speedPart.first().measure(Constraints(maxWidth = max(0, width - speedX - (12 * u).roundToInt())))
        val rowsPlaced = rowParts.map { it.measure(Constraints.fixedWidth(width - x0)) }
        // Under the white beam, which comes in at the height of the prism's middle.
        val speedY = (HeroGeometry.SPEED * u).roundToInt()
        var bar = max((HeroGeometry.FIRST - HeroGeometry.STEP) * u, speedY + speedPlaced.height - 20 * u)
        val tops = IntArray(rowsPlaced.size)
        val bars = FloatArray(rowsPlaced.size)
        for (i in rowsPlaced.indices) {
            tops[i] = (bar + (HeroGeometry.STEP - 54) * u).roundToInt()
            bar = tops[i] + max(44 * u, rowsPlaced[i].height.toFloat()) + 10 * u
            bars[i] = bar
        }
        val height = if (beams.isEmpty()) max(HeroGeometry.IDLE_HEIGHT * u, speedY + speedPlaced.height.toFloat()) else bar + 24 * u
        drawing.arrange(width.toFloat(), u, right.toFloat(), bars)
        layout(width, height.roundToInt()) {
            speedPlaced.place(speedX, speedY)
            rowsPlaced.forEachIndexed { i, p -> p.place(x0, tops[i]) }
        }
    }
}

/** The rays of the fan at rest: violet, blue, teal, amber, red, as on the tile of Prism Tube. */
private val FAN = intArrayOf(0, 2, 4, 6, 7)

/** The light of a finished one, in pieces that get weaker. */
private const val TAIL = 12

/** What the drawing keeps between frames. */
private class HeroDrawing(private val c: PrismColors, private val density: Float) {
    // Written by layout, read by drawing.
    private var version by mutableLongStateOf(0L)
    private var width = 0f
    private var u = density
    private var right = 0f
    private var bars = FloatArray(0)

    private val prism = Path()
    private var glass: Brush? = null
    private var light: Brush? = null
    private var lightFrom = Offset.Zero
    private var lightTo = Offset.Zero
    private val body = c.prismBody.copy(alpha = 0.78f)
    private val edge = c.prismGlass.copy(alpha = 0.85f)
    private val shine = Color.White.copy(alpha = 0.75f)
    private val strokes = HashMap<Int, Stroke>()
    private val fans = arrayOfNulls<Brush>(FAN.size)

    fun arrange(width: Float, u: Float, right: Float, bars: FloatArray) {
        if (width == this.width && u == this.u && right == this.right && bars.contentEquals(this.bars)) return
        if (u != this.u) strokes.clear()
        this.width = width
        this.u = u
        this.right = right
        this.bars = bars
        val px = HeroGeometry.PX * u
        val py = HeroGeometry.PY * u
        val ps = HeroGeometry.PS * u
        prism.rewind()
        prism.moveTo(px, py - ps * 0.56f)
        prism.lineTo(px + ps * 0.62f, py + ps * 0.5f)
        prism.lineTo(px - ps * 0.62f, py + ps * 0.5f)
        prism.close()
        glass = Brush.linearGradient(
            0f to c.prismGlass.copy(alpha = 0.46f), 0.5f to c.prismGlass.copy(alpha = 0.08f), 1f to c.prismGlass.copy(alpha = 0.26f),
            start = Offset(px - ps * 0.4f, py - ps * 0.56f), end = Offset(px + ps * 0.5f, py + ps * 0.5f),
        )
        lightFrom = Offset(width, py - ps * 0.34f)
        lightTo = Offset(px + ps * 0.27f, py - ps * 0.06f)
        light = Brush.linearGradient(listOf(c.beam.copy(alpha = 0f), c.beam), lightFrom, lightTo)
        for (i in FAN.indices) {
            val sx = HeroGeometry.startX(FAN.size - 1 - i, FAN.size) * u
            fans[i] = Brush.horizontalGradient(0f to Color.Transparent, 0.25f to c.spectrum[FAN[i]].copy(alpha = 0.16f), 1f to c.spectrum[FAN[i]].copy(alpha = 0.75f), startX = 0f, endX = sx)
        }
        version++
    }

    /** Widths go in quarters of a dp, so there are only a few strokes. */
    private fun stroke(dp: Float): Stroke {
        val quarters = (dp * 4).roundToInt()
        return strokes[quarters] ?: Stroke(quarters / 4f * u, cap = StrokeCap.Round, join = StrokeJoin.Round).also { strokes[quarters] = it }
    }

    fun DrawScope.draw(beams: List<Beam>, clock: androidx.compose.runtime.FloatState, dim: Boolean, moves: Boolean, shining: Float, fan: androidx.compose.runtime.State<Float>) {
        val now = version
        // Without a width every step along a beam is 0 long, and the loops below would never end.
        if (u <= 0f) return
        val n = min(beams.size, bars.size)
        val strength = if (dim) 0.12f else 1f
        light?.let { drawLine(it, lightFrom, lightTo, 4 * u, StrokeCap.Round, alpha = strength) }
        if (fan.value > 0f) fan(fan.value)
        // The first beam lies on top.
        for (i in n - 1 downTo 0) beam(beams[i], i, n, now, clock, strength, moves, shining)
        drawPath(prism, body)
        glass?.let { drawPath(prism, it) }
        drawPath(prism, edge, style = stroke(2f))
    }

    /** Five thin rays from the side where beams leave, lost in the background before the edge. */
    private fun DrawScope.fan(strength: Float) {
        val n = FAN.size
        for (i in 0 until n) {
            val sx = HeroGeometry.startX(n - 1 - i, n) * u
            val sy = HeroGeometry.startY(n - 1 - i, n) * u
            // They spread as they go, the violet one the least.
            val ey = sy + (6f + i * 8f) * u
            // With the first beam they draw back into the prism.
            val ex = sx - sx * strength
            val y = sy + (ey - sy) * strength
            fans[i]?.let { drawLine(it, Offset(sx, sy), Offset(ex, y), 2f * u, StrokeCap.Round, alpha = strength) }
        }
    }

    private fun DrawScope.beam(b: Beam, i: Int, n: Int, now: Long, clock: androidx.compose.runtime.FloatState, strength: Float, moves: Boolean, shining: Float) {
        val y = bars[i]
        val x0 = HeroGeometry.X0 * u
        val color = c.ray(b.ray)
        val speed = b.speed.toFloat()
        val known = b.fraction >= 0f
        val end = x0 + (right - x0) * (if (known) b.fraction.coerceIn(0f, 1f) else 0.06f)
        if (end < right) drawLine(c.track, Offset(end, y), Offset(right, y), 5 * u, StrokeCap.Round)
        val built = now * 31 + n * 7 + i
        if (b.builtTo != end || b.builtFor != built) {
            b.builtTo = end
            b.builtFor = built
            val sx = HeroGeometry.startX(i, n) * u
            val sy = HeroGeometry.startY(i, n) * u
            val lane = HeroGeometry.lane(i) * u
            b.path.rewind()
            b.path.moveTo(sx, sy)
            b.path.cubicTo(lane + 4 * u, sy + 10 * u, lane, sy + 26 * u, lane, HeroGeometry.LEFT_Y * u + 26 * u)
            b.path.lineTo(lane, y - 12 * u)
            b.path.quadraticTo(lane, y, lane + 12 * u, y)
            b.path.lineTo(max(end, lane + 12 * u), y)
            b.measure.setPath(b.path, false)
            b.length = b.measure.length
        }
        val grown = b.grown.value
        val width = HeroGeometry.width(speed)
        if (grown < 1f) {
            // Shooting out: points along the way. Only for the first 320 ms.
            shoot(b, color, width, grown, strength)
            return
        }
        drawPath(b.path, color, 0.2f * strength, stroke(max(9f, min(14f, 9f + speed / 4_000_000f))))
        drawPath(b.path, color, strength, stroke(width))
        if (b.flowing && moves) {
            val period = HeroGeometry.DASH * u
            var at = clock.floatValue / HeroGeometry.flowSeconds(speed) % 1f * period
            while (at < b.length - 3 * u) {
                drawLine(shine, b.measure.getPosition(at), b.measure.getPosition(at + 3 * u), 1.6f * u, StrokeCap.Round, alpha = strength * shining)
                at += period
            }
        }
        val run = b.last.value
        if (run > 0f && run < 1f) {
            val head = b.length * run
            for (k in 0 until TAIL) {
                val from = head - (k + 1) * 6 * u
                if (from < 0f) break
                drawLine(Color.White, b.measure.getPosition(from), b.measure.getPosition(from + 6 * u), width * u, StrokeCap.Round, alpha = strength * (1f - k / TAIL.toFloat()) * 0.85f)
            }
        }
        if (known) drawLine(c.beamHead, Offset(end, y - 6 * u), Offset(end, y + 6 * u), 3 * u, StrokeCap.Round, alpha = strength)
    }

    private fun DrawScope.shoot(b: Beam, color: Color, width: Float, grown: Float, strength: Float) {
        val to = b.length * grown
        var at = 0f
        val step = 4 * u
        var from = b.measure.getPosition(0f)
        while (at < to) {
            at = min(at + step, to)
            val next = b.measure.getPosition(at)
            drawLine(lerp(color, Color.White, 0.5f * (at / to)), from, next, width * u, StrokeCap.Round, alpha = strength)
            from = next
        }
    }
}

/** The total speed as a big number, and one line under it ("3 downloads · Wi-Fi"). */
@Composable
fun HeroSpeed(bytesPerSecond: Long, line: String, modifier: Modifier = Modifier, title: String? = null, below: @Composable () -> Unit = {}) {
    val c = Prism.colors
    Column(modifier) {
        if (title != null) {
            Text(title, style = Prism.type.h1, maxLines = 2)
        } else {
            val (number, unit) = speedParts(bytesPerSecond)
            // Beside the prism there is room for text up to 130 %; the line below says the same.
            val d = LocalDensity.current
            androidx.compose.runtime.CompositionLocalProvider(LocalDensity provides Density(d.density, min(d.fontScale, 1.2f))) {
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(5.dp)) {
                    Text(number, Modifier.alignByBaseline(), style = Prism.type.display, maxLines = 1)
                    Text(unit, Modifier.alignByBaseline(), style = Prism.type.h3.copy(fontWeight = androidx.compose.ui.text.font.FontWeight(500)), color = c.text2, maxLines = 1)
                }
            }
        }
        Text(line, Modifier.padding(top = 2.dp), style = Prism.type.small.copy(lineBreak = LineBreak.Heading), color = c.text2, maxLines = 4)
        below()
    }
}

/** Reaches over its place on every side, so what lights up under a finger doesn't touch the letters. */
private fun Modifier.wider(across: Dp, down: Dp) = layout { inside, room ->
    val x = across.roundToPx()
    val y = down.roundToPx()
    val it = inside.measure(room.offset(2 * x, 2 * y))
    layout(it.width - 2 * x, it.height - 2 * y) { it.place(-x, -y) }
}

/**
 * The text of one beam: its name, below it how far and how fast it is, and one button on the
 * right. A tap on the text opens the download.
 */
@Composable
fun BeamRow(
    name: String,
    line: String,
    icon: String,
    action: String,
    onAction: () -> Unit,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
    busy: Boolean = false,
    /** A file name keeps its end with the type; the title of a video is read from its beginning. */
    file: Boolean = true,
    /** Its details stand beside the list. */
    selected: Boolean = false,
) {
    val c = Prism.colors
    Row(modifier.fillMaxWidth().padding(end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).wider(12.dp, 8.dp).press(RoundedCornerShape(12.dp), shrink = false, onClick = onOpen).then(if (selected) Modifier.background(c.accentSoft).semantics { this.selected = selected } else Modifier).padding(12.dp, 8.dp), Arrangement.spacedBy(3.dp)) {
            Text(name, style = Prism.type.bodyStrong, maxLines = 1, overflow = if (file) androidx.compose.ui.text.style.TextOverflow.MiddleEllipsis else androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            Text(line, style = Prism.type.small.copy(fontFeatureSettings = "tnum, cv05"), color = c.text2, maxLines = 1)
        }
        Box(Modifier.padding(start = 12.dp).size(48.dp)) { IconButton(icon, action, onAction, enabled = !busy, tint = c.text) }
    }
}
