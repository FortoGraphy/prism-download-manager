package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.fixable
import app.prism.mobile.components.ready
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.TorrentFile
import app.prism.mobile.core.tr
import app.prism.mobile.feature.browser.again
import app.prism.mobile.feature.files.ending
import app.prism.mobile.feature.settings.categoryIcon
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.share.Shared
import app.prism.mobile.theme.Prism

/** What needs an answer, a name or a choice before it's done with one download or with several. */
@Composable
fun ActSheet(what: String, ids: String, with: String?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val all by app.store.items.collectAsStateWithLifecycle()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val wanted = remember(ids) { Several.get(ids) }
    val now = remember(all, wanted) { wanted.mapNotNull { all[it] } }
    // While the sheet goes away its downloads may already be gone; it must not change on the way.
    var kept by remember { mutableStateOf(now) }
    if (now.isNotEmpty()) kept = now
    LaunchedEffect(now.isEmpty(), phase) { if (now.isEmpty() && phase !is Phase.Starting) nav.close(entry) }
    val items = kept
    val first = items.firstOrNull() ?: return
    val close = { nav.close(entry) }
    when (what) {
        "delete" -> DeleteSheet(items, with == "files", close)
        "again" -> AgainSheet(items, close)
        "rename" -> RenameSheet(first, close)
        "note" -> NoteSheet(first, close)
        "move" -> MoveSheet(items, close)
        "category" -> CategorySheet(items, close)
        "queue" -> QueueSheet(items, close)
        "limit" -> LimitSheet(items, close)
        "files" -> FilesSheet(first, close)
        else -> LaunchedEffect(Unit) { close() }
    }
}

/** "“report.pdf”" or "3 downloads". */
@Composable
private fun named(items: List<Item>): String =
    if (items.size == 1) shown(middleTruncate(items[0].title, 90)) else t("{count} downloads", "count" to items.size)

/** Taking downloads off the list. Files stay unless the user says otherwise. */
@Composable
private fun DeleteSheet(items: List<Item>, filesFirst: Boolean, close: () -> Unit) {
    val app = LocalApp.current
    val c = Prism.colors
    val trashed = items.all { it.trashed }
    val trash = !app.actions.deletesForGood(files = false)
    val finished = items.any { it.status == Status.COMPLETED }
    val files = finished || items.any { it.downloaded > 0uL }
    fun go(withFiles: Boolean, forGood: Boolean = false) {
        if (withFiles && !forGood) app.actions.deleteWithFiles(items) else app.actions.delete(items, withFiles, forGood)
        close()
    }
    SheetBody(
        if (trashed) t("Delete permanently?") else if (filesFirst && files) t("Delete with files?") else if (trash) t("Move to trash?") else t("Remove from the list?"), close, Modifier.testTag("delete"),
        footer = {
            when {
                trashed -> PrismButton(t("Delete permanently"), { go(withFiles = true, forGood = true) }, Modifier.fillMaxWidth().testTag("delete.forever"), ButtonKind.Danger, "delete")
                else -> {
                    if (!filesFirst) PrismButton(if (trash) t("Move to trash") else t("Remove from the list"), { go(false) }, Modifier.fillMaxWidth().testTag("delete.list"), icon = if (trash) "trash" else "delete")
                    if (files) PrismButton(t("Delete with files"), { go(true) }, Modifier.fillMaxWidth().testTag("delete.files"), ButtonKind.Danger, "delete-completed")
                    if (filesFirst) PrismButton(if (trash) t("Move to trash") else t("Remove from the list"), { go(false) }, Modifier.fillMaxWidth().testTag("delete.list"), ButtonKind.Secondary, if (trash) "trash" else "delete")
                }
            }
        },
    ) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
            Text(named(items), style = Prism.type.bodyStrong, maxLines = 3)
            Text(
                when {
                    trashed -> t("The download and its file will be gone for good.")
                    finished && items.size > 1 -> if (trash) t("Finished files stay. You can restore the downloads from the trash.") else t("Finished files stay on the device.")
                    finished -> if (trash) t("The file stays. You can restore the download from the trash.") else t("The file stays on the device.")
                    trash -> t("You can restore it from the trash.")
                    else -> t("What is downloaded so far will be deleted.")
                },
                style = Prism.type.body, color = c.text2,
            )
        }
    }
}

@Composable
private fun AgainSheet(items: List<Item>, close: () -> Unit) {
    val app = LocalApp.current
    SheetBody(
        t("Download again?"), close,
        footer = {
            PrismButton(t("Download again"), {
                app.actions.run { core -> items.forEach { core.again(it) } }
                close()
            }, Modifier.fillMaxWidth().testTag("again.go"), icon = "download-again")
        },
    ) {
        Text(
            if (items.size == 1) t("“{name}” downloads again from the start, and the new file replaces the one on disk.", "name" to shown(items[0].title))
            else t("{count} downloads start again from the beginning, and the new files replace the ones on disk.", "count" to items.size),
            Modifier.padding(horizontal = 20.dp, vertical = 8.dp), color = Prism.colors.text2,
        )
    }
}

/** One line to write and a button; what is wrong stands under the line. */
@Composable
private fun WriteSheet(title: String, label: String, start: String, close: () -> Unit, lines: Int = 1, mayBeEmpty: Boolean = false, help: String? = null, end: String = "", save: suspend (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf(start) }
    val doing = rememberDoing()
    val ready = mayBeEmpty || text.isNotBlank()
    val go = {
        if (ready) doing.run {
            save(text.trim())
            close()
        }
    }
    SheetBody(title, close, footer = { PrismButton(t("Save"), go, Modifier.fillMaxWidth().testTag("write.save"), enabled = ready, busy = doing.busy) }) {
        TextField(
            text, { text = Shared.capped(it); doing.problem = null }, Modifier.padding(horizontal = 20.dp, vertical = 8.dp).ready().testTag("write"), label = label, help = help,
            error = doing.problem?.text?.tr(), lines = lines, onAction = if (lines == 1) go else null,
            trailing = if (end.isEmpty()) null else ({ Text(end, Modifier.padding(end = 16.dp), style = Prism.type.body, color = Prism.colors.text2) }),
        )
    }
}

@Composable
private fun RenameSheet(item: Item, close: () -> Unit) {
    val app = LocalApp.current
    // The ending says what the file is, so it stays, as in Files.
    val end = if (item.isTorrent) "" else ending(item.fileName)
    WriteSheet(t("Rename"), t("File name"), item.fileName.removeSuffix(end), close, end = end) { name ->
        val new = if (name.endsWith(end, ignoreCase = true)) name else name + end
        if (new != item.fileName) app.core.call { it.changeItem(item.id, change(fileName = new)) }
    }
}

@Composable
private fun NoteSheet(item: Item, close: () -> Unit) {
    val app = LocalApp.current
    WriteSheet(t("Description"), t("Optional note"), item.description, close, lines = 5, mayBeEmpty = true) { note ->
        app.core.call { it.changeItem(item.id, change(description = note)) }
    }
}

@Composable
private fun MoveSheet(items: List<Item>, close: () -> Unit) {
    val app = LocalApp.current
    val context = LocalContext.current
    var dir by rememberSaveable { mutableStateOf<String?>(null) }
    val doing = rememberDoing()
    val pick = rememberFolderPicker { dir = it }
    val now = remember(items) { items.map { it.saveDir }.toSet().singleOrNull() }
    val recent = remember(dir) { Recent.read(context).filter { it != now } }
    SheetBody(
        t("Move to folder"), close,
        footer = {
            doing.problem?.let { ErrorLine(it) }
            PrismButton(t("Move here"), {
                val to = dir ?: return@PrismButton
                doing.run {
                    val (moved, stayed) = app.core.call { it.moveItems(items.map { i -> i.id }, to) }.let { it[0].toInt() to it[1].toInt() }
                    // It failed only because of the old folder: in the new one it goes on.
                    if (moved > 0) items.filter { it.status == Status.FAILED && it.fix == Fix.CHOOSE_FOLDER }.takeIf { it.isNotEmpty() }?.let { l -> app.actions.resume(*l.map { it.id }.toTypedArray()) }
                    close()
                    if (stayed > 0) app.messages.toast(t("Running and partly downloaded downloads, and torrents, stay in their folder."), "info")
                    else if (moved > 0) app.messages.toast(t("Moved: {count}", "count" to moved), "folder")
                }
            }, Modifier.fillMaxWidth().testTag("move.go"), enabled = dir != null, busy = doing.busy)
        },
    ) {
        Text(named(items), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), Prism.type.small, Prism.colors.text2, maxLines = 2)
        now?.let { ListRow(shown(Folders.shown(it)), detail = t("Now it is here"), icon = "folder", titleLines = 2) }
        val offered = (listOfNotNull(dir) + recent).distinct()
        offered.forEach { path ->
            val on = dir == path
            ListRow(shown(Folders.shown(path)), Modifier.semantics { selected = on }, icon = "folder", selected = on, titleLines = 2, trailing = { if (on) Icon("check", null, size = 20.dp, tint = Prism.colors.accent) }) { dir = path }
        }
        ListRow(t("Choose another folder"), Modifier.testTag("move.pick"), icon = "folder-open") { pick() }
    }
}

private class Choice<T>(val value: T, val title: String, val icon: String, val detail: String? = null)

/** One choice from a list, taken at once. */
@Composable
private fun <T> ChoiceSheet(title: String, options: List<Choice<T>>, now: Set<T>, close: () -> Unit, pick: suspend (T) -> Unit) {
    val doing = rememberDoing()
    val one = now.singleOrNull()
    SheetBody(title, close) {
        doing.problem?.let { ErrorLine(it, Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
        for (o in options) {
            val on = now.size == 1 && o.value == one
            ListRow(o.title, Modifier.semantics { selected = on }, o.detail, o.icon, iconTint = if (on) Prism.colors.accent else Color.Unspecified, selected = on, trailing = { if (on) Icon("check", null, size = 20.dp, tint = Prism.colors.accent) }) {
                if (on) close() else doing.run {
                    pick(o.value)
                    close()
                }
            }
        }
    }
}

@Composable
private fun CategorySheet(items: List<Item>, close: () -> Unit) {
    val app = LocalApp.current
    val categories by app.store.categories.collectAsStateWithLifecycle()
    ChoiceSheet(t("Move to category"), categories.sortedBy { it.position }.map { Choice(it.id, displayName(it.name), categoryIcon(it)) }, items.map { it.category }.toSet(), close) { id ->
        app.core.call { core -> items.filter { it.category != id }.forEach { core.changeItem(it.id, change(category = id)) } }
    }
}

@Composable
private fun QueueSheet(items: List<Item>, close: () -> Unit) {
    val app = LocalApp.current
    val queues by app.store.queues.collectAsStateWithLifecycle()
    val none = Choice("", t("No queue"), "bolt", t("Starts as soon as there is room"))
    ChoiceSheet(
        t("Move to queue"), listOf(none) + queues.sortedBy { it.position }.map { q ->
            Choice(q.id, displayName(q.name), "queue", listOf(t("{count} at a time", "count" to q.maxConcurrent.toInt()), if (q.running) t("Running") else t("Stopped")).joinToString(" · "))
        },
        items.map { it.queueId.orEmpty() }.toSet(), close,
    ) { id -> app.core.call { it.moveToQueue(items.map { i -> i.id }, id.ifEmpty { null }) } }
}

@Composable
private fun LimitSheet(items: List<Item>, close: () -> Unit) {
    val app = LocalApp.current
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val used = items.map { it.speedLimit }.toSet()
    val limits = (settings?.speedPresets.orEmpty() + used).filter { it > 0uL }.distinct().sortedDescending()
    ChoiceSheet(t("Speed limit"), listOf(Choice(0uL, t("No limit"), "bolt")) + limits.map { Choice(it, formatSpeed(it), "speed-limiter") }, used, close) { limit ->
        app.core.call { core -> items.filter { it.speedLimit != limit }.forEach { core.changeItem(it.id, change(speedLimit = limit)) } }
    }
}

/** Which files of a torrent to download. */
@Composable
private fun FilesSheet(item: Item, close: () -> Unit) {
    val app = LocalApp.current
    var files by remember(item.id) { mutableStateOf<List<TorrentFile>?>(null) }
    var picked by remember(item.id) { mutableStateOf(emptySet<Int>()) }
    var opened by rememberSaveable { mutableStateOf(listOf<String>()) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    var again by remember { mutableIntStateOf(0) }
    val doing = rememberDoing()
    LaunchedEffect(item.id, again) {
        problem = null
        try {
            val l = app.core.call { it.torrentFiles(item.id) }
            picked = l.filter { it.picked }.map { it.index.toInt() }.toSet()
            files = l
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val all = files
    val size = remember(all, picked) { all.orEmpty().filter { it.index.toInt() in picked }.sumOf { it.size.toLong() } }
    SheetBody(
        t("Files"), close, scroll = false,
        footer = if (all == null) null else ({
            Text(t("Selected {count} of {total}", "count" to picked.size, "total" to all.size) + " · " + formatBytes(size), style = Prism.type.small, color = Prism.colors.text2)
            doing.problem?.let { ErrorLine(it) }
            PrismButton(t("Save"), {
                doing.run {
                    app.core.call { it.setTorrentFiles(item.id, picked.sorted().map { i -> i.toUInt() }) }
                    close()
                }
            }, Modifier.fillMaxWidth().testTag("files.save"), enabled = picked.isNotEmpty(), busy = doing.busy)
        }),
    ) {
        val wrong = problem
        when {
            wrong != null -> ErrorState(wrong.fixable(item), onFix = rememberFix { again++ })
            all == null -> SkeletonRows(5)
            else -> {
                val tree = remember(all) { Tree(all.map { leaf(it) }) }
                val rows = remember(tree, opened) { tree.rows(opened.toSet() + tree.folders.take(1)) }
                LazyColumn(Modifier.fillMaxWidth()) { treeRows(rows, picked, { picked = it }) { p -> opened = if (p in opened) opened - p else opened + p } }
            }
        }
    }
}

internal fun leaf(f: TorrentFile) = Leaf(f.index.toInt(), f.path, f.size.toLong(), f.icon, f.tint)
