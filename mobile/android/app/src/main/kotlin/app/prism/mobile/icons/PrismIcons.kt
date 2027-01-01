package app.prism.mobile.icons

import androidx.compose.foundation.layout.size
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.util.concurrent.ConcurrentHashMap

/**
 * Prism's own icons by their names on the PC (`app/src/design/icons/svg`) and the few only a
 * phone has (`mobile/icons`). An icon is built when it's first shown.
 */
object PrismIcons {
    private val built = ConcurrentHashMap<String, ImageVector>()

    val names: Set<String> get() = ICON_DATA.keys

    fun has(name: String) = name in ICON_DATA

    /** An unknown name (a newer core) shows as a plain file, never as nothing. */
    @Stable
    operator fun get(name: String): ImageVector = built.getOrPut(name) { build(name, ICON_DATA[name] ?: ICON_DATA.getValue("file")) }

    private fun build(name: String, data: String): ImageVector =
        ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f, autoMirror = false).apply {
            for (shape in data.split('|')) {
                val filled = shape[0] == 'F'
                val ink = SolidColor(Color.Black)
                addPath(
                    pathData = addPathNodes(shape.substring(1)),
                    fill = if (filled) ink else null,
                    stroke = if (filled) null else ink,
                    strokeLineWidth = if (filled) 0f else 1.75f,
                    strokeLineCap = StrokeCap.Round,
                    strokeLineJoin = StrokeJoin.Round,
                )
            }
        }.build()
}

/**
 * An icon by name. [label] is read by the screen reader; `null` when the text beside it already
 * says the same.
 */
@Composable
fun Icon(name: String, label: String?, modifier: Modifier = Modifier, size: Dp = 22.dp, tint: Color = LocalContentColor.current) {
    androidx.compose.material3.Icon(PrismIcons[name], label, modifier.size(size), tint)
}
