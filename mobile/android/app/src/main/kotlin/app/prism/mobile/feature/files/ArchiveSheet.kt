package app.prism.mobile.feature.files

import android.util.Log
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.fixable
import app.prism.mobile.components.ready
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.ArchiveState
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.PrismException
import app.prism.mobile.feature.downloads.Branch
import app.prism.mobile.feature.downloads.Leaf
import app.prism.mobile.feature.downloads.Tree
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** More lines than this say nothing; the archive is extracted whole anyway. */
private const val MOST = 2000

private val WRONG = tk("That password didn’t fit. Try another one.")

private sealed interface Inside {
    data object Reading : Inside

    /** @param locked Even the names need the password. */
    data class Unknown(val locked: Boolean = false) : Inside

    /** @param count How many files there are; `null` when only the first [MOST] were read. */
    data class Files(val tree: Tree, val count: Int?, val locked: Boolean) : Inside
}

/** Archives the core lists: all it can extract but a tar, also one in parts. */
private val LISTED = Regex(".*\\.(zip|7z|rar|z\\d\\d|r\\d\\d|(zip|7z)\\.\\d{3})", RegexOption.IGNORE_CASE)

internal fun listed(name: String) = LISTED.matches(name)

/** What is in it. An archive is data from the internet: whatever is wrong with it, it can still be tried to extract. */
private suspend fun look(app: PrismApp, path: String): Inside = withContext(Dispatchers.IO) {
    fun tree(names: List<Pair<String, Long>>) = Tree(names.mapIndexed { i, (name, size) -> kindOf(name).look().let { (icon, tint) -> Leaf(i, name, size, icon, tint) } })
    try {
        val zip = zipList(File(path), MOST)
        if (!zip.isNullOrEmpty()) return@withContext Inside.Files(tree(zip.map { it.name to it.size }), zip.size.takeIf { it < MOST }, zip.any { it.locked })
        if (!listed(File(path).name)) return@withContext Inside.Unknown()
        val all = app.core.call { it.archiveContents(path, null, MOST.toUInt()) }
        if (all.files.isEmpty()) Inside.Unknown() else Inside.Files(tree(all.files.map { it.path to it.size.toLong() }), all.count.toInt(), all.files.any { it.encrypted })
    } catch (e: CancellationException) {
        throw e
    } catch (e: PrismException.Failed) {
        Inside.Unknown(locked = e.fix == Fix.ARCHIVE_PASSWORD)
    } catch (e: Throwable) {
        // Too much for this phone's memory, too.
        Log.w("Prism", "no list of an archive", e)
        Inside.Unknown()
    }
}

/** What an archive holds, and one button that takes it all out into a folder beside it. */
@Composable
fun ArchiveSheet(path: String, go: Boolean = false) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val library = LocalLibrary
    val files = rememberFiles(remember(path) { listOf(path) })
    val f = files?.firstOrNull()
    val items by app.store.items.collectAsStateWithLifecycle()
    val item = f?.itemId?.let { items[it] }
    var busy by remember { mutableStateOf(false) }
    var locked by rememberSaveable { mutableStateOf(false) }
    var asked by remember { mutableStateOf(false) }
    // Not saved with the screen: a password doesn't belong in the system's memory of it.
    var password by remember { mutableStateOf("") }
    var problem by remember { mutableStateOf<Problem?>(null) }
    val inside by produceState<Inside>(Inside.Reading, path, f?.changedAt) {
        value = look(app, path)
    }
    val done = item?.archive?.takeIf { it.state == ArchiveState.EXTRACTED }?.folder
    val folder by produceState<String?>(null, done) { value = done?.takeIf { withContext(Dispatchers.IO) { File(it).isDirectory } } }
    val working = busy || item?.archive?.state == ArchiveState.EXTRACTING
    LaunchedEffect(item?.archive?.state, inside) { if (item?.archive?.state == ArchiveState.NEEDS_PASSWORD || (inside as? Inside.Files)?.locked == true || (inside as? Inside.Unknown)?.locked == true) locked = true }

    fun extract() {
        if (working) return
        if (locked && password.isEmpty()) {
            asked = true
            return
        }
        busy = true
        problem = null
        val word = password.ifEmpty { null }
        // It goes on when the sheet closes; then a message says how it went.
        app.scope.launch {
            try {
                val to = app.core.call { it.extractArchiveFile(path, word, false) }
                library.refresh()
                Folders.announce(app, to)
                if (nav.sheets.lastOrNull()?.id == entry.id) {
                    nav.close(entry)
                    nav.open("folder", "path" to to)
                } else app.messages.toast(t("Extracted to {folder}", "folder" to shown(Folders.shown(to))), "check", action = t("Open")) { nav.open("folder", "path" to to) }
            } catch (e: Exception) {
                val p = Problem.of(e)
                if (p.fix == Fix.ARCHIVE_PASSWORD) {
                    locked = true
                    asked = true
                }
                // The first time nobody was asked for a password yet: the field says it all.
                problem = if (p.fix != Fix.ARCHIVE_PASSWORD) p else if (word != null) Problem(Problem.plain(WRONG), Fix.NONE) else null
                if (nav.sheets.none { it.id == entry.id }) app.messages.problem(p)
            } finally {
                busy = false
            }
        }
    }

    var begun by rememberSaveable { mutableStateOf(!go) }
    LaunchedEffect(f != null) {
        if (f == null || begun) return@LaunchedEffect
        begun = true
        extract()
    }

    SheetBody(
        t("Archive"), { nav.close(entry) }, Modifier.testTag("archive.sheet"),
        actions = if (f == null) null else ({ IconButton("more", t("More"), { nav.replace(Route("file", "path" to path)) }, Modifier.testTag("archive.more"), filled = true, size = 36.dp, iconSize = 18.dp) }),
        footer = if (f == null) null else ({
            if (locked && folder == null) TextField(password, { password = it; problem = null }, Modifier.ready(asked).testTag("archive.password"), label = t("Password"), password = true, onAction = { extract() })
            problem?.let { ErrorLine(it.fixable(null), onFix = rememberFix { extract() }) }
            val ready = folder
            if (ready != null) PrismButton(t("Open folder"), {
                nav.close(entry)
                nav.open("folder", "path" to ready)
            }, Modifier.fillMaxWidth().testTag("archive.open"), icon = "folder-open")
            else PrismButton(if (working) t("Extracting…") else t("Extract"), { extract() }, Modifier.fillMaxWidth().testTag("archive.extract"), icon = "file-archive", enabled = !locked || password.isNotEmpty(), busy = working)
        }),
        scroll = false,
    ) {
        when {
            files == null -> SkeletonRows(4)
            f == null -> EmptyState("file", t("The file isn’t there any more."), action = t("Close"), onAction = { nav.close(entry) })
            else -> {
                var open by rememberSaveable { mutableStateOf(emptyList<String>()) }
                val now = inside
                val tree = (now as? Inside.Files)?.tree
                // One folder with everything in it is open at once: that is what people come to see.
                val rows = remember(tree, open) { tree?.rows(open.toSet() + listOfNotNull(tree.rows(emptySet()).singleOrNull()?.path.takeIf { "-$it" !in open })).orEmpty() }
                LazyColumn {
                    item {
                        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
                            FileThumbnail(f.path, f.changedAt, null, Modifier.size(56.dp), Radii.row, icon = f.icon, tint = f.tint)
                            Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                                Text(shown(f.shownName), style = Prism.type.bodyStrong, maxLines = 3)
                                if (locked && folder == null) Text(t("Protected with a password"), style = Prism.type.small, color = Prism.colors.warning, maxLines = 2)
                                Text(listOfNotNull(formatBytes(f.size), (now as? Inside.Files)?.count?.let { t("{count} files", "count" to it) }).joinToString(" · "), style = Prism.type.small, color = Prism.colors.text2, maxLines = 2)
                            }
                        }
                    }
                    if (now is Inside.Files) {
                        item { Text(t("What’s inside"), Modifier.padding(start = 20.dp, top = 10.dp, bottom = 2.dp), Prism.type.smallStrong, Prism.colors.text2) }
                        items(rows, { (if (it.leaf == null) "d:" else "f:") + it.path + (it.leaf?.key ?: "") }) { b ->
                            Line(b) { open = if (b.open) (open - b.path) + "-${b.path}" else (open - "-${b.path}") + b.path }
                        }
                    } else if (now is Inside.Unknown) item {
                        Text(t("Prism extracts everything into a new folder beside it."), Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Prism.type.body, Prism.colors.text2)
                    }
                }
            }
        }
    }
}

/** A file or a folder in the archive; a folder opens and closes. */
@Composable
private fun Line(b: Branch, onOpen: () -> Unit) = ListRow(
    shown(b.name), Modifier.padding(start = (b.depth.coerceAtMost(5) * 18).dp),
    icon = if (b.leaf == null) (if (b.open) "folder-open" else "folder") else b.leaf.icon,
    iconTint = b.leaf?.let { Prism.colors.tint(it.tint) } ?: Prism.colors.accent, titleLines = 3,
    trailing = {
        Text(formatBytes(b.size), style = Prism.type.small, color = Prism.colors.text3, maxLines = 1)
        if (b.leaf == null) Icon(if (b.open) "chevron-up" else "chevron-down", null, size = 18.dp, tint = Prism.colors.text3)
    },
    onClick = if (b.leaf == null) onOpen else null,
)
