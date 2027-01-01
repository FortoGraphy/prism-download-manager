package app.prism.mobile.theme

import androidx.compose.runtime.Immutable
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.prism.mobile.R

private fun font(res: Int, weight: Int, drawn: Int = weight) =
    Font(res, FontWeight(weight), variationSettings = FontVariation.Settings(FontVariation.weight(drawn)))

/** Inter (OFL). Bold is 680 as on the PC. */
val Inter = FontFamily(font(R.font.inter, 400), font(R.font.inter, 500), font(R.font.inter, 600), font(R.font.inter, 700, 680))

/** JetBrains Mono (OFL), for addresses, logs and checksums. */
val JetBrainsMono = FontFamily(font(R.font.jetbrains_mono, 400), font(R.font.jetbrains_mono, 500), font(R.font.jetbrains_mono, 700))

/** The shapes of letters used on the PC: l with a tail, I with serifs, round quotes. */
private const val LETTERS = "cv05, cv08, ss03"
private const val DIGITS = "$LETTERS, tnum"

private fun style(size: Int, line: Int, weight: Int, tracking: Double = -0.006, digits: Boolean = false, family: FontFamily = Inter) = TextStyle(
    fontFamily = family,
    fontSize = size.sp,
    lineHeight = line.sp,
    fontWeight = FontWeight(weight),
    letterSpacing = tracking.em,
    fontFeatureSettings = if (family == Inter) (if (digits) DIGITS else LETTERS) else null,
    platformStyle = PlatformTextStyle(includeFontPadding = false),
    lineHeightStyle = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None),
)

/** Text sizes. In `sp`, so they grow with the system's and the app's text size. */
@Immutable
data class PrismType(
    /** The total speed beside the prism. */
    val display: TextStyle = style(46, 50, 700, -0.03, digits = true),
    /** A screen's title. */
    val h1: TextStyle = style(28, 34, 700, -0.024),
    /** A sheet's title. */
    val h2: TextStyle = style(20, 26, 700, -0.014),
    /** A section's title. */
    val h3: TextStyle = style(17, 22, 600, -0.01),
    val body: TextStyle = style(16, 22, 400),
    val bodyMedium: TextStyle = style(16, 21, 500),
    /** A row's name. */
    val bodyStrong: TextStyle = style(16, 21, 600),
    val button: TextStyle = style(16, 20, 600),
    val buttonSmall: TextStyle = style(14, 18, 600),
    /** A row's second line. Digits have one width, so numbers don't jump. */
    val small: TextStyle = style(13, 18, 400, digits = true),
    val smallStrong: TextStyle = style(13, 18, 600, digits = true),
    /** Short notes: on pictures, under tiles, over the parts of a menu. */
    val caption: TextStyle = style(13, 17, 500, digits = true),
    /** The names of tabs under their icons, the only text smaller than 13. */
    val tab: TextStyle = style(12, 16, 500),
    val mono: TextStyle = style(13, 19, 400, 0.0, family = JetBrainsMono),
)
