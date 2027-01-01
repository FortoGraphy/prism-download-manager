package app.prism.mobile.feature.player

import android.util.AtomicFile
import android.util.Log
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Where the user stopped in a file, and how long it is. Seconds. */
data class Position(val at: Int, val of: Int) {
    val fraction: Float get() = if (of <= 0) 0f else (at.toFloat() / of).coerceIn(0f, 1f)
}

/**
 * Positions of long files, newest first, by their paths. Videos of Prism Tube have theirs in the
 * core. Written a moment after a change, off the main thread; a broken file means only that videos
 * start from the beginning.
 */
class Positions(file: File, private val scope: CoroutineScope) {
    private val file = AtomicFile(file)
    private val _all = MutableStateFlow<Map<String, Position>>(emptyMap())
    val all: StateFlow<Map<String, Position>> = _all

    private val loaded = CompletableDeferred<Unit>()

    /** Ends once the file was read. */
    suspend fun ready() = loaded.await()

    init {
        scope.launch {
            val read = withContext(Dispatchers.IO) { read() }
            // What was played before the file was read is newer.
            _all.value = _all.value + (read - _all.value.keys)
            loaded.complete(Unit)
            _all.drop(1).collectLatest {
                delay(400)
                withContext(Dispatchers.IO) { write(it) }
            }
        }
    }

    operator fun get(path: String): Position? = _all.value[path]

    /** Remembers [at] seconds of [of], or forgets the file when it is at the start or at the end. */
    fun set(path: String, at: Int, of: Int) {
        val rest = _all.value - path
        _all.value = if (worth(at, of)) (mapOf(path to Position(at, of)) + rest).entries.take(MOST).associate { it.toPair() } else rest
    }

    fun forget(path: String) {
        if (path in _all.value) _all.value -= path
    }

    /** The file was renamed or moved. */
    fun moved(from: String, to: String) {
        val p = _all.value[from] ?: return
        _all.value = mapOf(to to p) + (_all.value - from - to)
    }

    private fun read(): Map<String, Position> = try {
        parse(String(file.readFully()))
    } catch (_: java.io.FileNotFoundException) {
        emptyMap()
    } catch (e: java.io.IOException) {
        Log.w("Prism", "the positions can't be read", e)
        emptyMap()
    }

    private fun write(all: Map<String, Position>) {
        val out = try {
            file.startWrite()
        } catch (e: java.io.IOException) {
            Log.w("Prism", "the positions can't be written", e)
            return
        }
        try {
            out.write(print(all).toByteArray())
            file.finishWrite(out)
        } catch (e: java.io.IOException) {
            Log.w("Prism", "the positions can't be written", e)
            file.failWrite(out)
        }
    }

    companion object {
        const val MOST = 500

        /** Shorter ones start from the beginning. */
        private const val LONG = 4 * 60

        /** Whether going on from here makes sense. */
        fun worth(at: Int, of: Int): Boolean = of >= LONG && at >= 15 && at < of - maxOf(20, of / 40).coerceAtMost(180)

        /** A line for each: seconds, length, the path (which can hold anything but a new line is escaped). */
        internal fun print(all: Map<String, Position>) = all.entries.joinToString("\n") { (path, p) ->
            "${p.at}\t${p.of}\t${path.replace("\\", "\\\\").replace("\n", "\\n")}"
        }

        internal fun parse(text: String): Map<String, Position> = text.lineSequence().mapNotNull { line ->
            val (at, of, path) = line.split('\t', limit = 3).takeIf { it.size == 3 } ?: return@mapNotNull null
            Position(at.toIntOrNull() ?: return@mapNotNull null, of.toIntOrNull() ?: return@mapNotNull null).let { unescape(path) to it }
        }.toMap()

        private fun unescape(s: String) = buildString {
            var i = 0
            while (i < s.length) {
                if (s[i] == '\\' && i + 1 < s.length) {
                    append(if (s[i + 1] == 'n') '\n' else s[i + 1])
                    i += 2
                } else append(s[i++])
            }
        }
    }
}
