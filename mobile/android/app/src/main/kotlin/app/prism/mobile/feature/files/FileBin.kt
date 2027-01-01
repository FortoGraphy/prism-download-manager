package app.prism.mobile.feature.files

import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.Storage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * Files the user has deleted and can still have back. Every list is without them at once; the phone
 * loses them when the offer of Undo is over: after some seconds, when it is put away, with the next
 * deleting, or when Prism leaves the screen. It hangs on no screen. If the system ends Prism before
 * that, the files are simply in the list again: nothing gets lost. Only from the main thread.
 *
 * @param changed [files] are other ones than before.
 * @param delete Really deletes them, and says it when it can't.
 */
class FileBin(private val scope: CoroutineScope, private val changed: () -> Unit = {}, private val delete: suspend (List<LibraryFile>) -> Unit) {
    private val _files = MutableStateFlow<List<LibraryFile>>(emptyList())

    /** What no list shows: the files that wait, and those being deleted right now. */
    val files: StateFlow<List<LibraryFile>> = _files

    private var waiting = emptyList<LibraryFile>()
    private var closed: () -> Unit = {}
    private var turn = 0
    private var timer: Job? = null
    private var last: Job? = null

    /**
     * Those from before can't come back any more.
     *
     * @param closed Takes the offer of Undo away.
     * @return The number [undo] wants.
     */
    fun put(new: List<LibraryFile>, millis: Long, closed: () -> Unit = {}): Int {
        finish()
        val mine = ++turn
        waiting = new
        this.closed = closed
        show(_files.value + new)
        timer = scope.launch {
            delay(millis)
            finish(mine)
        }
        return mine
    }

    /** Nothing has happened to them yet. `false`: too late. */
    fun undo(turn: Int): Boolean {
        if (turn != this.turn || waiting.isEmpty()) return false
        timer?.cancel()
        val back = waiting
        waiting = emptyList()
        show(_files.value - back.toSet())
        return true
    }

    /** Now for good. [only]: when it is still about those. */
    fun finish(only: Int? = null): Job? {
        if (waiting.isEmpty() || only != null && only != turn) return null
        timer?.cancel()
        val going = waiting
        waiting = emptyList()
        closed()
        return scope.launch {
            try {
                delete(going)
            } finally {
                show(_files.value - going.toSet())
            }
        }.also { last = it }
    }

    /** Nothing waits and nothing is being deleted when this returns. */
    suspend fun settle() {
        finish()
        last?.join()
    }

    private fun show(files: List<LibraryFile>) {
        _files.value = files
        changed()
    }

    // ----- for the lists

    /** Also what lies in a deleted folder. */
    fun has(path: String): Boolean = _files.value.any { it.path == path || it.isFolder && path.startsWith(it.path + "/") }

    fun has(item: Item): Boolean = _files.value.any { it.itemId == item.id } || item.status == Status.COMPLETED && !item.trashed && has(item.path)

    fun without(list: List<LibraryFile>): List<LibraryFile> = if (_files.value.isEmpty()) list else list.filterNot { has(it.path) }
}

/** As if these files were gone already. */
internal fun Storage.without(files: List<LibraryFile>): Storage {
    if (files.isEmpty()) return this
    val size = minOf(files.sumOf { it.size }, usedByPrism)
    return copy(free = free + size, usedByPrism = usedByPrism - size, categories = categories.less(files))
}
