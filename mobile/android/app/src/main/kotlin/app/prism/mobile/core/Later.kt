package app.prism.mobile.core

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.components.Message
import app.prism.mobile.components.Messages
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * What can't be taken back happens only when nobody wants it back any more: the screens show it as
 * done at once, and for some seconds there is Undo instead of a question before it. If the system
 * ends Prism meanwhile, nothing has happened. Only from the main thread.
 */
class Later(private val scope: CoroutineScope, private val messages: Messages, private val millis: () -> Long) {
    private inner class Wait(val key: String, val back: () -> Unit, val act: suspend () -> Unit) {
        var message: Message? = null
        var timer: Job? = null
    }

    private var waiting: Wait? = null
    private var going: Job? = null

    /** What the screens show as gone already, although it waits. */
    var pending by mutableStateOf<String?>(null)
        private set

    /** [back] puts the screens right after Undo, [act] is the thing itself. What waited before goes now. */
    fun run(key: String, said: String, back: () -> Unit = {}, act: suspend () -> Unit) {
        finish()
        val w = Wait(key, back, act)
        waiting = w
        pending = key
        w.message = messages.offer(said, refused = { finish(w) }) {
            if (waiting !== w) return@offer
            w.timer?.cancel()
            waiting = null
            pending = null
            back()
        }
        w.timer = scope.launch {
            // A little longer than the offer, so a tap in its last moment still counts.
            delay(millis() + 400)
            finish(w)
        }
    }

    /** Prism left the screen: nobody can want it back any more. */
    fun left() = finish()

    /** [key] mustn't wait any more: it is done when this returns. */
    suspend fun now(key: String) {
        if (waiting?.key == key) finish()
        going?.join()
    }

    private fun finish(only: Wait? = null) {
        val w = waiting ?: return
        if (only != null && only !== w) return
        w.timer?.cancel()
        waiting = null
        messages.dismiss(w.message)
        going = scope.launch {
            try {
                w.act()
            } finally {
                if (waiting == null) pending = null
            }
        }
    }
}
