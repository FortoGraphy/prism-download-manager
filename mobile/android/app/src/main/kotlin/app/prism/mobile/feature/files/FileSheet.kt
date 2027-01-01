package app.prism.mobile.feature.files

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.Fold
import app.prism.mobile.feature.downloads.Recent
import app.prism.mobile.feature.downloads.rememberFolderPicker
import app.prism.mobile.format.Tone
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.launch

/** The files a sheet is about: from the list of Files, else from the disk. `null` while it looks. */
@Composable
internal fun rememberFiles(paths: List<String>): List<LibraryFile>? {
    val library = LocalLibrary
    val all by library.files.collectAsStateWithLifecycle()
    val files by produceState<List<LibraryFile>?>(null, paths, all) {
        val known = all.orEmpty().filter { it.path in paths }.associateBy { it.path }
        value = paths.mapNotNull { known[it] ?: fileOf(it) }
    }
    return files
}

/** Everything that can be done with one file, and what it is. */
@Composable
fun FileSheet(path: String) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val app = LocalApp.current
    var at by rememberSaveable { mutableStateOf(path) }
    var more by rememberSaveable { mutableStateOf(false) }
    val files = rememberFiles(remember(at) { listOf(at) })
    val close = { nav.close(entry) }
    val doer = rememberFileDoer(onRenamed = { _, new -> at = new }, onDeleted = { close() })
    val f = files?.firstOrNull()
    SheetBody(t("File"), close, Modifier.testTag("file.sheet")) {
        when {
            files == null -> SkeletonRows(4)
            f == null -> EmptyState("file", t("The file isn’t there any more."), action = t("Close"), onAction = close)
            else -> {
                Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
                    FileThumbnail(f.path, f.changedAt, rememberLength(f), if (f.isPicture) Modifier.size(128.dp, 72.dp) else Modifier.size(64.dp), Radii.row, web = f.thumbnail, icon = f.icon, tint = f.tint)
                    Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                        Text(shown(f.shownName), style = Prism.type.bodyStrong, maxLines = 3)
                        Text(fileLine(f, long = false), style = Prism.type.small, color = Prism.colors.text2, maxLines = 2)
                    }
                }
                val items by app.store.items.collectAsStateWithLifecycle()
                val can = remember(f, items) { doer.can(listOf(f)) }
                fun run(a: FileAct) {
                    // These two ask in a dialog first; the sheet waits under it.
                    if (a != FileAct.Delete && a != FileAct.Rename) close()
                    doer.run(a, listOf(f))
                }
                // What people do most is big and at hand, the rest is a list.
                val first = QUICK.filter { it in can }.take(4)
                // Large letters need twice the width, or words break in the middle.
                val side = if (LocalDensity.current.fontScale > 1.3f) 2 else 4
                Column(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(8.dp)) {
                    for (line in first.chunked(side)) Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(8.dp)) {
                        for (a in line) QuickAct(a, a == FileAct.Open, Modifier.weight(1f).fillMaxHeight()) { run(a) }
                    }
                }
                val next = NEXT.filter { it in can }
                if (next.isNotEmpty()) ActCard(next, { run(it) })
                Fold(t("More options"), more, { more = it }, Modifier.testTag("file.more"))
                if (more) can.filter { it !in first && it !in next }.takeIf { it.isNotEmpty() }?.let { ActCard(it, { a -> run(a) }) }
                if (more) Card(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
                    val folder = remember(f.path) { File(f.path).parent.orEmpty() }
                    ListRow(t("Folder"), detail = shown(Folders.shown(folder)), icon = "folder")
                    if (!f.title.isNullOrBlank()) {
                        Line()
                        ListRow(t("File name"), detail = shown(f.name), icon = "file")
                    }
                }
            }
        }
    }
}

private val QUICK = listOf(FileAct.Open, FileAct.Extract, FileAct.Share, FileAct.Send, FileAct.OpenIn)

/** Under the big ones, in sight; the rest is one tap further. */
private val NEXT = listOf(FileAct.Rename, FileAct.Move, FileAct.Delete)

/** One big button of the sheet: an icon over a word. */
@Composable
private fun QuickAct(a: FileAct, main: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = Prism.colors
    val ink = if (main) c.onAccent else c.text
    Column(
        modifier.testTag("file.act.${a.name}").press(Radii.row, onClick = onClick)
            .then(if (main) Modifier.background(c.accentSolid, Radii.row).background(Brush.verticalGradient(listOf(Color.White.copy(alpha = 0.14f), Color.Transparent)), Radii.row) else Modifier.background(c.control, Radii.row).border(1.dp, c.line, Radii.row))
            .defaultMinSize(minHeight = 76.dp).padding(horizontal = 6.dp, vertical = 12.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(7.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Icon(a.icon, null, size = 22.dp, tint = ink)
        Text(if (a == FileAct.Send) "Prism Send" else if (a == FileAct.Extract) t("Extract") else t(a.label), style = Prism.type.smallStrong, color = ink, maxLines = 2, align = TextAlign.Center)
    }
}

@Composable
private fun ActCard(acts: List<FileAct>, onRun: (FileAct) -> Unit) = Card(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
    acts.forEachIndexed { i, a ->
        if (i > 0) Line()
        ListRow(t(a.label), Modifier.testTag("file.act.${a.name}"), icon = a.icon, danger = a.danger) { onRun(a) }
    }
}

/** Between rows of a card: from where the text begins, and not up to the edge. */
@Composable
internal fun Line(start: Dp = 52.dp) = Divider(start)

/** Where to move files: the folders of the categories, the last ones, or any other. */
@Composable
fun MoveSheet(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val context = LocalContext.current
    val paths = remember(route) { route.files() }
    val files = rememberFiles(paths)
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    fun move(dir: String) {
        val all = files ?: return
        nav.close(entry)
        // Goes on without the sheet: a big file on a memory card takes a while.
        app.scope.launch {
            try {
                val m = app.moveFiles(all, File(dir))
                val where = shown(Folders.shown(dir))
                if (m.kept == 0) app.messages.toast(t("Moved to {folder}", "folder" to where), "folder")
                else app.messages.toast(
                    // Of one file the reason is what matters, of many how many are where.
                    m.why?.tr()?.takeIf { all.size == 1 } ?: t("{done} of {count} files moved. The rest stayed where it was.", "done" to m.count, "count" to m.count + m.kept),
                    "status-error", Tone.Warning,
                )
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e))
            }
        }
    }
    val pick = rememberFolderPicker({ move(it) })
    LaunchedEffect(files) { if (files != null && files.isEmpty()) nav.close(entry) }
    SheetBody(t("Move to folder"), { nav.close(entry) }, Modifier.testTag("move.sheet")) {
        val root = settings?.downloadDir
        if (root == null || files == null) SkeletonRows(4) else {
            val here = files.map { File(it.path).parent }.toSet().singleOrNull()
            @Composable
            fun folder(name: String, dir: String, icon: String, tint: Color = Color.Unspecified) {
                val same = dir == here
                ListRow(name, detail = if (same) t("The file is already here") else shown(Folders.shown(dir)), icon = icon, iconTint = tint, enabled = !same) { move(dir) }
            }
            folder(t("Folder with downloads"), root, "folder")
            if (settings?.showCategories != false) for (c in categories) folder(categoryName(c, c.id), c.saveDir ?: File(root, c.name).path, c.icon, Prism.colors.tint(categoryTint(c.id)))
            val recent = remember { Recent.read(context) }.filter { r -> r != root && categories.none { (it.saveDir ?: File(root, it.name).path) == r } }
            if (recent.isNotEmpty()) Divider(0.dp)
            for (r in recent) folder(shown(File(r).name), r, "history")
            Divider(0.dp)
            ListRow(t("Choose another folder"), Modifier.testTag("move.other"), icon = "folder-open") { pick() }
        }
    }
}
