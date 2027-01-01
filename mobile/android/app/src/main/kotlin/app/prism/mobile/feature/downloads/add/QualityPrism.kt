package app.prism.mobile.feature.downloads

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.Text
import app.prism.mobile.format.title
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.PrismColors
import kotlin.math.roundToInt

internal class QualityRow(val id: String, val title: String, val note: String, val size: String)

private const val PX = 92f
private const val PY = 44f
private const val PS = 66f
private const val INSET = 52f

/** A prism whose rays are the choices: the picked one shines, the others are dim. */
@Composable
internal fun QualityPrism(title: String, rows: List<QualityRow>, picked: String?, modifier: Modifier = Modifier, onPick: (String) -> Unit) {
    val c = Prism.colors
    // On a phone lying on its side the prism would leave no room for the choices themselves.
    val flat = LocalWindow.current.low
    var bars by remember { mutableStateOf(FloatArray(0)) }
    Layout(
        contents = listOf(
            { Text(title, Modifier.semantics { heading() }, style = Prism.type.h3) },
            { rows.forEachIndexed { i, r -> key(r.id) { Quality(r, c.quality(i, rows.size), r.id == picked) { onPick(r.id) } } } },
        ),
        modifier = modifier.fillMaxWidth().drawBehind {
            val u = density
            if (flat || bars.size != rows.size) return@drawBehind
            val from = Offset(size.width + 12 * u, (PY - PS * 0.42f) * u)
            val to = Offset((PX + PS * 0.27f) * u, (PY - PS * 0.06f) * u)
            drawLine(Brush.linearGradient(listOf(c.beam.copy(alpha = 0f), c.beam), from, to), from, to, 3.5f * u, StrokeCap.Round)
            // The picked one lies on top.
            val order = rows.indices.sortedBy { if (rows[it].id == picked) 1 else 0 }
            for (i in order) {
                val on = rows[i].id == picked
                val path = ray(i, rows.size, bars[i], u)
                val color = c.quality(i, rows.size)
                val width = (7f - 4.2f * i / rows.size) * u
                if (on) drawPath(path, color, 0.28f, Stroke(16 * u, cap = StrokeCap.Round, join = StrokeJoin.Round))
                drawPath(path, color, if (on) 1f else 0.45f, Stroke(width, cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
            val prism = Path().apply {
                moveTo(PX * u, (PY - PS * 0.56f) * u)
                lineTo((PX + PS * 0.62f) * u, (PY + PS * 0.5f) * u)
                lineTo((PX - PS * 0.62f) * u, (PY + PS * 0.5f) * u)
                close()
            }
            drawPath(prism, c.prismBody.copy(alpha = 0.78f))
            drawPath(prism, Brush.linearGradient(0f to c.prismGlass.copy(alpha = 0.46f), 0.5f to c.prismGlass.copy(alpha = 0.08f), 1f to c.prismGlass.copy(alpha = 0.26f), start = Offset((PX - PS * 0.4f) * u, (PY - PS * 0.56f) * u), end = Offset((PX + PS * 0.5f) * u, (PY + PS * 0.5f) * u)))
            drawPath(prism, c.prismGlass.copy(alpha = 0.85f), style = Stroke(2 * u, join = StrokeJoin.Round))
        },
    ) { (titlePart, rowParts), constraints ->
        val u = density
        val x0 = ((if (flat) 12f else INSET) * u).roundToInt()
        val titleX = if (flat) x0 else ((PX + 58) * u).roundToInt()
        val titleY = if (flat) 0 else ((PY - 2) * u).roundToInt()
        val gap = (6 * u).roundToInt()
        val head = titlePart.first().measure(Constraints(maxWidth = (constraints.maxWidth - titleX).coerceAtLeast(0)))
        val placed = rowParts.map { it.measure(Constraints.fixedWidth((constraints.maxWidth - x0).coerceAtLeast(0))) }
        var y = maxOf(if (flat) 0 else ((PY + PS * 0.5f + 18) * u).roundToInt(), titleY + head.height + gap)
        val tops = IntArray(placed.size)
        val middle = FloatArray(placed.size)
        for (i in placed.indices) {
            tops[i] = y
            middle[i] = y + placed[i].height / 2f
            y += placed[i].height + gap
        }
        if (!middle.contentEquals(bars)) bars = middle
        layout(constraints.maxWidth, y) {
            head.place(titleX, titleY)
            placed.forEachIndexed { i, p -> p.place(x0, tops[i]) }
        }
    }
}

private fun PrismColors.quality(i: Int, n: Int): Color = if (n <= 4) ray(i) else spectrum[(i + 1) % spectrum.size]

/** From the left side of the prism, down its own lane and into the middle of its row. */
private fun ray(i: Int, n: Int, y: Float, u: Float): Path = Path().apply {
    val k = 0.95f - (0.16f + 0.66f * (i + 0.5f) / n) * 0.8f
    val sx = (PX - PS * 0.62f * k) * u
    val sy = (PY - PS * 0.56f + PS * 1.06f * k) * u
    val lane = (32f - i * minOf(9f, 27f / n)) * u
    moveTo(sx, sy)
    cubicTo(lane + 4 * u, sy + 8 * u, lane, sy + 20 * u, lane, (PY + PS * 0.5f + 16) * u)
    lineTo(lane, y - 12 * u)
    quadraticTo(lane, y, lane + 12 * u, y)
    lineTo(INSET * u, y)
}

@Composable
private fun Quality(r: QualityRow, color: Color, on: Boolean, onPick: () -> Unit) {
    val c = Prism.colors
    val shape = RoundedCornerShape(15.dp)
    Row(
        Modifier.fillMaxWidth().clip(shape).background(if (on) color.copy(alpha = 0.15f) else Color.Transparent).border(1.dp, if (on) color.copy(alpha = 0.6f) else c.line, shape)
            .selectable(on, role = Role.RadioButton, onClick = onPick).testTag("quality.${r.id}").defaultMinSize(minHeight = 50.dp).padding(horizontal = 14.dp, vertical = 7.dp),
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(r.title, style = Prism.type.bodyStrong, maxLines = 1)
            if (r.note.isNotEmpty()) Text(r.note, style = Prism.type.small, color = c.text2, maxLines = 1)
        }
        if (r.size.isNotEmpty()) Text(r.size, style = Prism.type.small, color = if (on) c.text else c.text2, maxLines = 1)
    }
}
