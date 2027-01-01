package app.prism.mobile.components

import android.view.Gravity
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MenuDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogWindowProvider
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/**
 * A question before something that can't be undone. Keep the flag that shows it in
 * `rememberSaveable`, so it stays open after a rotation. What can be undone doesn't ask:
 * it happens and [Messages.undo] shows.
 */
@Composable
fun ConfirmDialog(
    title: String,
    confirm: String,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    detail: String? = null,
    danger: Boolean = false,
    cancel: String = t("Cancel"),
    /** Only for the ways out that mean no: the button, back, a tap beside it. */
    onCancel: () -> Unit = {},
    /** It comes by itself, not after a tap (see [sudden]). */
    sudden: Boolean = false,
    extra: @Composable (ColumnScope.() -> Unit)? = null,
) {
    val c = Prism.colors
    val no = {
        onDismiss()
        onCancel()
    }
    val window = LocalWindow.current
    val half = if (window.book) window.hinge?.let { with(LocalDensity.current) { it.left.toDp() } } else null
    Dialog(no) {
        // Held like a book, it stands beside the fold and not in it.
        val shown = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect { shown?.setGravity(if (half != null) Gravity.END or Gravity.CENTER_VERTICAL else Gravity.CENTER) }
        Column(
            (if (sudden) Modifier.sudden(title) else Modifier).padding(end = if (half == null) 0.dp else 16.dp).widthIn(max = half?.let { minOf(it - 32.dp, 420.dp) } ?: 420.dp).fillMaxWidth().clip(Radii.dialog).background(c.overlay).border(1.dp, c.line, Radii.dialog)
                .verticalScroll(rememberScrollState()).padding(24.dp),
        ) {
            Text(title, Modifier.semantics { heading() }, style = Prism.type.h2)
            if (detail != null) Text(detail, Modifier.padding(top = 10.dp), style = Prism.type.body, color = c.text2)
            if (extra != null) Column(Modifier.padding(top = 14.dp), content = extra)
            FlowRow(Modifier.fillMaxWidth().padding(top = 22.dp), Arrangement.spacedBy(10.dp, Alignment.End), Arrangement.spacedBy(10.dp)) {
                PrismButton(cancel, no, kind = ButtonKind.Secondary, small = true)
                PrismButton(confirm, {
                    onDismiss()
                    onConfirm()
                }, kind = if (danger) ButtonKind.Danger else ButtonKind.Primary, small = true)
            }
        }
    }
}

/** A menu that opens at its parent: put it in the same `Box` as the button. */
@Composable
fun Menu(open: Boolean, onClose: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val c = Prism.colors
    DropdownMenu(
        open, onClose, Modifier.widthIn(min = 200.dp, max = 320.dp), shape = Radii.row, containerColor = c.overlay,
        tonalElevation = 0.dp, // A larger one would be cut off by the menu's own window.
        shadowElevation = if (Prism.motion.shadows) 6.dp else 0.dp, border = BorderStroke(1.dp, c.line2), content = content,
    )
}

/** The same for a row over the whole width, in its `Box`: it opens at the end, where the arrows of the value are. */
@Composable
fun BoxScope.ValueMenu(open: Boolean, onClose: () -> Unit, content: @Composable ColumnScope.() -> Unit) =
    Box(Modifier.matchParentSize().padding(end = LocalInset.current).wrapContentWidth(Alignment.End)) { Menu(open, onClose, content) }

@Composable
fun MenuItem(text: String, onClick: () -> Unit, icon: String? = null, selected: Boolean? = null, danger: Boolean = false, enabled: Boolean = true) {
    val c = Prism.colors
    val ink = if (danger) c.danger else if (selected == true) c.accent else c.text
    DropdownMenuItem(
        { Text(text, Modifier.padding(vertical = 6.dp), style = Prism.type.bodyMedium, color = if (enabled) ink else c.disabled, maxLines = 2) },
        onClick, Modifier.semantics { if (selected != null) this.selected = selected },
        leadingIcon = icon?.let { { if (it.isEmpty()) Box(Modifier.size(20.dp)) else Icon(it, null, size = 20.dp, tint = if (enabled) (if (danger) c.danger else if (selected == true) c.accent else c.text2) else c.disabled) } },
        trailingIcon = if (selected == true) ({ Icon("check", null, size = 18.dp, tint = c.accent) }) else null,
        enabled = enabled, colors = MenuDefaults.itemColors(), contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 16.dp),
    )
}

@Composable
fun MenuLine() = Box(Modifier.padding(vertical = 4.dp)) { Divider(0.dp) }
