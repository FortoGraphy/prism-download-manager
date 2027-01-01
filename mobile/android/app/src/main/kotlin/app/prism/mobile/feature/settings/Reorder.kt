package app.prism.mobile.feature.settings

import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.format.title
import app.prism.mobile.format.counted
import app.prism.mobile.format.progressLine
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay

/**
 * Rows moved by their handle. While one is dragged, [shown] is the new order; when it is let go
 * the core gets the move, and the order holds until the list has it.
 */
@Stable
internal class Reorder(private val list: LazyListState, private val before: Int) {
    var shown by mutableStateOf<List<Item>>(emptyList())
        private set
    var dragged by mutableStateOf<String?>(null)
        private set

    /** How far the dragged row is from its place now. */
    var offset by mutableFloatStateOf(0f)
        private set
    private var from = 0

    fun listChanged(items: List<Item>) {
        if (dragged == null) shown = items
    }

    fun start(id: String) {
        from = shown.indexOfFirst { it.id == id }
        if (from >= 0) dragged = id
        offset = 0f
    }

    fun drag(by: Float) {
        val id = dragged ?: return
        offset += by
        val at = shown.indexOfFirst { it.id == id }
        val rows = list.layoutInfo.visibleItemsInfo
        val me = rows.firstOrNull { it.index == at + before } ?: return
        val middle = me.offset + me.size / 2 + offset
        val over = rows.firstOrNull { it.index >= before && it.index != me.index && middle >= it.offset && middle < it.offset + it.size } ?: return
        // Past the middle of the other row, so rows of different heights don't flicker.
        val down = over.index > me.index
        if (down && middle < over.offset + over.size / 2 || !down && middle > over.offset + over.size / 2) return
        val to = (over.index - before).coerceIn(shown.indices)
        shown = shown.toMutableList().also { it.add(to, it.removeAt(at)) }
        offset -= if (down) (over.offset + over.size - me.size - me.offset).toFloat() else (over.offset - me.offset).toFloat()
    }

    /** Where the edge of the list is near, how fast to scroll to it. */
    fun edge(): Float {
        val id = dragged ?: return 0f
        val at = shown.indexOfFirst { it.id == id }
        val info = list.layoutInfo
        val me = info.visibleItemsInfo.firstOrNull { it.index == at + before } ?: return 0f
        val top = me.offset + offset
        return when {
            top < info.viewportStartOffset + 40 -> -14f
            top + me.size > info.viewportEndOffset - info.afterContentPadding -> 14f
            else -> 0f
        }
    }

    /** The row and by how many places it was moved; `null` when it is where it was. */
    fun end(): Pair<Item, Int>? {
        val id = dragged ?: return null
        dragged = null
        offset = 0f
        val to = shown.indexOfFirst { it.id == id }
        return if (to < 0 || to == from) null else shown[to] to to - from
    }
}

@Composable
internal fun rememberReorder(items: List<Item>, list: LazyListState, before: Int, onMove: (Item, Int) -> Unit): ReorderActions {
    val r = remember(list) { Reorder(list, before).also { it.listChanged(items) } }
    LaunchedEffect(items) { r.listChanged(items) }
    LaunchedEffect(r.dragged != null) {
        while (r.dragged != null) {
            val by = r.edge()
            if (by != 0f) r.drag(list.scrollBy(by))
            delay(12)
        }
    }
    val move by rememberUpdatedState(onMove)
    return remember(r) { ReorderActions(r) { item, by -> move(item, by) } }
}

@Stable
internal class ReorderActions(val state: Reorder, private val onMove: (Item, Int) -> Unit) {
    val shown get() = state.shown
    fun end() {
        state.end()?.let { onMove(it.first, it.second) }
    }

    fun by(item: Item, by: Int) = onMove(item, by)
}

@Composable
internal fun QueueFile(item: Item, index: Int, count: Int, order: ReorderActions, modifier: Modifier, onClick: () -> Unit) {
    val app = LocalApp.current
    val r = order.state
    val mine = r.dragged == item.id
    val progress by app.store.progress(item.id).collectAsStateWithLifecycle()
    val up = t("Move up")
    val down = t("Move down")
    val c = Prism.colors
    // The row that is moved doesn't glide to its place: the finger holds it.
    val place = if (mine) Modifier.zIndex(1f).graphicsLayer { translationY = r.offset } else modifier
    ListRow(
        item.title, place.testTag("queue.file.${item.id}").semantics {
            customActions = listOfNotNull(
                if (index > 0) CustomAccessibilityAction(up) { order.by(item, -1); true } else null,
                if (index < count - 1) CustomAccessibilityAction(down) { order.by(item, 1); true } else null,
            )
        },
        detail = progressLine(item, counted(progress)), selected = mine,
        leading = {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("${index + 1}", Modifier.width(22.dp), style = Prism.type.small, color = c.text3, maxLines = 1)
                Thumbnail(null, item.icon, item.tint, width = 40.dp, height = 40.dp)
            }
        },
        trailing = {
            Box(
                Modifier.size(48.dp).pointerInput(item.id) {
                    detectDragGestures(onDragStart = { r.start(item.id) }, onDragEnd = order::end, onDragCancel = order::end) { change, by ->
                        change.consume()
                        r.drag(by.y)
                    }
                },
                Alignment.Center,
            ) { Icon("drag-handle", null, Modifier.padding(4.dp), size = 20.dp, tint = c.text3) }
        }, onClick = onClick,
    )
}
