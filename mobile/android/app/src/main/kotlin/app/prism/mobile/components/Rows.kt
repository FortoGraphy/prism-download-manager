package app.prism.mobile.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.format.StatusView
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.Links
import app.prism.mobile.theme.LocalLook
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** The space at the sides of a row: the page's margin, less inside a card. */
internal val LocalInset = compositionLocalOf { 20.dp }

/** A group of things on its own surface. */
@Composable
fun Card(modifier: Modifier = Modifier, padding: Dp = 0.dp, content: @Composable ColumnScope.() -> Unit) {
    val c = Prism.colors
    Column(
        modifier.fillMaxWidth().clip(Radii.card).background(c.raised).border(1.dp, c.line, Radii.card).padding(padding),
    ) { CompositionLocalProvider(LocalInset provides 16.dp) { content() } }
}

/**
 * One row of a long list drawn as a part of a card: the rows together look like one [Card], and
 * each is still an item of its own, so only those in sight exist.
 */
@Composable
fun Modifier.cardPart(first: Boolean, last: Boolean, start: Dp = 14.dp): Modifier {
    val c = Prism.colors
    val shape = when {
        first && last -> Radii.card
        first -> TOP_PART
        last -> BOTTOM_PART
        else -> androidx.compose.ui.graphics.RectangleShape
    }
    return clip(shape).background(c.raised).drawWithContent {
        drawContent()
        val r = 22.dp.toPx()
        val w = 1.dp.toPx()
        // The frame of the whole card, of which only this row's part is seen.
        val top = if (first) w / 2 else -r * 2
        val bottom = size.height + if (last) -w / 2 else r * 2
        drawRoundRect(c.line, Offset(w / 2, top), Size(size.width - w, bottom - top), CornerRadius(r), Stroke(w))
        if (!first) drawRect(c.divider, Offset(start.toPx(), 0f), Size(size.width - start.toPx() - 14.dp.toPx(), w))
    }
}

private val TOP_PART = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp)
private val BOTTOM_PART = RoundedCornerShape(bottomStart = 22.dp, bottomEnd = 22.dp)

/** A thin line between rows of a card: from where the text begins, and not up to the edge. */
@Composable
fun Divider(start: Dp = 16.dp, end: Dp = start.coerceAtMost(16.dp)) = Box(Modifier.fillMaxWidth().padding(start = start, end = end).height(1.dp).background(Prism.colors.divider))

/**
 * One row: something on the left, a title, a second line and something on the right. With
 * [onToggle] the whole row is a switch; [on] draws it.
 */
@Composable
fun ListRow(
    title: String,
    modifier: Modifier = Modifier,
    detail: String? = null,
    icon: String? = null,
    iconTint: Color = Color.Unspecified,
    leading: @Composable (() -> Unit)? = null,
    trailing: @Composable (RowScope.() -> Unit)? = null,
    enabled: Boolean = true,
    selected: Boolean = false,
    danger: Boolean = false,
    titleLines: Int = 2,
    detailLines: Int = 3,
    /** Instead of [detail], when more than a text stands there. */
    under: @Composable (() -> Unit)? = null,
    onLongClick: (() -> Unit)? = null,
    on: Boolean = false,
    onToggle: ((Boolean) -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    val c = Prism.colors
    val compact = LocalLook.current.compact
    val touch = when {
        onToggle != null -> Modifier.toggleable(on, enabled, Role.Switch, onValueChange = onToggle)
        onClick != null -> Modifier.press(Radii.small, enabled, shrink = false, onLongClick = onLongClick, onClick = onClick)
        else -> Modifier
    }
    Row(
        modifier.fillMaxWidth().then(touch).background(if (selected) c.accentSoft else Color.Transparent)
            .graphicsLayer { alpha = if (enabled) 1f else 0.5f }
            .defaultMinSize(minHeight = if (compact) 52.dp else 60.dp)
            .padding(horizontal = LocalInset.current, vertical = if (compact) 6.dp else 10.dp)
            .semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        if (leading != null) leading() else if (icon != null) {
            Icon(icon, null, tint = if (danger) c.danger else if (iconTint != Color.Unspecified) iconTint else c.text2)
        }
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(title, style = Prism.type.bodyMedium, color = if (danger) c.danger else c.text, maxLines = titleLines)
            if (under != null) under() else if (!detail.isNullOrEmpty()) Text(detail, style = Prism.type.small, color = c.text3, maxLines = detailLines)
        }
        if (onToggle != null) Switch(on, null, enabled = enabled) else trailing?.invoke(this)
    }
}

/** A state of a download in words and its colour: never by colour alone. */
@Composable
fun StatusLabel(view: StatusView, modifier: Modifier = Modifier, icon: Boolean = true) {
    val tint = Prism.colors.tone(view.tone)
    Row(modifier, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
        if (icon) Icon(view.icon, null, size = besideText(15.dp), tint = tint)
        Text(view.label, style = Prism.type.smallStrong, color = tint, maxLines = 1)
    }
}

/** Nothing here yet: what this place is for and the one thing to do. */
@Composable
fun EmptyState(icon: String, title: String, modifier: Modifier = Modifier, detail: String? = null, action: String? = null, onAction: (() -> Unit)? = null) {
    val c = Prism.colors
    Column(modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 40.dp), Arrangement.Center, Alignment.CenterHorizontally) {
        Box(Modifier.size(64.dp).background(c.accentSoft, Radii.card), Alignment.Center) { Icon(icon, null, size = 28.dp, tint = c.accent) }
        Text(title, Modifier.padding(top = 18.dp).widthIn(max = 380.dp).semantics { heading() }, style = Prism.type.h3, align = TextAlign.Center)
        if (detail != null) Text(detail, Modifier.padding(top = 6.dp).widthIn(max = 380.dp), style = Prism.type.body, color = c.text2, align = TextAlign.Center)
        if (action != null && onAction != null) {
            Spacer(Modifier.height(20.dp))
            PrismButton(action, onAction, kind = ButtonKind.Secondary)
        }
    }
}

/** An error in a sentence and the button that solves it. [onFix] gets what the core advises. */
@Composable
fun ErrorState(problem: Problem, modifier: Modifier = Modifier, onFix: ((Fix) -> Unit)? = null) {
    val c = Prism.colors
    Column(modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 32.dp).semantics { liveRegion = LiveRegionMode.Polite }, Arrangement.Center, Alignment.CenterHorizontally) {
        Box(Modifier.size(64.dp).background(c.danger.copy(alpha = 0.13f), Radii.card), Alignment.Center) { Icon("status-error", null, size = 28.dp, tint = c.danger) }
        Text(problem.text.tr(), Modifier.padding(top = 18.dp).widthIn(max = 420.dp), style = Prism.type.body, align = TextAlign.Center)
        val label = problem.fix.label()
        if (problem.proxy) {
            Spacer(Modifier.height(18.dp))
            ProxyButton(ButtonKind.Secondary, small = false)
        }
        if (label != null && onFix != null) {
            Spacer(Modifier.height(if (problem.proxy) 8.dp else 18.dp))
            PrismButton(label, { onFix(problem.fix) }, kind = ButtonKind.Secondary)
        }
    }
}

/** The same in one line, for sheets and cards. */
@Composable
fun ErrorLine(problem: Problem, modifier: Modifier = Modifier, onFix: ((Fix) -> Unit)? = null) {
    val c = Prism.colors
    val label = problem.fix.label().takeIf { onFix != null }
    // Beside a button, large text would get a column of one word; beside two, any text.
    val below = LocalDensity.current.fontScale > 1.25f || problem.proxy
    val button = @Composable { if (label != null) PrismButton(label, { onFix?.invoke(problem.fix) }, kind = ButtonKind.Ghost, small = true) }
    Column(
        modifier.fillMaxWidth().background(c.danger.copy(alpha = 0.11f), Radii.button).border(1.dp, c.danger.copy(alpha = 0.25f), Radii.button)
            .padding(start = 14.dp, end = 6.dp, top = 6.dp, bottom = 6.dp).semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon("status-error", null, size = besideText(20.dp), tint = c.danger)
            Text(problem.text.tr(), Modifier.weight(1f).padding(vertical = 8.dp), style = Prism.type.small)
            if (!below) button()
        }
        if (below) FlowRow(Modifier.align(Alignment.End), Arrangement.End) {
            if (problem.proxy) ProxyButton(ButtonKind.Ghost, small = true)
            button()
        }
    }
}

/** The way to the proxy in the settings; once it is right, "Try again" helps. */
@Composable
fun ProxyButton(kind: ButtonKind, small: Boolean, modifier: Modifier = Modifier, before: () -> Unit = {}) {
    val context = LocalContext.current
    PrismButton(t("Open settings"), {
        before()
        Links.proxy(context)
    }, modifier.testTag("fix.proxy"), kind, small = small)
}

/** Rows of a list that still loads. */
@Composable
fun SkeletonRows(count: Int, modifier: Modifier = Modifier) {
    Column(modifier) {
        repeat(count) {
            Row(Modifier.fillMaxWidth().padding(horizontal = LocalInset.current, vertical = 10.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
                Skeleton(Modifier.size(44.dp), Radii.control)
                Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
                    Skeleton(Modifier.fillMaxWidth(if (it % 2 == 0) 0.7f else 0.55f).height(14.dp))
                    Skeleton(Modifier.fillMaxWidth(0.4f).height(12.dp))
                }
            }
        }
    }
}
