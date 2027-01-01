package app.prism.mobile.feature.tube

import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import app.prism.mobile.LocalApp
import app.prism.mobile.core.ffi.tubeTarget
import app.prism.mobile.feature.browser.Browser
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism

/** A piece of a text that can be tapped. */
internal sealed interface Link {
    data class Time(val seconds: Int) : Link
    data class Web(val url: String) : Link
}

private val LINKS = Regex("""https?://[^\s<>"]+|(?<![\d:.,])(?:\d{1,2}:)?\d{1,2}:\d{2}(?![\d:])""")

/** Times ("1:23:45") and addresses in a description or a comment, with their places. */
internal fun linksIn(text: String): List<Pair<IntRange, Link>> = LINKS.findAll(text).mapNotNull { m ->
    val s = m.value
    if (s.startsWith("http")) {
        // The full stop after an address and a bracket around it belong to the sentence.
        val end = s.trimEnd('.', ',', ';', ':', '!', '?', ')', ']', '…')
        if (end.length < 10) null else IntRange(m.range.first, m.range.first + end.length - 1) to Link.Web(end)
    } else {
        val parts = s.split(':').map { it.toInt() }
        if (parts.last() > 59 || parts.size == 3 && parts[1] > 59) null
        else m.range to Link.Time(parts.fold(0) { a, b -> a * 60 + b })
    }
}.toList()

/** A text from YouTube: times jump in the video, addresses open here. */
@Composable
internal fun Rich(text: String, modifier: Modifier = Modifier, style: TextStyle = Prism.type.small, maxLines: Int = Int.MAX_VALUE, onSeek: ((Int) -> Unit)?, onClick: (() -> Unit)? = null) {
    val c = Prism.colors
    val nav = LocalNav.current
    val app = LocalApp.current
    val seek by rememberUpdatedState(onSeek)
    val timed = onSeek != null
    val shown: AnnotatedString = remember(text, c.accent, timed) {
        buildAnnotatedString {
            append(text)
            val look = TextLinkStyles(SpanStyle(color = c.accent, fontWeight = FontWeight(550)))
            for ((at, link) in linksIn(text).take(300)) when (link) {
                is Link.Time -> if (timed) addLink(LinkAnnotation.Clickable("time", look) { seek?.invoke(link.seconds) }, at.first, at.last + 1)
                is Link.Web -> addLink(LinkAnnotation.Clickable("web", look) {
                    val own = tubeTarget(link.url)?.route()
                    // Over the video, so Back leads to it again.
                    if (own != null) nav.open(own) else Browser.of(app).over(link.url, nav)
                }, at.first, at.last + 1)
            }
        }
    }
    val touch = if (onClick == null) modifier else modifier.clickable(remember { MutableInteractionSource() }, null, onClick = onClick)
    androidx.compose.material3.Text(shown, touch, c.text2, style = style, maxLines = maxLines, overflow = TextOverflow.Ellipsis)
}
