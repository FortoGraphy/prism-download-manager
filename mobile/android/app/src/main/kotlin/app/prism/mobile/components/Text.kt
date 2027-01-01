package app.prism.mobile.components

import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.prism.mobile.theme.Prism

/** Text in Prism's type; [text] is already translated (with `t`) or data (a file's name). */
@Composable
fun Text(
    text: String,
    modifier: Modifier = Modifier,
    style: TextStyle = LocalTextStyle.current,
    color: Color = Color.Unspecified,
    maxLines: Int = Int.MAX_VALUE,
    align: TextAlign? = null,
    overflow: TextOverflow = TextOverflow.Ellipsis,
) = androidx.compose.material3.Text(
    text, modifier, if (color == Color.Unspecified) LocalContentColor.current else color,
    textAlign = align, overflow = overflow, maxLines = maxLines, style = style,
)

/** The title of a section, with an optional action on its right. */
@Composable
fun SectionHeader(text: String, modifier: Modifier = Modifier, action: @Composable (() -> Unit)? = null) {
    Row(modifier.fillMaxWidth().padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f).padding(vertical = 12.dp).semantics { heading() }, style = Prism.type.h3)
        action?.invoke()
    }
}

/** "All" beside the title of a part: the way to the rest of it. */
@Composable
fun MoreLink(text: String, onClick: () -> Unit, modifier: Modifier = Modifier) = androidx.compose.foundation.layout.Box(
    modifier.press(app.prism.mobile.theme.Radii.small, onClick = onClick).padding(horizontal = 8.dp, vertical = 14.dp),
) { Text(text, style = Prism.type.smallStrong, color = Prism.colors.accent, maxLines = 1) }

