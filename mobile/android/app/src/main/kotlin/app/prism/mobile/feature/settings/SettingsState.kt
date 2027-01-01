package app.prism.mobile.feature.settings

import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Row
import app.prism.mobile.core.ffi.Section
import app.prism.mobile.feature.player.player
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Changes of settings, the same for every screen that shows them. A new value shows at once and
 * is saved behind it, one after another; when the core refuses it, the old one comes back with
 * the reason.
 */
@Stable
internal class SettingsState private constructor(private val app: PrismApp) {
    /** The rows of this system; empty until the core runs. They never change. */
    var schema by mutableStateOf<List<Section>>(emptyList())
        private set

    private class Waiting(val value: Any?, val turn: Long)

    private val waiting = mutableStateMapOf<String, Waiting>()
    private val writes = Mutex()
    private var turns = 0L

    /** The settings as they are saved now. */
    fun saved(): String = app.store.settings.value?.json.orEmpty()

    val pending: Map<String, Any?> get() = waiting.mapValues { it.value.value }

    fun row(path: String): Row? = schema.firstNotNullOfOrNull { s -> s.groups.firstNotNullOfOrNull { g -> g.rows.firstOrNull { it.path == path } } }

    suspend fun load() {
        if (schema.isEmpty()) schema = app.core.call { it.settingsSchema() }.map { s ->
            // From Android 11 on the system itself shows every finished picture and video.
            if (Build.VERSION.SDK_INT < 30) s else s.copy(groups = s.groups.map { g -> g.copy(rows = g.rows.filter { it.path != "mobile.saveToGallery" }) }.filter { it.rows.isNotEmpty() })
        }
    }

    fun set(path: String, value: Any?) {
        app.scope.launch {
            try {
                write(path, value)
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e).copy(fix = Fix.RETRY)) { set(path, value) }
            }
        }
    }

    /** Saves and waits for the answer; throws when the core says no. */
    suspend fun write(path: String, value: Any?) {
        val turn = ++turns
        waiting[path] = Waiting(value, turn)
        try {
            writes.withLock {
                // A slider or held button is already further: only its last value is saved.
                if (waiting[path]?.turn != turn) return
                val after = withTimeout(LIMIT) { app.core.call { it.setSetting(path, jsonOf(value)) } }
                // The news comes as an event; without it the old value would flash.
                withTimeoutOrNull(1000) { app.store.settings.first { it?.json == after.json } }
                // Without a history nothing of what was watched is kept either.
                if (path == "mobile.tube.history" && value == false) app.scope.launch { app.player.forgetWatched() }
            }
        } finally {
            if (waiting[path]?.turn == turn) waiting.remove(path)
        }
    }

    companion object {
        private const val LIMIT = 15_000L
        private var one: SettingsState? = null

        /** Only from the main thread. */
        fun of(app: PrismApp): SettingsState = one ?: SettingsState(app).also { one = it }
    }
}

/** The settings with what is being saved; `null` until the core runs. */
@Composable
internal fun rememberValues(): Values? {
    val app = LocalApp.current
    val state = SettingsState.of(app)
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val json = settings?.json ?: return null
    val saved = remember(json) { Values(json) }
    return saved.with(state.pending)
}

@Composable
internal fun rememberSettings(): SettingsState {
    val app = LocalApp.current
    val state = SettingsState.of(app)
    LaunchedEffect(state) { runCatching { state.load() } }
    return state
}
