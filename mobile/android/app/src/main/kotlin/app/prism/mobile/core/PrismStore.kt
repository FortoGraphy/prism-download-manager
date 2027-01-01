package app.prism.mobile.core

import android.util.Log
import androidx.compose.runtime.Immutable
import app.prism.mobile.core.ffi.Activity
import app.prism.mobile.core.ffi.Announcement
import app.prism.mobile.core.ffi.AppSettings
import app.prism.mobile.core.ffi.Category
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Listener
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.MobileDataQuestion
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Queue
import app.prism.mobile.core.ffi.Seed
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Snapshot
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.i18n.t
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** Where the core is: screens show a skeleton while [Starting] and the error when it [Failed]. */
@Immutable
sealed interface Phase {
    data object Starting : Phase
    data object Ready : Phase
    data class Failed(val problem: Problem) : Phase
}

/** The downloads, in the order they were added. Equal lists hold the very same row objects. */
@Immutable
class Items internal constructor(private val byId: Map<String, Item>) {
    val all: List<Item> = ArrayList(byId.values)
    val size get() = all.size
    operator fun get(id: String): Item? = byId[id]

    companion object {
        val NONE = Items(emptyMap())
    }
}

/**
 * The app's one state, fed by the core's events. Screens read the flows and never keep copies.
 *
 * Events come on the core's threads and are only put in a queue here; one coroutine ([run])
 * applies them. Changes of the lists show at once (what waits in the queue together), progress at
 * most twice a second. An item that didn't change stays the same object, so rows of a long
 * list aren't drawn again for a change elsewhere.
 */
class PrismStore(private val now: () -> Long = System::currentTimeMillis) : Listener {
    private sealed interface Msg {
        class Core(val event: Event) : Msg
        data object Tick : Msg
        class Answered(val ids: Collection<String>) : Msg
        class Jobs(val left: Set<String>) : Msg
        class Hide(val by: String, val which: ((Item) -> Boolean)?) : Msg
    }

    private val queue = Channel<Msg>(Channel.UNLIMITED)

    private val _phase = MutableStateFlow<Phase>(Phase.Starting)
    val phase: StateFlow<Phase> = _phase.asStateFlow()

    private val _items = MutableStateFlow(Items.NONE)
    val items: StateFlow<Items> = _items.asStateFlow()

    private val _trying = MutableStateFlow(0)

    /** How many of the running downloads only wait to try again. */
    val trying: StateFlow<Int> = _trying.asStateFlow()

    private val _activity = MutableStateFlow(IDLE)
    val activity: StateFlow<Activity> = _activity.asStateFlow()

    private val _queues = MutableStateFlow<List<Queue>>(emptyList())
    val queues: StateFlow<List<Queue>> = _queues.asStateFlow()

    private val _categories = MutableStateFlow<List<Category>>(emptyList())
    val categories: StateFlow<List<Category>> = _categories.asStateFlow()

    /** `null` until the core is ready. For looks, `LocalLook` has the last known ones at once. */
    private val _settings = MutableStateFlow<AppSettings?>(null)
    val settings: StateFlow<AppSettings?> = _settings.asStateFlow()

    private val _seeding = MutableStateFlow<Map<String, Seed>>(emptyMap())
    val seeding: StateFlow<Map<String, Seed>> = _seeding.asStateFlow()

    private val _mediaJobs = MutableStateFlow<List<MediaJob>>(emptyList())
    val mediaJobs: StateFlow<List<MediaJob>> = _mediaJobs.asStateFlow()

    /**
     * Big files waiting for a yes to mobile data. Goes away with [answered], and by itself when
     * they wait no more, e.g. because Wi-Fi is back.
     */
    private val _question = MutableStateFlow<MobileDataQuestion?>(null)
    val mobileDataQuestion: StateFlow<MobileDataQuestion?> = _question.asStateFlow()

    /** Shared links that aren't settled yet (still read, waiting for an answer, failed), oldest first. */
    private val _shares = MutableStateFlow<List<ShareUpdate>>(emptyList())
    val shares: StateFlow<List<ShareUpdate>> = _shares.asStateFlow()

    private val _announcement = MutableStateFlow<Announcement?>(null)
    val announcement: StateFlow<Announcement?> = _announcement.asStateFlow()

    private val _events = MutableSharedFlow<Event>(extraBufferCapacity = 256, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    /**
     * Things that happen once: `Completed`, `Failed`, `Share`, `OpenFile`, `PlaySound`,
     * `QueueFinished`, `CaptureUpdated`, `ZipProgress`, `Grab`, `Send`. The state above already
     * has the change when the event comes here.
     */
    val events: SharedFlow<Event> = _events.asSharedFlow()

    private val progress = ConcurrentHashMap<String, MutableStateFlow<Progress?>>()

    /** The running numbers of one download. Collect it in the row, not in the list. */
    fun progress(id: String): StateFlow<Progress?> = progress.getOrPut(id) { MutableStateFlow(null) }

    override fun onEvent(event: Event) {
        queue.trySend(Msg.Core(event))
    }

    /** Takes the answered downloads out of [mobileDataQuestion] at once. */
    fun answered(ids: Collection<String>) {
        if (_question.value?.ids?.all { it in ids } == true) _question.value = null
        queue.trySend(Msg.Answered(ids))
    }

    /** Finished conversions were put away; [left] is what the core still has. No event tells about it. */
    fun mediaLeft(left: List<MediaJob>) {
        queue.trySend(Msg.Jobs(left.mapTo(HashSet()) { it.id }))
    }

    fun announcementSeen() {
        _announcement.value = null
    }

    internal fun failed(problem: Problem) {
        _phase.value = Phase.Failed(problem)
    }

    internal fun starting() {
        _phase.value = Phase.Starting
    }

    // ----- applying events, all in one coroutine ------------------------------------------------

    private var byId = LinkedHashMap<String, Item>()

    /** What waits, by the last `HoldsChanged`: the only right source (see [put]). */
    private var held = emptyMap<String, Hold>()
    private var listChanged = false
    private val fresh = HashMap<String, Progress>()
    private var later: Activity? = null
    private var flushedAt = 0L

    /** Every how many ms numbers come: more seldom while nobody sees them. */
    @Volatile
    private var gap = PROGRESS_EVERY

    /** The numbers of what runs were just renewed. */
    val beat: StateFlow<Long> get() = _beat
    private val _beat = MutableStateFlow(0L)

    fun pace(every: Long) {
        val sooner = every < gap
        gap = every
        if (sooner) queue.trySend(Msg.Tick)
    }
    private var ticking = false
    private val once = ArrayList<Event>()
    private val asking = LinkedHashSet<String>()

    /** The core's last question as it came. */
    private var asked: MobileDataQuestion? = null

    /** Runs for the life of the app. [snapshot] reads everything from the core. */
    internal suspend fun run(snapshot: suspend () -> Snapshot): Unit = coroutineScope {
        reset(snapshot())
        question()
        _phase.value = Phase.Ready
        for (first in queue) {
            try {
                take(first, snapshot)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // One broken event must not stop all the later ones: read everything anew.
                Log.e("Prism", "an event could not be used", e)
                launch {
                    delay(RELOAD_AFTER)
                    queue.trySend(Msg.Core(Event.Reload))
                }
            }
        }
    }

    /** One message with all that wait behind it, then what they changed goes to the screens. */
    private suspend fun CoroutineScope.take(first: Msg, snapshot: suspend () -> Snapshot) {
        var reload = false
        var msg: Msg? = first
        while (msg != null) {
            when (msg) {
                is Msg.Tick -> ticking = false
                is Msg.Answered -> asking -= msg.ids.toSet()
                // Not the list itself: an event that waits here can know more about one that runs.
                is Msg.Jobs -> _mediaJobs.value = _mediaJobs.value.filter { it.id in msg.left || !it.state.isOver() }
                is Msg.Hide -> {
                    if (hidden[msg.by] != null || msg.which != null) listChanged = true
                    if (msg.which == null) hidden -= msg.by else hidden[msg.by] = msg.which
                }
                is Msg.Core -> if (msg.event is Event.Reload) reload = true else apply(msg.event)
            }
            msg = queue.tryReceive().getOrNull()
        }
        if (reload) reset(snapshot())
        if (listChanged) publishItems()
        question()
        if (fresh.isNotEmpty() || later != null) {
            val wait = flushedAt + gap - now()
            // Below zero or more than it can be: the clock was set.
            if (wait !in 1..gap) {
                flush()
            } else if (!ticking) {
                ticking = true
                launch {
                    delay(wait)
                    queue.trySend(Msg.Tick)
                }
            }
        }
        if (once.isNotEmpty()) {
            val happened = once.toList()
            once.clear()
            happened.forEach { _events.tryEmit(it) }
        }
    }

    private fun reset(s: Snapshot) {
        val old = byId
        byId = LinkedHashMap(s.items.size * 2)
        for (i in s.items) byId[i.id] = old[i.id]?.takeIf { it == i } ?: i
        held = buildMap { for (i in s.items) if (!i.unread) i.hold?.let { put(i.id, it) } }
        listChanged = false
        publishItems()
        _categories.value = s.categories
        _queues.value = s.queues
        _settings.value = s.settings
        _seeding.value = s.seeding.associateBy { it.id }
        _mediaJobs.value = s.mediaJobs
        _activity.value = s.activity
        _shares.value = s.shares
        asking.clear()
        s.mobileDataQuestion?.let { asking += it.ids }
        asked = s.mobileDataQuestion
        later = null
        val running = s.progress.associateBy { it.id }
        for ((id, flow) in progress) flow.value = running[id]
        for ((id, p) in running) progress(id).let { (it as MutableStateFlow).value = p }
        fresh.clear()
        count()
    }

    /** The core's question is about all that wait; those that wait no more fall out here. */
    private fun question() {
        // The core asks only once, and sometimes before it tells about the new download: what
        // doesn't wait (yet) is only left out here, never forgotten.
        val open = asking.filter { byId[it]?.hold == Hold.WIFI }
        // The core counts only what is left to download; of a part of them it is known here only roughly.
        _question.value = if (open.isEmpty()) null else if (open.toSet() == asked?.ids?.toSet()) MobileDataQuestion(open, asked?.size) else {
            val sizes = open.map { byId[it]?.size }
            MobileDataQuestion(open, if (null in sizes) null else sizes.filterNotNull().fold(0uL) { a, b -> a + b })
        }
    }

    private fun publishItems() {
        listChanged = false
        val gone = hidden.values
        _items.value = Items(if (gone.isEmpty()) LinkedHashMap(byId) else byId.filterValues { i -> gone.none { it(i) } })
        count()
    }

    private val hidden = HashMap<String, (Item) -> Boolean>()

    /** Downloads that nobody sees for now: their file was just deleted and can still come back. */
    fun hide(by: String, which: ((Item) -> Boolean)?) {
        // The list belongs to one coroutine; two at once would lose each other's changes.
        queue.trySend(Msg.Hide(by, which))
    }

    /** That a download tries again comes with its progress; the item says it only later or never. */
    private fun count() {
        _trying.value = byId.values.count { it.status.isActive() && it.hold == null && !it.trashed && (progress[it.id]?.value?.status ?: it.status) == Status.RETRYING }
    }

    private fun flush() {
        flushedAt = now()
        for ((id, p) in fresh) (progress(id) as MutableStateFlow).value = p
        if (fresh.isNotEmpty()) count()
        fresh.clear()
        later?.let { _activity.value = it }
        later = null
        _beat.value++
    }

    private fun put(from: Item) {
        // An item can be read in the core just before the waiting ends and come just after: then
        // it would say "Waiting for Wi-Fi" while it runs. Also of an item that isn't here yet.
        val i = if (from.unread || from.hold == held[from.id]) from else from.copy(hold = held[from.id])
        if (byId[i.id] != i) {
            byId[i.id] = i
            listChanged = true
        }
        // The last numbers of a finished run must not stay beside the new state.
        if (!i.status.isActive()) {
            fresh.remove(i.id)
            progress[i.id]?.value = null
        }
    }

    private fun apply(e: Event) {
        when (e) {
            is Event.Reload -> Unit
            is Event.ItemsAdded -> e.items.forEach(::put)
            is Event.ItemsChanged -> e.items.forEach { if (it.id in byId) put(it) }
            is Event.ItemsRemoved -> for (id in e.ids) {
                if (byId.remove(id) != null) listChanged = true
                fresh.remove(id)
                progress.remove(id)?.value = null
            }
            is Event.Progress -> {
                for (p in e.items) if (byId[p.id]?.status?.isActive() == true) fresh[p.id] = p
                // The numbers of the summary come only here.
                e.activity?.let(::summary)
            }
            is Event.Activity -> summary(e.activity)
            is Event.HoldsChanged -> holds(e.holds)
            is Event.QueuesChanged -> _queues.value = e.queues
            is Event.CategoriesChanged -> _categories.value = e.categories
            is Event.SettingsChanged -> _settings.value = e.settings
            is Event.Seeding -> _seeding.value = e.list.associateBy { it.id }
            is Event.MediaJob -> {
                val at = _mediaJobs.value.indexOfFirst { it.id == e.job.id }
                _mediaJobs.value = if (at < 0) _mediaJobs.value + e.job else _mediaJobs.value.toMutableList().also { it[at] = e.job }
            }
            is Event.MobileDataQuestion -> {
                asking.clear()
                asking += e.ids
                asked = MobileDataQuestion(e.ids, e.size)
            }
            is Event.SharesChanged -> _shares.value = e.shares
            is Event.Announcement -> _announcement.value = e.announcement
            else -> once += e
        }
    }

    /** What runs shows at once, its speed and time together with the other numbers. */
    private fun summary(a: Activity) {
        val before = _activity.value
        if (a.copy(speed = before.speed, uploadSpeed = before.uploadSpeed, done = before.done, total = before.total, etaSecs = before.etaSecs) == before) {
            later = a
        } else {
            later = null
            _activity.value = a
        }
    }

    private fun holds(holds: Map<String, Hold>) {
        held = holds
        for (entry in byId) {
            if (entry.value.unread) continue
            val hold = holds[entry.key]
            if (entry.value.hold != hold) {
                entry.setValue(entry.value.copy(hold = hold))
                listChanged = true
            }
        }
    }

    companion object {
        /** Twice a second: every step draws the screen again, and nobody reads faster. */
        const val PROGRESS_EVERY = 500L

        /** For the notification, with the screen on and off. */
        const val UNSEEN_EVERY = 2000L
        const val ASLEEP_EVERY = 10_000L
        private const val RELOAD_AFTER = 1000L

        val IDLE = Activity(
            downloading = 0u, queued = 0u, waiting = 0u, seeding = 0u, speed = 0uL, uploadSpeed = 0uL,
            done = 0uL, total = null, etaSecs = null, single = null, needsBackground = false,
        )
    }
}

/**
 * Only the row of a shared link: the core has yet to read it, now or once there is a connection, and
 * has no download of this id. Such rows stand at the very end, and their [Item.hold] is their own.
 */
val Item.unread: Boolean get() = path.isEmpty() && position == Long.MAX_VALUE

/** How many downloads run without the [trying] ones, for which the core only keeps their place. */
fun Activity.moving(trying: Int): Int = (downloading.toInt() - trying).coerceAtLeast(0)

/**
 * What the icon, the head and the notification say about how many run; `null` = none. The number is
 * the same everywhere and has a row for each: also one that tries again is under way.
 */
fun Activity.underWay(trying: Int): String? = when {
    downloading == 0u -> null
    moving(trying) == 0 -> t("Retrying")
    else -> t("Downloading {count} files", "count" to downloading.toInt())
}

/** It worked, it didn't, or somebody stopped it: nothing more will come of it. */
fun MediaJobState.isOver() = this == MediaJobState.DONE || this == MediaJobState.FAILED || this == MediaJobState.CANCELLED

fun Status.isActive() = when (this) {
    Status.CONNECTING, Status.DOWNLOADING, Status.RETRYING, Status.PROCESSING -> true
    else -> false
}
