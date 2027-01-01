package app.prism.mobile.theme

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import app.prism.mobile.format.Tone

/**
 * The colours of `app/src/design/tokens.css`: dark "Obsidian" and light "Porcelain", with the six
 * accents or the user's own. Screens take them from `Prism.colors` and never write a colour.
 */
@Immutable
data class PrismColors(
    val dark: Boolean,
    /** Behind everything, with the soft light of [ambient1] and [ambient2] in the corners. */
    val canvas: Color,
    val ambient1: Color,
    val ambient2: Color,
    val sunken: Color,
    val base: Color,
    /** Cards. */
    val raised: Color,
    /** Sheets, menus, dialogs. */
    val overlay: Color,
    /** Bars over moving content: translucent, or solid without "Liquid glass". */
    val glass: Color,
    val scrim: Color,
    val text: Color,
    val text2: Color,
    val text3: Color,
    val disabled: Color,
    val line: Color,
    val line2: Color,
    val divider: Color,
    val control: Color,
    /** Quiet buttons: glass in the dark, white in the light, never a grey patch. */
    val quiet: Color,
    val pressed: Color,
    val track: Color,
    val switchOff: Color,
    val accent: Color,
    /** Fills: the main button, the switch. */
    val accentSolid: Color,
    val onAccent: Color,
    val accentSoft: Color,
    val accentBorder: Color,
    val success: Color,
    val warning: Color,
    val danger: Color,
    val info: Color,
    val neutral: Color,
    /** The eight colours of the split beam. For downloads and the logo, not for controls. */
    val spectrum: List<Color>,
    /** The glass of the prism, its inside, and the white beam that enters it. */
    val prismGlass: Color,
    val prismBody: Color,
    val beam: Color,
    val beamHead: Color,
    private val types: Map<String, Color>,
) {
    fun tone(t: Tone): Color = when (t) {
        Tone.Accent -> accent
        Tone.Success -> success
        Tone.Warning -> warning
        Tone.Danger -> danger
        Tone.Info -> info
        Tone.Neutral -> neutral
    }

    /** The tint the core gives a file ("type-video"). */
    fun tint(token: String): Color = types[token] ?: when (token) {
        "accent" -> accent
        "danger" -> danger
        else -> types.getValue("type-other")
    }

    /** The colour of the n-th running download: violet, blue, teal, amber. */
    fun ray(index: Int): Color = spectrum[(index * 2) % spectrum.size]

    /** The same for words and thin lines: on a light ground a ray itself is too pale to be read. */
    fun rayInk(index: Int): Color = if (dark) ray(index) else lerp(ray(index), Color.Black, 0.3f)
}

private fun hex(v: Long) = Color(0xFF000000 or v)
private fun white(a: Float) = Color.White.copy(alpha = a)
private fun ink(a: Float) = Color(0xFF101428).copy(alpha = a)

/** The tokens an accent has; [tint] is the base of its translucent layers. */
@Immutable
internal data class Accent(val accent: Color, val tint: Color, val solid: Color, val onSolid: Color)

val ACCENTS = listOf("prism", "cyan", "emerald", "amber", "rose", "graphite")

internal fun accentOf(name: String, custom: String, dark: Boolean): Accent = when (name) {
    "custom" -> parseHex(custom)?.let { customAccent(it, dark) } ?: accentOf("prism", "", dark)
    "cyan" -> if (dark) Accent(hex(0x4fd3ee), Color(54, 197, 230), hex(0x36c5e6), hex(0x03141b)) else Accent(hex(0x0a7899), Color(11, 127, 160), hex(0x0b7fa0), Color.White)
    "emerald" -> if (dark) Accent(hex(0x46d99c), Color(47, 196, 137), hex(0x2fc489), hex(0x04150e)) else Accent(hex(0x087f53), Color(8, 127, 83), hex(0x087f53), Color.White)
    "amber" -> if (dark) Accent(hex(0xf5bd55), Color(242, 181, 74), hex(0xf2b54a), hex(0x1a1203)) else Accent(hex(0x945600), Color(168, 98, 0), hex(0x9c5b00), Color.White)
    "rose" -> if (dark) Accent(hex(0xff8aa5), Color(245, 92, 132), hex(0xd03a64), Color.White) else Accent(hex(0xc42d58), Color(211, 58, 99), hex(0xcf3760), Color.White)
    "graphite" -> if (dark) Accent(hex(0xd6d9e2), Color(200, 204, 216), hex(0xe6e8ee), hex(0x111318)) else Accent(hex(0x2b2f38), Color(43, 47, 56), hex(0x1f2229), Color.White)
    else -> if (dark) Accent(hex(0x8e8cff), Color(124, 120, 255), hex(0x6461f2), Color.White) else Accent(hex(0x4f4be0), Color(86, 83, 234), hex(0x5653ea), Color.White)
}

/** The colour of an accent's dot in Settings. */
fun accentDot(name: String, custom: String, dark: Boolean): Color = accentOf(name, custom, dark).solid

internal fun prismColors(dark: Boolean, accentName: String, custom: String, glass: Boolean): PrismColors {
    val a = accentOf(accentName, custom, dark)
    return if (dark) PrismColors(
        dark = true,
        canvas = hex(0x07080b),
        ambient1 = a.tint.copy(alpha = 0.26f), ambient2 = Color(47, 203, 230).copy(alpha = 0.12f),
        sunken = hex(0x090a0e), base = hex(0x0d0e13), raised = hex(0x14151c), overlay = hex(0x1a1b23),
        glass = if (glass) Color(22, 23, 31).copy(alpha = 0.95f) else hex(0x171820),
        scrim = Color(3, 4, 8).copy(alpha = 0.60f),
        text = hex(0xeceef4), text2 = hex(0xa3a7b5), text3 = hex(0x8f94a7), disabled = hex(0x555a68),
        line = white(0.08f), line2 = white(0.14f), divider = white(0.055f),
        control = white(0.06f), quiet = white(0.07f), pressed = white(0.08f), track = white(0.10f), switchOff = white(0.16f),
        accent = a.accent, accentSolid = a.solid, onAccent = a.onSolid,
        accentSoft = a.tint.copy(alpha = 0.16f), accentBorder = a.tint.copy(alpha = 0.40f),
        success = hex(0x3dd68c), warning = hex(0xf5b544), danger = hex(0xff7b7b), info = hex(0x5cc8f0), neutral = hex(0x8f94a7),
        spectrum = listOf(0x8b7bff, 0x6a8cff, 0x46a8ff, 0x2fcbe6, 0x2ed3a9, 0x7ad66a, 0xf2c14e, 0xff7f8f).map { hex(it.toLong()) },
        prismGlass = Color.White, prismBody = hex(0x0b0c12), beam = Color.White, beamHead = Color.White,
        types = mapOf(
            "type-video" to hex(0x8b7bff), "type-audio" to hex(0xff7f8f), "type-image" to hex(0x2ed3a9), "type-archive" to hex(0xf2c14e),
            "type-document" to hex(0x46a8ff), "type-program" to hex(0xa3a7b5), "type-other" to hex(0x8f94a7),
        ),
    ) else PrismColors(
        dark = false,
        canvas = hex(0xf0f1f5),
        ambient1 = a.tint.copy(alpha = 0.22f), ambient2 = Color(47, 203, 230).copy(alpha = 0.12f),
        sunken = hex(0xe9ebf0), base = hex(0xf7f8fb), raised = Color.White, overlay = Color.White,
        glass = if (glass) Color(252, 252, 254).copy(alpha = 0.93f) else hex(0xfcfcfe),
        scrim = Color(20, 24, 36).copy(alpha = 0.40f),
        text = hex(0x111318), text2 = hex(0x4a4f5c), text3 = hex(0x5e6373), disabled = hex(0xa4a8b4),
        line = ink(0.09f), line2 = ink(0.16f), divider = ink(0.065f),
        control = ink(0.05f), quiet = white(0.82f), pressed = ink(0.07f), track = ink(0.11f), switchOff = ink(0.20f),
        accent = a.accent, accentSolid = a.solid, onAccent = a.onSolid,
        accentSoft = a.tint.copy(alpha = 0.12f), accentBorder = a.tint.copy(alpha = 0.40f),
        success = hex(0x0a7d50), warning = hex(0x9a5800), danger = hex(0xc42f35), info = hex(0x0a70a0), neutral = hex(0x5e6373),
        spectrum = listOf(0x7a68f5, 0x5277f5, 0x2a8ff0, 0x0f9fc0, 0x0ea57f, 0x43a335, 0xc98c0c, 0xee566c).map { hex(it.toLong()) },
        prismGlass = hex(0x5653ea), prismBody = hex(0xf0f1f5), beam = hex(0x4a4f5c), beamHead = hex(0x111318),
        types = mapOf(
            "type-video" to hex(0x6b5bf0), "type-audio" to hex(0xe04866), "type-image" to hex(0x0d9a78), "type-archive" to hex(0xb77700),
            "type-document" to hex(0x1f7fe0), "type-program" to hex(0x5b6070), "type-other" to hex(0x646979),
        ),
    )
}
