package app.prism.mobile.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

enum class ButtonKind { Primary, Secondary, Ghost, Danger }

/**
 * A button with text. One [ButtonKind.Primary] on a screen at most. [busy] shows that the action
 * runs and takes no more taps; for slow actions use [rememberDoing].
 */
@Composable
fun PrismButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    kind: ButtonKind = ButtonKind.Primary,
    icon: String? = null,
    enabled: Boolean = true,
    busy: Boolean = false,
    small: Boolean = false,
) {
    val c = Prism.colors
    val live = enabled && !busy
    val shape = if (small) Radii.control else Radii.button
    val ink = when {
        !enabled -> c.disabled
        kind == ButtonKind.Primary -> c.onAccent
        kind == ButtonKind.Danger -> c.danger
        kind == ButtonKind.Ghost -> c.accent
        else -> c.text
    }
    val fill = when {
        kind == ButtonKind.Ghost -> Modifier
        !enabled -> Modifier.background(c.control, shape)
        // Light falls on the main button from above, as on the PC.
        kind == ButtonKind.Primary -> Modifier.background(c.accentSolid, shape)
            .background(Brush.verticalGradient(listOf(Color.White.copy(alpha = 0.14f), Color.Transparent)), shape)
        kind == ButtonKind.Danger -> Modifier.background(c.danger.copy(alpha = 0.13f), shape).border(1.dp, c.danger.copy(alpha = 0.28f), shape)
        else -> Modifier.background(c.quiet, shape).border(1.dp, c.line2, shape)
    }
    val working = t("Working")
    Row(
        modifier
            .press(shape, live, onClick = onClick)
            .then(fill)
            .defaultMinSize(minWidth = 64.dp, minHeight = if (small) 48.dp else 52.dp)
            .padding(horizontal = if (small) 16.dp else 20.dp, vertical = 10.dp)
            .semantics(mergeDescendants = true) { if (busy) stateDescription = working },
        Arrangement.spacedBy(9.dp, Alignment.CenterHorizontally),
        Alignment.CenterVertically,
    ) {
        if (busy) Spinner(18.dp, ink) else if (icon != null) Icon(icon, null, size = besideText(if (small) 18.dp else 20.dp), tint = ink)
        Text(text, style = if (small) Prism.type.buttonSmall else Prism.type.button, color = ink, maxLines = 2, align = TextAlign.Center, overflow = TextOverflow.Ellipsis)
    }
}

/**
 * The one thing a row needs, said by a word: "Try again", "Download now". Small to the eye, 48 dp
 * for the finger, and always on one line.
 */
@Composable
fun Pill(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, icon: String? = null, description: String? = null) {
    val c = Prism.colors
    Box(
        modifier.press(Radii.pill, onClick = onClick).heightIn(min = 48.dp).semantics(mergeDescendants = true) { if (description != null) contentDescription = description },
        Alignment.Center,
    ) {
        Row(
            Modifier.background(c.accentSoft, Radii.pill).defaultMinSize(minHeight = 34.dp).padding(horizontal = 13.dp, vertical = 6.dp),
            Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
        ) {
            if (icon != null) Icon(icon, null, size = besideText(16.dp), tint = c.accent)
            Text(text, Modifier.widthIn(max = 180.dp), style = Prism.type.smallStrong, color = c.accent, maxLines = 1)
        }
    }
}

/** One of a few things to do, side by side: an icon over its word. In a row each takes the same width. */
@Composable
fun ActionTile(text: String, icon: String, onClick: () -> Unit, modifier: Modifier = Modifier, danger: Boolean = false, card: Boolean = false) {
    val c = Prism.colors
    Column(
        modifier.press(Radii.row, onClick = onClick).background(if (card) c.raised else c.control, Radii.row).then(if (card) Modifier.border(1.dp, c.line, Radii.row) else Modifier).heightIn(min = 68.dp).padding(horizontal = 4.dp, vertical = 11.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(7.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, size = 21.dp, tint = if (danger) c.danger else c.text)
        UpTo(1.3f) { Text(text, style = Prism.type.caption, color = if (danger) c.danger else c.text2, maxLines = 2, align = TextAlign.Center) }
    }
}

/** The size of an icon that belongs to a word: it grows with large text, but less. */
@Composable
internal fun besideText(size: Dp): Dp = size * LocalDensity.current.fontScale.coerceIn(1f, 1.5f)

/**
 * A button with only an icon; [label] is what it does, for the screen reader. It always takes
 * 48 dp of touch, also when it is drawn smaller.
 */
@Composable
fun IconButton(
    icon: String,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    selected: Boolean = false,
    /** A quiet background, for the buttons of a header. */
    filled: Boolean = false,
    tint: Color = Color.Unspecified,
    size: Dp = 48.dp,
    iconSize: Dp = 22.dp,
    onLongClick: (() -> Unit)? = null,
) {
    val c = Prism.colors
    val ink = when {
        !enabled -> c.disabled
        tint != Color.Unspecified -> tint
        selected -> c.accent
        else -> c.text2
    }
    Box(
        modifier.size(maxOf(size, 48.dp)).press(if (filled || selected) Radii.control else CircleShape, enabled, onLongClick = onLongClick, onClick = onClick).semantics { contentDescription = label },
        Alignment.Center,
    ) {
        if (filled || selected) {
            Box(Modifier.size(size).background(if (selected) c.accentSoft else c.quiet, Radii.control).border(1.dp, if (selected) c.accentBorder else c.line, Radii.control))
        }
        Icon(icon, null, size = iconSize, tint = ink)
    }
}

/** One of a few actions in the bar for what is chosen: a picture and its word, so nobody has to guess. */
@Composable
fun BarButton(icon: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, danger: Boolean = false, says: String = label) {
    val c = Prism.colors
    val ink = if (!enabled) c.disabled else if (danger) c.danger else c.text
    Column(
        modifier.press(Radii.control, enabled, onClick = onClick).widthIn(min = 60.dp).padding(horizontal = 4.dp, vertical = 7.dp).semantics(mergeDescendants = true) { contentDescription = says },
        Arrangement.spacedBy(3.dp), Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, size = 22.dp, tint = ink)
        Text(label, Modifier.clearAndSetSemantics { }, style = Prism.type.tab, color = ink, maxLines = 1)
    }
}

/** A filter or a quick choice. */
@Composable
fun Chip(
    text: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: String? = null,
    /** A number after the text (how many downloads the filter has). */
    count: Int? = null,
    enabled: Boolean = true,
    onRemove: (() -> Unit)? = null,
) {
    val c = Prism.colors
    val shape: Shape = Radii.control
    val ink = if (!enabled) c.disabled else if (selected) c.accent else c.text2
    Row(
        modifier
            .press(shape, enabled, role = androidx.compose.ui.semantics.Role.Button, onClick = onClick)
            .background(if (selected) c.accentSoft else c.quiet, shape)
            .border(1.dp, if (selected) c.accentBorder else c.line, shape)
            .defaultMinSize(minHeight = 48.dp)
            .padding(start = 14.dp, end = if (onRemove == null) 14.dp else 0.dp)
            .semantics(mergeDescendants = true) { this[androidx.compose.ui.semantics.SemanticsProperties.Selected] = selected },
        Arrangement.spacedBy(7.dp),
        Alignment.CenterVertically,
    ) {
        if (icon != null) Icon(icon, null, size = 18.dp, tint = ink)
        Text(text, Modifier.widthIn(max = 260.dp), style = Prism.type.smallStrong, color = ink, maxLines = 1)
        if (count != null) Text("$count", style = Prism.type.small, color = if (selected) ink else c.text3)
        if (onRemove != null) IconButton("close", t("Remove {name}", "name" to text), onRemove, iconSize = 16.dp, tint = ink)
    }
}

@Composable
fun Spinner(size: Dp = 24.dp, color: Color = Prism.colors.accent) {
    CircularProgressIndicator(Modifier.size(size), color = color, strokeWidth = (size.value / 9).coerceIn(2f, 4f).dp, trackColor = Color.Transparent)
}
