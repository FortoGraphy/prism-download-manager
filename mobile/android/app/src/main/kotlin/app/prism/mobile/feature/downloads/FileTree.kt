package app.prism.mobile.feature.downloads

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.triStateToggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Text
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism

/** A file of a torrent, a model or an archive, as a tree needs it. */
@Immutable
data class Leaf(val key: Int, val path: String, val size: Long, val icon: String = "file", val tint: String = "type-other", val note: String? = null)

/** One line of the tree: a folder with all that is under it, or a file. */
@Immutable
data class Branch(val name: String, val path: String, val depth: Int, val leaf: Leaf?, val keys: IntArray, val size: Long, val open: Boolean) {
    override fun equals(other: Any?) = other is Branch && path == other.path && open == other.open && leaf == other.leaf && size == other.size && depth == other.depth
    override fun hashCode() = path.hashCode()
}

/** The names come from the internet: a path may have 30 000 folders, and nobody opens that many. */
private const val DEEP = 32
private const val LONG = 1000

/** Files by their folders, folders first, each in the order of names. */
class Tree(leaves: List<Leaf>) {
    private class Node(val name: String, val path: String) {
        val folders = LinkedHashMap<String, Node>()
        val files = ArrayList<Leaf>()
        var keys = IntArray(0)
        var size = 0L
    }

    private val root = Node("", "")

    /** Every folder, for opening the first few. */
    val folders = ArrayList<String>()

    init {
        for (given in leaves) {
            val l = if (given.path.length <= LONG) given else given.copy(path = "…" + given.path.takeLast(LONG / 4))
            var at = root
            val parts = l.path.split('/', '\\').filter { it.isNotEmpty() }
            // What is deeper stands in the last of them.
            for (p in parts.dropLast(1).take(DEEP)) {
                val parent = at
                at = parent.folders.getOrPut(p) { Node(p, if (parent.path.isEmpty()) p else parent.path + "/" + p) }
            }
            at.files += l
        }
        sum(root)
    }

    private fun sum(n: Node) {
        val keys = ArrayList<Int>()
        for (f in n.folders.values.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.name })) {
            folders += f.path
            sum(f)
            f.keys.forEach { keys += it }
            n.size += f.size
        }
        n.files.sortWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.path })
        for (l in n.files) {
            keys += l.key
            n.size += l.size
        }
        n.keys = keys.toIntArray()
    }

    /** The lines that show with these folders open. */
    fun rows(open: Set<String>): List<Branch> = buildList { list(root, 0, open) }

    private fun MutableList<Branch>.list(n: Node, depth: Int, open: Set<String>) {
        for (f in n.folders.values.sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.name })) {
            val on = f.path in open
            add(Branch(f.name, f.path, depth, null, f.keys, f.size, on))
            if (on) list(f, depth + 1, open)
        }
        for (l in n.files) add(Branch(l.path.substringAfterLast('/').substringAfterLast('\\'), l.path, depth, l, intArrayOf(l.key), l.size, false))
    }
}

/** Whether all, some or none of these are chosen. */
fun stateOf(keys: IntArray, picked: Set<Int>): ToggleableState {
    var on = 0
    for (k in keys) if (k in picked) on++
    return if (on == 0) ToggleableState.Off else if (on == keys.size) ToggleableState.On else ToggleableState.Indeterminate
}

fun toggled(keys: IntArray, picked: Set<Int>): Set<Int> =
    if (stateOf(keys, picked) == ToggleableState.On) picked - keys.toSet() else picked + keys.toList()

/** The square that says whether a row is chosen. Only drawn: the row around it takes the tap. */
@Composable
fun CheckMark(state: ToggleableState, modifier: Modifier = Modifier, size: Dp = 24.dp) {
    val c = Prism.colors
    val shape = RoundedCornerShape(8.dp)
    val on = state != ToggleableState.Off
    Box(modifier.size(size).background(if (on) c.accentSolid else c.control, shape).border(1.5.dp, if (on) c.accentSolid else c.line2, shape), Alignment.Center) {
        if (on) Icon(if (state == ToggleableState.On) "check" else "minus", null, size = size * 0.66f, tint = c.onAccent)
    }
}

/** The files of a tree with squares to choose them; folders open and close. */
fun LazyListScope.treeRows(rows: List<Branch>, picked: Set<Int>, onPick: (Set<Int>) -> Unit, onOpen: (String) -> Unit) {
    items(rows, { (if (it.leaf == null) "d:" else "f:") + it.path + (it.leaf?.key ?: "") }, { if (it.leaf == null) 0 else 1 }) { TreeRow(it, picked, onPick, onOpen) }
}

@Composable
private fun TreeRow(b: Branch, picked: Set<Int>, onPick: (Set<Int>) -> Unit, onOpen: (String) -> Unit) {
    val c = Prism.colors
    val state = stateOf(b.keys, picked)
    Row(Modifier.fillMaxWidth().padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).triStateToggleable(state, role = Role.Checkbox) { onPick(toggled(b.keys, picked)) }
                .defaultMinSize(minHeight = 52.dp).padding(start = 20.dp + (b.depth.coerceAtMost(6) * 16).dp, top = 6.dp, bottom = 6.dp),
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            CheckMark(state)
            Icon(if (b.leaf == null) (if (b.open) "folder-open" else "folder") else b.leaf.icon, null, size = 20.dp, tint = b.leaf?.let { c.tint(it.tint) } ?: c.text2)
            Text(shown(b.name), Modifier.weight(1f), style = Prism.type.bodyMedium, maxLines = 3)
            Text(listOfNotNull(b.leaf?.note, formatBytes(b.size)).joinToString(" · "), Modifier.padding(end = if (b.leaf == null) 0.dp else 12.dp), style = Prism.type.small, color = c.text3, maxLines = 2)
        }
        if (b.leaf == null) IconButton(if (b.open) "chevron-up" else "chevron-down", (if (b.open) t("Collapse") else t("Expand")) + ": " + shown(b.name), { onOpen(b.path) }, iconSize = 18.dp)
    }
}
