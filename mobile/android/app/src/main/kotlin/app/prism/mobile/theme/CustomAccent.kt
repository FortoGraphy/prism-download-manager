package app.prism.mobile.theme

import androidx.compose.ui.graphics.Color
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

// One picked colour as a whole accent, the same as on the PC (`app/src/lib/color.ts`): text in it
// stays readable on the theme's surfaces and fills stay visible.

/** `#abc`, `abc`, `#aabbcc` or `aabbcc`; `null` for anything else. */
fun parseHex(text: String?): Color? {
    val h = text?.trim()?.removePrefix("#") ?: return null
    if (h.length != 3 && h.length != 6 || h.any { it.digitToIntOrNull(16) == null }) return null
    val full = if (h.length == 3) h.map { "$it$it" }.joinToString("") else h
    return Color(0xFF000000 or full.toLong(16))
}

fun Color.toHex(): String = "#%02x%02x%02x".format((red * 255 + .5f).toInt(), (green * 255 + .5f).toInt(), (blue * 255 + .5f).toInt())

private fun luminance(c: Color): Double {
    fun f(v: Float) = if (v <= 0.03928f) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
    return 0.2126 * f(c.red) + 0.7152 * f(c.green) + 0.0722 * f(c.blue)
}

/** WCAG contrast, 1–21. */
fun contrast(a: Color, b: Color): Double {
    val x = luminance(a)
    val y = luminance(b)
    return (max(x, y) + 0.05) / (min(x, y) + 0.05)
}

private fun hsl(c: Color): Triple<Float, Float, Float> {
    val mx = max(c.red, max(c.green, c.blue))
    val mn = min(c.red, min(c.green, c.blue))
    val l = (mx + mn) / 2
    val d = mx - mn
    if (d == 0f) return Triple(0f, 0f, l)
    val h = when (mx) {
        c.red -> ((c.green - c.blue) / d) % 6
        c.green -> (c.blue - c.red) / d + 2
        else -> (c.red - c.green) / d + 4
    }
    return Triple((h * 60 + 360) % 360, (d / (1 - abs(2 * l - 1))).coerceIn(0f, 1f), l)
}

/** Made lighter (or darker) in small steps, keeping its hue, until it reads on [against]. */
private fun readableOn(c: Color, against: Color, least: Double, lighter: Boolean): Color {
    if (contrast(c, against) >= least) return c
    val (h, s, l0) = hsl(c)
    var l = l0
    while (if (lighter) l <= 1f else l >= 0f) {
        val next = Color.hsl(h, s, l.coerceIn(0f, 1f))
        if (contrast(next, against) >= least) return next
        l += if (lighter) 0.01f else -0.01f
    }
    return if (lighter) Color.White else Color.Black
}

private val INK = Color(0xFF111318)

/** Black or white, whichever reads better on this fill. */
fun inkOn(c: Color): Color = if (contrast(c, Color.White) >= contrast(c, INK)) Color.White else INK

internal fun customAccent(base: Color, dark: Boolean): Accent {
    val text = readableOn(base, if (dark) Color(0xFF14151c) else Color.White, 4.5, dark)
    val solid = readableOn(base, if (dark) Color(0xFF0d0e13) else Color(0xFFfbfbfd), 2.0, dark)
    val tint = if (dark) Color((solid.red + text.red) / 2, (solid.green + text.green) / 2, (solid.blue + text.blue) / 2) else solid
    return Accent(text, tint, solid, inkOn(solid))
}
