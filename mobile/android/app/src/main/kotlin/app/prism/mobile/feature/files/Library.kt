package app.prism.mobile.feature.files

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.platform.LocalContext
import app.prism.mobile.PrismApp
import app.prism.mobile.components.Message
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.CategorySize
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.Storage
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.Outlet
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.Tone
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.prism
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull

/** How Files looks: small choices of the user, kept on the phone. */
@Immutable
data class FilesLook(val grid: Boolean = true, val sort: FileSort = FileSort.Newest)

/**
 * The files of Prism on this phone, read once for all screens. The list stays while a newer one is
 * being read, so coming back shows it at once.
 */
class Library private constructor(private val app: PrismApp) {
    private val _files = MutableStateFlow<List<LibraryFile>?>(null)
    val files: StateFlow<List<LibraryFile>?> = _files

    private val _storage = MutableStateFlow<Storage?>(null)
    val storage: StateFlow<Storage?> = _storage

    /** Everything as it was read; [files] and [storage] are without what is in the [bin]. */
    private var all: List<LibraryFile>? = null
    private var room: Storage? = null

    /** Deleted files that can still come back. */
    val bin: FileBin = FileBin(app.scope, ::show, ::remove)

    private val _problem = MutableStateFlow<Problem?>(null)
    /** Why nothing could be read; the last good list stays in [files]. */
    val problem: StateFlow<Problem?> = _problem

    private val file by lazy { app.getSharedPreferences("files", Context.MODE_PRIVATE) }
    private val _look by lazy { MutableStateFlow(FilesLook(file.getBoolean("grid", true), FileSort.entries.firstOrNull { it.name == file.getString("sort", null) } ?: FileSort.Newest)) }
    val look: StateFlow<FilesLook> get() = _look

    fun look(how: FilesLook.() -> FilesLook) {
        _look.value = _look.value.how()
        file.edit().putBoolean("grid", _look.value.grid).putString("sort", _look.value.sort.name).apply()
    }

    /** One reading at a time; however often it is asked for meanwhile, one more follows. */
    private val asked = Channel<Unit>(Channel.CONFLATED)

    init {
        app.scope.launch { for (x in asked) read() }
    }

    fun refresh() {
        asked.trySend(Unit)
    }

    /** One after another: an older reading mustn't bring back what was deleted during it. */
    private val turn = Mutex()

    private suspend fun read() = turn.withLock {
        try {
            val (files, storage) = withTimeout(WAIT) { app.core.call { it.library() to it.storage() } }
            val pieces = files.filter { PIECES in it.path }
            val received = app.store.items.value.all.filter { it.kind == ItemKind.RECEIVED }.mapTo(HashSet()) { it.id }
            all = named(if (pieces.isEmpty()) files else files - pieces.toSet(), received)
            room = if (pieces.isEmpty()) storage else storage.copy(categories = storage.categories.less(pieces), unfinished = storage.unfinished + pieces.sumOf { it.size })
            show()
            _problem.value = null
        } catch (e: Exception) {
            // The time limit is a problem to say; a real cancellation is thrown on.
            _problem.value = Problem.of(e).let { if (it.fix == Fix.NONE) it.copy(fix = Fix.RETRY) else it }
        }
    }

    /** Runs while a screen shows files: reads them anew when a download or a conversion ends. */
    suspend fun watch() {
        refresh()
        val finished = app.store.items.map { l -> l.all.filter { it.status == Status.COMPLETED }.map { listOf(it.id, it.path, it.trashed, it.category, it.archive?.state) } }
        val made = app.store.mediaJobs.map { l -> l.count { it.state == MediaJobState.DONE } }
        var first = true
        combine(finished, made) { a, b -> a to b }.distinctUntilChanged().flowOn(Dispatchers.Default).conflate().collect {
            if (!first) refresh()
            first = false
            // Many small downloads may end in a row.
            delay(700)
        }
    }

    /** The lists without what the user has just deleted. */
    private fun show() {
        val gone = bin.files.value
        _files.value = all?.let(bin::without)
        _storage.value = room?.without(gone)
        _changed.value = lasting + gone.associate { it.path to null }
        app.store.hide("files", if (gone.isEmpty()) null else bin::has)
    }

    /** The end of [bin]. That it worked was said already. */
    private suspend fun remove(files: List<LibraryFile>) {
        val paths = files.map { it.path }
        try {
            val gone = app.core.call { it.deleteFiles(paths) }.toInt()
            Folders.announce(app, *paths.toTypedArray())
            if (gone < files.size) app.messages.toast(t("{done} of {count} files deleted. The rest can't be deleted.", "done" to gone, "count" to files.size), "status-error", Tone.Warning)
        } catch (e: Exception) {
            app.messages.problem(Problem.of(e))
        }
        // What can't be deleted is in the lists again after this.
        read()
        val gone = paths - all.orEmpty().mapTo(HashSet()) { it.path }
        app.player.filesChanged(gone.toSet())
        lasting = lasting + gone.associateWith { null }
    }

    private var lasting = emptyMap<String, String?>()
    private val _changed = MutableStateFlow<Map<String, String?>>(emptyMap())
    /** Files renamed or moved (their new path) and deleted (`null`) since the app runs, for screens with an own list. */
    val changed: StateFlow<Map<String, String?>> = _changed

    /** Where a file is now; `null` when it was deleted. */
    fun now(path: String, changes: Map<String, String?> = changed.value): String? {
        return follow(path, changes) { !bin.has(it) && File(it).exists() }
    }

    fun renamed(old: String, new: String) {
        lasting = lasting - new + (old to new)
        all = all?.map { if (it.path == old) it.copy(path = new, name = File(new).name, title = null) else it }
        show()
    }

    /** From where to where. The list is right after the next reading. */
    fun moved(places: Map<String, String>) {
        lasting = lasting - places.values.toSet() + places
        show()
    }

    // ----- jobs of the media tools --------------------------------------------------------------

    private val mine = HashSet<String>()

    /** Says when these end, wherever the user is by then. [begun] said that they began. */
    fun follow(jobs: List<MediaJob>, begun: Message? = null) {
        var stopped = 0
        for (job in jobs) if (mine.add(job.id)) app.scope.launch {
            val states = app.store.mediaJobs.map { l -> l.firstOrNull { it.id == job.id } }
            // The core's answer can be here before the list has the job; gone is only one that was in it.
            withTimeoutOrNull(5_000) { states.first { it != null } }
            val end = states.first { it == null || it.state in OVER }
            mine -= job.id
            // The user stopped them all: "Converting" under that would not be true any more.
            if ((end == null || end.state == MediaJobState.CANCELLED) && ++stopped == jobs.size && begun != null) app.messages.dismiss(begun)
            if (end == null) return@launch
            val out = end.output
            when (end.state) {
                MediaJobState.DONE -> {
                    if (out != null) Folders.announce(app, out)
                    refresh()
                    val name = shown(middleTruncate(File(out ?: end.name).name, 36))
                    app.messages.toast(t("Done: {name}", "name" to name), action = if (out != null) t("Share") else null) { if (out != null) Outlet.share(app, listOf(out)) }
                }
                // The reason stays on the screen of Files, too.
                MediaJobState.FAILED -> app.messages.toast(end.problem?.tr() ?: t("Failed"), "status-error", Tone.Danger)
                else -> Unit
            }
        }
    }

    companion object {
        private const val WAIT = 30_000L
        /**
         * The core counts pieces of a stream that is still coming as finished files; here they are
         * unfinished ones: `video.mp4.prismpart.d/seg-000001.ts`.
         */
        private const val PIECES = ".prismpart.d/"
        val OVER = setOf(MediaJobState.DONE, MediaJobState.FAILED, MediaJobState.CANCELLED)
        private var one: Library? = null

        /** On the main thread. */
        fun of(app: PrismApp): Library = one ?: Library(app).also { one = it }

        /** Prism leaves the screen: nobody sees the offer of Undo any more. */
        fun left() {
            one?.bin?.finish()
        }

        /** What was deleted a moment ago is gone when this returns. */
        suspend fun settle() {
            one?.bin?.settle()
        }
    }
}

val Context.library: Library get() = Library.of(prism)
val LocalLibrary: Library @Composable get() = LocalContext.current.library

/** Where a file is after [changes]; `null` when it was deleted. */
internal fun follow(path: String, changes: Map<String, String?>, there: (String) -> Boolean): String? {
    var at = path
    // A few renamings in a row; two names changed there and back must not go round for ever.
    repeat(8) {
        if (at !in changes) return at
        val to = changes[at]
        // Downloaded once more under the old name: another file. (Only other capitals are the same one.)
        if (!to.equals(at, ignoreCase = true) && there(at)) return at
        at = to ?: return null
    }
    return at
}

/** What stays of the categories without some files. */
internal fun List<CategorySize>.less(files: List<LibraryFile>): List<CategorySize> {
    val by = files.groupBy { it.category }
    return mapNotNull { c ->
        val gone = by[c.category] ?: return@mapNotNull c
        val left = c.files - minOf(c.files, gone.size.toUInt())
        if (left == 0u) null else c.copy(files = left, bytes = c.bytes - minOf(c.bytes, gone.sumOf { it.size }))
    }
}

/** What another device sent has that device's name as its title; a file needs its own. */
internal fun named(files: List<LibraryFile>, received: Set<String>): List<LibraryFile> =
    if (received.isEmpty()) files else files.map { if (it.title != null && it.itemId in received) it.copy(title = null) else it }

/** A file as [LibraryFile] straight from the disk: for what the core's list doesn't have (files of a torrent). */
suspend fun fileOf(path: String): LibraryFile? = withContext(Dispatchers.IO) { File(path).takeIf { it.exists() }?.let(::fromDisk) }

internal fun fromDisk(f: File): LibraryFile {
    val (icon, tint) = if (f.isDirectory) "folder" to "type-other" else kindOf(f.name).look()
    return LibraryFile(f.path, f.name, "", if (f.isDirectory) 0uL else f.length().toULong(), f.lastModified(), "", null, f.isDirectory, null, null, null, icon, tint)
}

/** The endings of data that is still coming, as the core knows them. */
private val COMING = listOf(".prism", ".part", ".ytdl", ".prismpart", ".prismpart.d", ".tmp", ".prism-part", ".prismmeta.txt")

/** Not a file yet, or not one for people: a folder doesn't show it and doesn't count it. */
internal fun coming(name: String): Boolean =
    name.startsWith('.') || name.contains(".prismtmp.", ignoreCase = true) || COMING.any { name.endsWith(it, ignoreCase = true) }
