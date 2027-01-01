package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.FlowRowScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.format.formatBytes
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import org.json.JSONObject

/** Says that [need] bytes don't fit, and leads to where room can be made. */
@Composable
internal fun SpaceLine(need: ULong?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    var free by remember { mutableStateOf<ULong?>(null) }
    LaunchedEffect(need == null) { if (need != null) free = runCatching { app.core.call { it.freeSpace() } }.getOrNull() }
    val f = free
    if (need == null || f == null || need <= f) return
    ListRow(
        t("Not enough free space"), detail = t("{size} is needed and {free} is free.", "size" to formatBytes(need), "free" to formatBytes(f)), icon = "warning", iconTint = Prism.colors.danger, detailLines = 3,
        trailing = { if (nav.has("storage")) PrismButton(t("Free up space"), { nav.open("storage") }, kind = ButtonKind.Secondary, small = true) },
    )
}

/** Choices under a small heading. */
@Composable
internal fun Choice(title: String, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Column(modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
        Text(title, Modifier.semantics { heading() }, style = Prism.type.small, color = Prism.colors.text2)
        content()
    }
}

/** Chips that go on in the next line. */
@Composable
internal fun Chips(content: @Composable FlowRowScope.() -> Unit) = FlowRow(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp), content = content)

/** A heading that opens the rest. */
@Composable
internal fun Fold(title: String, open: Boolean, onOpen: (Boolean) -> Unit, modifier: Modifier = Modifier) = ListRow(
    title, modifier.semantics { if (open) selected = true }, titleLines = 1,
    trailing = { Icon(if (open) "chevron-up" else "chevron-down", null, size = 18.dp, tint = Prism.colors.text2) },
) { onOpen(!open) }

/** "12 of 40 · 1,2 GB" and one tap for all or none. */
@Composable
internal fun PickedLine(picked: Int, of: Int, size: ULong?, onAll: () -> Unit) =
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Text(listOfNotNull(t("{count} of {total} picked", "count" to picked, "total" to of), size?.takeIf { it > 0uL }?.let { formatBytes(it) }).joinToString(" · "), Modifier.weight(1f), style = Prism.type.small, color = Prism.colors.text2)
        PrismButton(if (picked == of) t("Pick none") else t("Pick all"), onAll, kind = ButtonKind.Ghost, small = true)
    }

/** What is being added: a picture or an icon, its name and a line about it. */
@Composable
internal fun Subject(title: String, detail: String?, icon: String, tint: String, picture: String? = null, badge: String? = null, wide: Boolean = false) = Row(
    Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
) {
    if (wide) Thumbnail(picture, icon, tint, width = 112.dp, height = 63.dp, badge = badge) else Thumbnail(picture, icon, tint, width = 52.dp, height = 52.dp)
    Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
        Text(title, style = Prism.type.bodyStrong, maxLines = 3)
        if (!detail.isNullOrEmpty()) Text(detail, style = Prism.type.small, color = Prism.colors.text2, maxLines = 3)
    }
}

/** What else is over once a download was added: the text it was found in. */
internal val LocalAdded = staticCompositionLocalOf<() -> Unit> { {} }

/** After something was added the sheet closes; beside the list the new download opens. */
@Composable
internal fun rememberAdded(onClose: () -> Unit): (List<Item>) -> Unit {
    val nav = LocalNav.current
    val app = LocalApp.current
    val haptics = Prism.haptics
    val close by rememberUpdatedState(onClose)
    val over = LocalAdded.current
    return { items ->
        haptics.added()
        over()
        close()
        val one = items.singleOrNull()
        // The slip over the bar says the rest.
        if (one != null) nav.openBeside(Route("item", "id" to one.id))
    }
}

/** One value of the settings by its path, as the schema has it. */
internal fun AppSettings.at(part: String, name: String): Any? = runCatching { JSONObject(json).optJSONObject(part)?.opt(name) }.getOrNull().takeIf { it != JSONObject.NULL }

/** A line of a list with a mark. */
@Composable
internal fun PickRow(on: Boolean, title: String, detail: String?, leading: @Composable () -> Unit, trailing: @Composable (() -> Unit)? = null, onToggle: () -> Unit) = Row(
    Modifier.fillMaxWidth().toggleable(on, role = Role.Checkbox) { onToggle() }.defaultMinSize(minHeight = 56.dp).padding(start = 20.dp, end = if (trailing == null) 20.dp else 8.dp, top = 6.dp, bottom = 6.dp),
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    CheckMark(if (on) ToggleableState.On else ToggleableState.Off)
    leading()
    Column(Modifier.weight(1f)) {
        Text(title, style = Prism.type.bodyMedium, maxLines = 2)
        if (!detail.isNullOrEmpty()) Text(detail, style = Prism.type.small, color = Prism.colors.text2, maxLines = 1)
    }
    trailing?.invoke()
}
