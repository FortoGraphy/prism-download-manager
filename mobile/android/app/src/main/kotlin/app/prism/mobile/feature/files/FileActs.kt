package app.prism.mobile.feature.files

import android.content.Context
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Modifier
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.Message
import app.prism.mobile.components.Messages
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.readingTime
import app.prism.mobile.components.ready
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.Text as CoreText
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.Outlet
import app.prism.mobile.feature.downloads.isArchive
import app.prism.mobile.feature.player.fileTrack
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import java.io.File
import kotlinx.coroutines.launch

/** Everything that can be done with files, in the order of the menu; a line stands between groups. */
enum class FileAct(val label: String, val icon: String, val group: Int, val danger: Boolean = false) {
    Open(tk("Open"), "open-file", 0),
    OpenIn(tk("Open in…"), "external", 0),
    Share(tk("Share"), "share", 0),
    Send(tk("Send with Prism Send…"), "send", 0),
    Gallery(tk("Save to Gallery"), "images", 0),
    Convert(tk("Convert"), "convert", 1),
    Shrink(tk("Make smaller"), "shrink", 1),
    Zip(tk("Pack into ZIP"), "compressed", 1),
    Extract(tk("Extract here"), "file-archive", 1),
    Rename(tk("Rename"), "rename", 2),
    Move(tk("Move to folder…"), "folder-open", 2),
    Download(tk("Show the download"), "download", 2),
    Delete(tk("Delete"), "trash", 3, danger = true),
}

/** Which of them make sense for these files. What doesn't isn't shown at all. */
fun fileActs(files: List<LibraryFile>, send: Boolean, hidden: Boolean, extractable: Boolean): List<FileAct> {
    if (files.isEmpty()) return emptyList()
    val one = files.size == 1
    val kinds = files.map { it.kind }.toSet()
    val media = kinds.all { it == FileKind.Video || it == FileKind.Music || it == FileKind.Picture } && files.none { it.isFolder }
    return FileAct.entries.filter { a ->
        when (a) {
            FileAct.Open -> one
            FileAct.OpenIn -> one && !files[0].isFolder
            FileAct.Share, FileAct.Move, FileAct.Delete -> true
            // One archive is packed already.
            FileAct.Zip -> !(one && files[0].kind == FileKind.Archive)
            FileAct.Send -> send
            FileAct.Gallery -> hidden && kinds.all { it == FileKind.Video || it == FileKind.Picture }
            // One format for all of them, so only of one kind.
            FileAct.Convert -> media && kinds.size == 1
            FileAct.Shrink -> media
            FileAct.Extract -> one && !files[0].isFolder && (extractable || isArchive(files[0].name))
            FileAct.Rename -> one
            FileAct.Download -> one && files[0].itemId != null
        }
    }
}

/**
 * Files a sheet is about. A route is saved with the screen, so many of them are only kept here;
 * when the system ends the app meanwhile, such a sheet closes.
 */
object Handful {
    private const val MOST = 60
    private val kept = LinkedHashMap<String, List<String>>()
    private var next = 0

    fun put(paths: List<String>): String {
        if (paths.size <= MOST) return paths.joinToString("\n")
        while (kept.size > 4) kept.remove(kept.keys.first())
        return "#${next++}".also { kept[it] = paths }
    }

    fun get(text: String?): List<String> = when {
        text == null -> emptyList()
        text.startsWith("#") -> kept[text].orEmpty()
        else -> text.split('\n').filter { it.isNotEmpty() }
    }
}

private const val SEND = "sendTo"

/** Does a [FileAct]. What needs a question or a name asks in a dialog that [rememberFileDoer] draws. */
@Stable
class FileDoer internal constructor(private val app: PrismApp, private val nav: Nav, private val context: Context) {
    /** Told the paths right after they went from the lists. */
    internal var onDeleted: (Set<String>) -> Unit = {}
    internal var renaming by mutableStateOf<LibraryFile?>(null)
    private val library = app.library

    fun can(files: List<LibraryFile>): List<FileAct> = fileActs(
        files, nav.has(SEND), files.all { Outlet.hiddenFromGallery(context, it.path) },
        files.singleOrNull()?.itemId?.let { app.store.items.value[it]?.extractable } == true,
    )

    /** @param around What stands on the screen with it: the player and the pictures go on through these. */
    fun open(file: LibraryFile, around: List<LibraryFile> = listOf(file)) {
        when {
            file.isFolder -> nav.open("folder", "path" to file.path)
            file.kind == FileKind.Video || file.kind == FileKind.Music -> {
                val kind = file.kind
                val list = near(around.filter { it.kind == kind && !it.isFolder }, file)
                app.player.play(list.map(::track), list.indexOfFirst { it.path == file.path }.coerceAtLeast(0))
                nav.open("player", "path" to file.path)
            }
            file.kind == FileKind.Picture && Pictures.can(file.name) -> {
                Pictures.around = near(around.filter { it.kind == FileKind.Picture }, file).map { it.path }
                nav.open("picture", "path" to file.path)
            }
            // Few phones open archives themselves: Prism shows what is inside and extracts it.
            isArchive(file.name) -> nav.open("archive", "path" to file.path)
            else -> Outlet.open(context, file.path)
        }
    }

    private fun track(f: LibraryFile) = fileTrack(f.path, f.title, seconds = f.duration)

    fun run(act: FileAct, files: List<LibraryFile>) {
        val first = files.firstOrNull() ?: return
        val paths = files.map { it.path }
        when (act) {
            FileAct.Open -> open(first)
            FileAct.OpenIn -> Outlet.open(context, first.path)
            FileAct.Share -> Outlet.share(context, paths)
            FileAct.Send -> nav.open(SEND, "paths" to Handful.put(paths))
            FileAct.Gallery -> Outlet.toGallery(context, paths)
            FileAct.Convert -> nav.open("convert", "paths" to Handful.put(paths))
            FileAct.Shrink -> nav.open("shrink", "paths" to Handful.put(paths))
            FileAct.Zip -> app.actions.run { core ->
                val jobs = core.zip(paths)
                app.scope.launch { library.follow(jobs) }
            }
            FileAct.Extract -> nav.open("archive", "path" to first.path, "go" to "1")
            FileAct.Rename -> renaming = first
            FileAct.Move -> nav.open("moveFiles", "paths" to Handful.put(paths))
            FileAct.Download -> first.itemId?.let { nav.open("item", "id" to it) }
            FileAct.Delete -> {
                delete(files)
                onDeleted(files.mapTo(HashSet()) { it.path })
            }
        }
    }

    /** They go from every list now, and for good when Undo isn't offered any more. No screen is needed for it. */
    internal fun delete(files: List<LibraryFile>) {
        val bin = library.bin
        val going = files.filterNot { bin.has(it.path) }
        if (going.isEmpty()) return
        // A deleted video doesn't play on.
        app.player.filesChanged(going.mapTo(HashSet()) { it.path }, forget = false)
        var offer: Message? = null
        // A little longer than the offer, so a tap in its last moment still counts.
        val turn = bin.put(going, app.readingTime(Messages.UNDO) + 400) { offer?.let(app.messages::dismiss) }
        offer = app.messages.offer(
            going.singleOrNull()?.let { t("Deleted: {name}", "name" to shown(it.shownName)) } ?: t("{count} files deleted", "count" to going.size),
            refused = { bin.finish(turn) },
        ) { if (bin.undo(turn)) library.refresh() }
    }

    /** Its new path. The kind of the file (what stands after the dot) never changes here. */
    internal suspend fun rename(file: LibraryFile, name: String): String {
        val end = if (file.isFolder) "" else ending(file.name)
        val new = app.core.call { it.renameFile(file.path, name.trim() + end) }
        if (new != file.path) {
            app.player.filesChanged(emptySet(), mapOf(file.path to fileTrack(new, null, seconds = file.duration)))
            library.renamed(file.path, new)
            Folders.announce(app, file.path, new)
            library.refresh()
        }
        return new
    }

    private companion object {
        /** The player and the viewer get at most this many files around the opened one. */
        const val MOST = 1000

        fun near(all: List<LibraryFile>, file: LibraryFile): List<LibraryFile> {
            val at = all.indexOfFirst { it.path == file.path }
            if (at < 0) return listOf(file)
            if (all.size <= MOST) return all
            val from = (at - MOST / 4).coerceAtLeast(0)
            return all.subList(from, minOf(all.size, from + MOST))
        }
    }
}

/** ".mp4" of "video.mp4", ".tar.gz" of an archive; nothing when a name only begins with a dot. */
internal fun ending(name: String): String {
    val at = name.lastIndexOf('.')
    if (at <= 0 || name.length - at > 12) return ""
    val end = name.substring(at)
    return if (name.substring(0, at).endsWith(".tar", ignoreCase = true) && at > 4) name.substring(at - 4) else end
}

@Composable
fun rememberFileDoer(onRenamed: (old: String, new: String) -> Unit = { _, _ -> }, onDeleted: (Set<String>) -> Unit = {}): FileDoer {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val doer = remember(app, nav, context) { FileDoer(app, nav, context) }
    SideEffect { doer.onDeleted = onDeleted }
    // The open window of a new name stays when the phone turns.
    var question by rememberSaveable { mutableStateOf<String?>(null) }
    LaunchedEffect(doer) {
        question?.let { p -> doer.renaming = app.library.files.value?.firstOrNull { it.path == p } ?: fileOf(p) }
        snapshotFlow { doer.renaming }.collect { question = it?.path }
    }
    doer.renaming?.let { file -> RenameDialog(doer, file, onRenamed) }
    return doer
}

@Composable
private fun RenameDialog(doer: FileDoer, file: LibraryFile, onRenamed: (String, String) -> Unit) {
    val app = LocalApp.current
    val end = if (file.isFolder) "" else ending(file.name)
    var name by rememberSaveable(file.path) { mutableStateOf(file.name.removeSuffix(end)) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    fun go() {
        if (busy) return
        busy = true
        app.scope.launch {
            try {
                val new = doer.rename(file, name)
                doer.renaming = null
                onRenamed(file.path, new)
            } catch (e: Exception) {
                error = Problem.of(e).text.tr()
            } finally {
                busy = false
            }
        }
    }
    // The dialog says it wants to close before it confirms; it stays until the name is right.
    ConfirmDialog(t("Rename"), t("Rename"), { go() }, onDismiss = {}, onCancel = { doer.renaming = null }) {
        TextField(name, { name = it.replace("\n", ""); error = null }, Modifier.ready().testTag("rename.name"), label = t("Name"), error = error, onAction = { go() }, chosen = true, trailing = if (end.isEmpty()) null else ({ Text(end, Modifier.padding(end = 16.dp), style = Prism.type.body, color = Prism.colors.text2) }))
    }
}

/**
 * Moves files to [dir]; the core remembers the new place of those in the list. A taken name gets a
 * number. How many moved and why the first of the others stayed.
 */
internal suspend fun PrismApp.moveFiles(files: List<LibraryFile>, dir: File): Moved {
    val done = core.call { it.moveFiles(files.map { f -> f.path }, dir.path) }
    val renamed = done.moved.filter { it.from != it.to }.associate { it.from to it.to }
    if (renamed.isNotEmpty()) {
        val known = files.associateBy { it.path }
        player.filesChanged(emptySet(), renamed.mapValues { (old, new) -> fileTrack(new, known[old]?.title, seconds = known[old]?.duration) })
        library.moved(renamed)
        Folders.announce(this, *(renamed.keys + renamed.values).toTypedArray())
    }
    library.refresh()
    return Moved(done.moved.size, done.kept.size, done.kept.firstOrNull()?.why)
}

internal class Moved(val count: Int, val kept: Int, val why: CoreText?)

/** The files a route is about: `path`, or `paths` from [Handful]. */
internal fun Route.files(): List<String> = Handful.get(this["paths"] ?: this["path"])
