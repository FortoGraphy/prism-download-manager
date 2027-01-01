package app.prism.mobile.feature.downloads

import android.content.Context
import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.MobileData
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.i18n.I18n
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import org.json.JSONObject

/** How long a finished beam stays lit before its row moves down. */
private const val FAREWELL = 700L

/**
 * What the home screen and "All downloads" show. One for the whole app, so both always agree; it
 * is sorted and counted off the main thread, as there can be thousands of rows.
 */
@Stable
@OptIn(ExperimentalCoroutinesApi::class)
class HomeModel internal constructor(private val app: PrismApp) {
    private val memory = OrderMemory(app)
    private var asked by mutableStateOf(memory.read())
    private val asks = MutableStateFlow(asked)

    /** What "All downloads" was asked to show; the sheet of the filter changes it too. */
    var wanted: Wanted
        get() = asked
        set(value) {
            if (value.sort != asked.sort || value.ascending != asked.ascending) memory.write(value)
            asked = value
            asks.value = value
        }

    private val _missing = MutableStateFlow(emptySet<String>())

    /** Finished downloads whose file isn't there any more. */
    val missing: StateFlow<Set<String>> get() = _missing

    private val clock = MutableStateFlow(0)
    private var before = emptyList<Item>()
    private val leaving = HashMap<String, Long>()

    // Kept up to date also under other tabs: coming back must not show for a moment how it was before.
    val now: StateFlow<Now?> = combine(app.store.items, clock) { items, _ ->
        val time = SystemClock.uptimeMillis()
        leaving.values.removeAll { it <= time }
        for (b in before) if (b.runs() && items[b.id]?.let { it.status == Status.COMPLETED && !it.trashed } == true && b.id !in leaving) {
            leaving[b.id] = time + FAREWELL
            app.scope.launch {
                delay(FAREWELL + 20)
                clock.value++
            }
        }
        listed(items) { now(it, leaving.keys.toSet(), app.store.settings.value?.mobile?.network?.policy == MobileData.WIFI_ONLY) }?.also { before = it.running }
    }.conflate().flowOn(Dispatchers.Default).stateIn(app.scope, SharingStarted.Lazily, null)

    private val ticks = asks.map { it.sort.moving }.distinctUntilChanged().flatMapLatest { moving ->
        if (!moving) flowOf(0) else flow {
            var n = 0
            while (true) {
                emit(n++)
                delay(2500)
            }
        }
    }

    /** All of them; only while somebody looks. */
    val list: StateFlow<Listing?> = combine(app.store.items, asks, _missing, ticks) { items, w, m, _ ->
        listed(items) { listing(it, w, m, { id -> app.store.progress(id).value }, I18n.locale) }
    }.conflate().flowOn(Dispatchers.Default).stateIn(app.scope, SharingStarted.WhileSubscribed(3000), null)

    private var looking: Job? = null

    /** Looks which files are still there; other apps can delete them at any time. */
    fun look(soon: Long = 0) {
        looking?.cancel()
        looking = app.scope.launch {
            delay(soon)
            try {
                _missing.value = app.core.call { it.missingFiles() }.toSet()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // Nothing the user asked for: the rows only stay as they were.
                android.util.Log.w("Prism", "missing files can't be looked for", e)
            }
        }
    }
}

private var made: HomeModel? = null

@Composable
internal fun homeModel(): HomeModel {
    val app = LocalApp.current
    return made ?: HomeModel(app).also { made = it }
}

/** Looks for files that went away, whenever the user comes back to a list of downloads. */
@Composable
internal fun Looking(model: HomeModel, finished: Int) {
    LifecycleResumeEffect(model) {
        model.look()
        onPauseOrDispose { }
    }
    LaunchedEffect(finished) { if (finished > 0) model.look(soon = 1500) }
}

/** The order of the list stays for the next start, as the PC keeps its own. */
private class OrderMemory(context: Context) {
    private val prefs = context.getSharedPreferences("downloads", Context.MODE_PRIVATE)
    fun read() = Wanted(
        sort = Sort.entries.firstOrNull { it.name == prefs.getString("sort", null) } ?: Sort.Added,
        ascending = prefs.getBoolean("ascending", false),
    )

    fun write(w: Wanted) = prefs.edit().putString("sort", w.sort.name).putBoolean("ascending", w.ascending).apply()
}

/** One value of the settings' JSON that has no field of its own; `null` when it isn't there. */
internal fun text(json: String, vararg path: String): String? = runCatching {
    var o = JSONObject(json)
    for (p in path.dropLast(1)) o = o.getJSONObject(p)
    if (o.isNull(path.last())) null else o.get(path.last()).toString()
}.getOrNull()
