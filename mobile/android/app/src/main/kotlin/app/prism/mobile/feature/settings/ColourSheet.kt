package app.prism.mobile.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.LocalLook
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import app.prism.mobile.theme.accentDot
import app.prism.mobile.theme.parseHex
import app.prism.mobile.theme.toHex

internal const val COLOUR = "settings.colour"

/** As on the PC: more would only push the sheet around. */
private const val MOST_SAVED = 8

/** One's own accent: saturation with brightness, the hue, the code, and saved colours. */
@Composable
internal fun ColourSheet() {
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val values = rememberValues()
    val look = LocalLook.current
    val dark = Prism.colors.dark
    // Starts from the accent in use, so opening it changes nothing yet.
    val start = remember { hsvOf(parseHex(look.customAccent).takeIf { look.accent == "custom" } ?: accentDot(look.accent, look.customAccent, dark)) }
    var hue by rememberSaveable { mutableStateOf(start[0]) }
    var sat by rememberSaveable { mutableStateOf(start[1]) }
    var bright by rememberSaveable { mutableStateOf(start[2]) }
    val colour = Color.hsv(hue, sat, bright)
    var code by rememberSaveable { mutableStateOf(colour.toHex()) }
    fun save(hex: String) {
        state.set("appearance.customAccent", hex)
        state.set("appearance.accent", "custom")
    }
    fun show(h: Float, s: Float, b: Float) {
        hue = h
        sat = s
        bright = b
        code = Color.hsv(h, s, b).toHex()
    }
    fun take(hex: String) {
        val c = parseHex(hex) ?: return
        hsvOf(c).let { show(it[0], it[1], it[2]) }
        save(c.toHex())
    }
    val saved = values?.texts("appearance.savedColors").orEmpty().filter { parseHex(it) != null }
    SheetBody(t("Accent colour"), { nav.close(entry) }) {
        Square(hue, sat, bright, Modifier.padding(horizontal = 20.dp), onMove = { s, b -> show(hue, s, b) }, onDone = { save(Color.hsv(hue, sat, bright).toHex()) })
        Hue(hue, Modifier.padding(horizontal = 20.dp, vertical = 14.dp), onMove = { show(it, sat, bright) }, onDone = { save(Color.hsv(hue, sat, bright).toHex()) })
        Row(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Box(Modifier.size(52.dp).background(colour, Radii.button).border(1.dp, Prism.colors.line2, Radii.button))
            TextField(
                code,
                { v ->
                    code = v
                    if (v.trim().removePrefix("#").length == 6) parseHex(v)?.let { c -> hsvOf(c).let { hue = it[0]; sat = it[1]; bright = it[2] }; save(c.toHex()) }
                },
                Modifier.weight(1f).testTag("colour.code"), label = null, hint = "#6461f2", mono = true, error = if (parseHex(code) == null) t("Write the colour like #6461f2.") else null,
            )
        }
        val hex = colour.toHex()
        if (saved.isNotEmpty()) {
            Text(t("Saved"), Modifier.padding(start = 20.dp, top = 14.dp, bottom = 2.dp), style = Prism.type.smallStrong, color = Prism.colors.text2)
            FlowRow(Modifier.fillMaxWidth().padding(horizontal = EDGE), Arrangement.spacedBy(2.dp)) {
                for (s in saved) Dot(parseHex(s), s.uppercase(), s.equals(hex, true)) { take(s) }
            }
        }
        val known = saved.any { it.equals(hex, true) }
        PrismButton(
            if (known) t("Remove colour") else t("Save colour"),
            { state.set("appearance.savedColors", if (known) saved.filterNot { it.equals(hex, true) } else (saved + hex).takeLast(MOST_SAVED)) },
            Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), kind = ButtonKind.Secondary, icon = if (known) "trash" else "plus",
        )
    }
}

private fun hsvOf(c: Color): FloatArray = FloatArray(3).also { android.graphics.Color.colorToHSV(c.toArgb(), it) }

/** Follows a finger from its first touch, also inside a sheet that scrolls. */
private fun Modifier.follow(onMove: (Float, Float) -> Unit, onDone: () -> Unit): Modifier = this.then(
    Modifier.pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown()
            fun at(p: Offset) = onMove((p.x / size.width).coerceIn(0f, 1f), (p.y / size.height).coerceIn(0f, 1f))
            down.consume()
            at(down.position)
            while (true) {
                val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                change.consume()
                if (!change.pressed) break
                at(change.position)
            }
            onDone()
        }
    },
)

@Composable
private fun Square(hue: Float, sat: Float, bright: Float, modifier: Modifier, onMove: (Float, Float) -> Unit, onDone: () -> Unit) {
    val move by rememberUpdatedState(onMove)
    val done by rememberUpdatedState(onDone)
    val name = t("Saturation and brightness")
    val say = Color.hsv(hue, sat, bright).toHex()
    Box(
        modifier.fillMaxWidth().height(180.dp).clip(Radii.button).semantics { contentDescription = name; stateDescription = say }
            .follow({ x, y -> move(x, 1 - y) }, { done() })
            .drawBehind {
                drawRect(Brush.horizontalGradient(listOf(Color.White, Color.hsv(hue, 1f, 1f))))
                drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.Black)))
                val at = Offset(size.width * sat, size.height * (1 - bright))
                drawCircle(Color.Black.copy(alpha = 0.35f), 13.dp.toPx(), at, style = Stroke(4.dp.toPx()))
                drawCircle(Color.White, 12.dp.toPx(), at, style = Stroke(2.5.dp.toPx()))
            },
    )
}

@Composable
private fun Hue(hue: Float, modifier: Modifier, onMove: (Float) -> Unit, onDone: () -> Unit) {
    val move by rememberUpdatedState(onMove)
    val done by rememberUpdatedState(onDone)
    val name = t("Hue")
    val all = remember { List(13) { Color.hsv(it * 30f % 360, 1f, 1f) } }
    Box(
        modifier.fillMaxWidth().height(48.dp).semantics {
            contentDescription = name
            progressBarRangeInfo = ProgressBarRangeInfo(hue, 0f..359f, 23)
            setProgress { v ->
                move(v.coerceIn(0f, 359f))
                done()
                true
            }
        }.follow({ x, _ -> move((x * 360).coerceAtMost(359f)) }, { done() })
            .drawBehind {
                val h = 18.dp.toPx()
                val top = (size.height - h) / 2
                drawRoundRect(Brush.horizontalGradient(all), Offset(0f, top), androidx.compose.ui.geometry.Size(size.width, h), androidx.compose.ui.geometry.CornerRadius(h / 2))
                val x = (size.width * hue / 360).coerceIn(12.dp.toPx(), size.width - 12.dp.toPx())
                drawCircle(Color.White, 13.dp.toPx(), Offset(x, size.height / 2))
                drawCircle(Color.hsv(hue, 1f, 1f), 10.dp.toPx(), Offset(x, size.height / 2))
            },
    )
}
