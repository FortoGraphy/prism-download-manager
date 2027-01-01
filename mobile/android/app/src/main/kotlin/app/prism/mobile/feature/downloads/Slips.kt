package app.prism.mobile.feature.downloads

import android.os.SystemClock
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.prism.mobile.PrismApp
import app.prism.mobile.core.Phase
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.ffi.Transfer
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** What one tap began: at first only the wish, then its downloads, or why there are none. */
@Stable
class Slip internal constructor(internal val key: Long, val title: String?, val icon: String, val tint: String) {
    var ids by mutableStateOf<List<String>>(emptyList())
        internal set

    /** It was in the list before. */
    var already by mutableStateOf(false)
        internal set
    var problem by mutableStateOf<Problem?>(null)
        internal set
    internal var onFix: ((Fix) -> Unit)? = null

    /** The device whose files come by Prism Send; then it is about [transfer] and has no downloads. */
    var sender by mutableStateOf<String?>(null)
        internal set
    var transfer by mutableStateOf<Transfer?>(null)
        internal set

    /** More of its downloads may still come. */
    internal var open = true
    internal var changedAt = SystemClock.uptimeMillis()

    /** Counts what happened to it: with each change it stays for a while again. */
    var turn by mutableIntStateOf(0)
        internal set

    internal fun touch() {
        changedAt = SystemClock.uptimeMillis()
        turn++
    }
}

/**
 * Says at once that a download began, wherever it was asked for: the slip over the bar, the ray
 * that flies to Downloads, and the row that lights up in the list. What comes into the list is
 * noticed here by itself; [begin] is for the moment before, when only the tap is known.
 */
@Stable
class Slips(private val app: PrismApp) {
    var current by mutableStateOf<Slip?>(null)
        private set

    /** There is one, and the list on the screen doesn't say all of it already. */
    val shown get() = current != null && !silent
    internal var silent by mutableStateOf(false)

    /** Goes up with each new download: the ray flies then. */
    var beat by mutableIntStateOf(0)
        private set

    /** The download the list should show ("Show"). */
    var wanted by mutableStateOf<String?>(null)

    /** When downloads began or were shown, for the light on their rows. */
    private val lit = mutableStateMapOf<String, Long>()
    private var next = 0L

    init {
        app.scope.launch {
            app.store.phase.first { it is Phase.Ready }
            // One that was hidden for a while (its file could still come back) is no new one.
            val known = app.store.items.value.all.mapTo(HashSet()) { it.id }
            app.store.items.collect { now ->
                // The link was a page and no file: with its download the slip goes too.
                current?.let { s -> if (s.ids.isNotEmpty() && !s.open && s.problem == null && s.ids.all { it in known && now[it] == null }) drop(s) }
                val new = now.all.filter { it.id !in known && !it.trashed && it.kind != ItemKind.RECEIVED }
                now.all.mapTo(known) { it.id }
                // What another device or a schedule began while nobody looked is no news here.
                if (new.isNotEmpty() && app.visible.value) came(new)
            }
        }
        app.scope.launch {
            app.store.events.collect { e ->
                if (!app.visible.value) return@collect
                when (e) {
                    is Event.Completed -> if (e.item.kind != ItemKind.RECEIVED && (current?.ids?.contains(e.item.id) == true || app.store.settings.value?.showCompletion != false)) ended(e.item)
                    is Event.Failed -> ended(e.item)
                    else -> Unit
                }
            }
        }
    }

    /** A tap on "Download" was heard. End it with [went], [here], [fail] or [drop]. */
    fun begin(title: String?, icon: String = "download", tint: String = "accent"): Slip = Slip(next++, title, icon, tint).also { current = it }

    /** Files of Prism Send were let in away from its own screen. */
    fun lets(device: String, title: String, icon: String, tint: String) {
        current = Slip(next++, title, icon, tint).also {
            it.open = false
            it.sender = device
        }
    }

    /** How far they are. [seen]: their card is on the screen and says it. The end is said also when the slip was put away. */
    fun comes(x: Transfer, seen: Boolean) {
        val mine = current?.takeIf { s -> s.sender == x.device && s.transfer.let { it == null || it.id == x.id } }
        when {
            seen || x.state == SendState.CANCELLED -> if (mine != null) drop(mine)
            mine != null -> {
                val news = x.over && mine.transfer?.over != true
                mine.transfer = x
                if (news) mine.touch()
            }
            x.over -> {
                val f = x.files.firstOrNull()
                current = Slip(next++, f?.name, f?.icon ?: "download", f?.tint ?: "accent").also {
                    it.open = false
                    it.sender = x.device
                    it.transfer = x
                }
            }
        }
    }

    /** Everything it asked for is in the list. */
    fun went(slip: Slip, items: List<Item>) {
        slip.open = false
        val more = items.map { it.id }.filter { it !in slip.ids }
        if (more.isEmpty()) return
        slip.ids += more
        slip.touch()
        if (current == null) current = slip
    }

    fun here(slip: Slip, item: Item) {
        slip.already = true
        went(slip, listOf(item))
    }

    fun fail(slip: Slip, problem: Problem, onFix: ((Fix) -> Unit)? = null) {
        slip.open = false
        slip.problem = problem
        slip.onFix = onFix
        slip.touch()
        current = slip
    }

    /** Something else took over: a question in a sheet, a page. */
    fun drop(slip: Slip? = current) {
        slip?.open = false
        if (current === slip) current = null
    }

    private fun came(items: List<Item>) {
        val at = SystemClock.uptimeMillis()
        items.forEach { lit[it.id] = at }
        if (lit.size > 60) lit.keys.removeAll(lit.filterValues { at - it > 5000 }.keys)
        beat++
        val now = current
        // Several links come one after another: they are one slip.
        val slip = if (now != null && now.sender == null && now.problem == null && !now.already && (now.open || at - now.changedAt < 1500)) now
        else Slip(next++, null, "download", "accent").also {
            it.open = false
            current = it
        }
        slip.ids += items.map { it.id }.filter { it !in slip.ids }
        slip.touch()
    }

    private fun ended(item: Item) {
        val now = current
        when {
            now == null || (now.ids.isNotEmpty() || now.sender != null) && item.id !in now.ids && !now.open -> current = Slip(next++, null, item.icon, item.tint).also {
                it.open = false
                it.ids = listOf(item.id)
            }
            item.id in now.ids -> now.touch()
        }
    }

    /** "Show": the row of the download lights up in the list. */
    fun show(id: String) {
        lit[id] = SystemClock.uptimeMillis()
        wanted = id
    }

    /** When the row was lit, `null` = it isn't. */
    fun litAt(id: String): Long? = lit[id]?.takeIf { SystemClock.uptimeMillis() - it < 5000 }
}
