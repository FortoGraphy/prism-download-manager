package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.Text
import app.prism.mobile.core.ffi.Details
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.i18n.t
import app.prism.mobile.theme.Prism
import kotlin.math.max

/** The speed over the last minute, from left to right. */
@Composable
internal fun SpeedGraph(
    /** Two samples a second, oldest first. */
    samples: List<ULong>,
    modifier: Modifier = Modifier,
) {
    val c = Prism.colors
    val shown = remember(samples) { samples.takeLast(SAMPLES).map { it.toLong() } }
    val peak = shown.maxOrNull() ?: 0L
    val average = shown.filter { it > 0 }.let { if (it.isEmpty()) 0L else it.sum() / it.size }
    val words = t("Speed") + ": " + formatSpeed(shown.lastOrNull()) + ", " + t("Average") + " " + formatSpeed(average) + ", " + t("Peak") + " " + formatSpeed(peak)
    Column(modifier.clearAndSetSemantics { contentDescription = words }, Arrangement.spacedBy(12.dp)) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Text(t("Speed"), Modifier.weight(1f), Prism.type.bodyStrong, maxLines = 1)
            Text(t("Average") + " " + formatSpeed(average), style = Prism.type.small, color = c.text2, maxLines = 1)
            Text(t("Peak") + " " + formatSpeed(peak), style = Prism.type.small, color = c.text2, maxLines = 1)
        }
        Spacer(Modifier.fillMaxWidth().height(84.dp).drawWithCache {
            val step = size.width / (SAMPLES - 1)
            val top = peak * 1.12f
            fun at(i: Int) = Offset(size.width - (shown.size - 1 - i) * step, size.height - 1 - shown[i] / top * (size.height - 2))
            val line = Path()
            val area = Path()
            if (shown.size > 1 && peak > 0) {
                line.moveTo(at(0).x, at(0).y)
                for (i in 1 until shown.size) {
                    // Through the middles, so the line has no corners.
                    val a = at(i - 1)
                    val b = at(i)
                    line.quadraticTo(a.x, a.y, (a.x + b.x) / 2, (a.y + b.y) / 2)
                }
                line.lineTo(at(shown.size - 1).x, at(shown.size - 1).y)
                area.addPath(line)
                area.lineTo(size.width, size.height)
                area.lineTo(at(0).x, size.height)
                area.close()
            }
            val fill = Brush.verticalGradient(listOf(c.accent.copy(alpha = 0.32f), c.accent.copy(alpha = 0.02f)))
            onDrawBehind {
                for (i in 1..2) drawLine(c.line, Offset(0f, size.height * i / 3), Offset(size.width, size.height * i / 3), 1.dp.toPx())
                drawPath(area, fill)
                drawPath(line, c.accent, style = Stroke(2.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
        })
    }
}

private const val SAMPLES = 120

/** A part of the file from 0 to 1 and which connection wrote it (-1: nobody now). */
internal data class Run(val from: Float, val to: Float, val of: Int = -1, val share: Float = 1f)

internal fun runs(d: Details): List<Run> {
    if (d.pieces.isNotEmpty()) {
        val n = d.pieces.size.toFloat()
        return d.pieces.mapIndexed { i, s -> Run(i / n, (i + 1) / n, share = s) }
    }
    val end = d.segments.maxOfOrNull { it.end }?.toDouble()?.takeIf { it > 0 } ?: return emptyList()
    return d.segments.sortedBy { it.start }.mapIndexed { i, s -> Run((s.start.toDouble() / end).toFloat(), (s.pos.toDouble() / end).toFloat(), i) }
}

/** Which parts of the file are here: every connection has its colour of the spectrum. */
@Composable
internal fun FileMap(runs: List<Run>, modifier: Modifier = Modifier, height: Dp = 12.dp) {
    val c = Prism.colors
    Spacer(modifier.fillMaxWidth().height(height).clip(RoundedCornerShape(50)).drawBehind {
        drawRect(c.track)
        for (r in runs) {
            if (r.to <= r.from || r.share <= 0f) continue
            drawRect(
                (if (r.of >= 0) c.spectrum[r.of % c.spectrum.size] else c.accent).copy(alpha = 0.25f + 0.75f * r.share.coerceAtMost(1f)),
                Offset(r.from * size.width, 0f), Size(max(1f, (r.to - r.from) * size.width), size.height),
            )
        }
    })
}
