package app.prism.mobile.feature.settings

import android.os.Build
import android.text.format.DateFormat
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Chip
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.Page
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.ready
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.AfterQueue
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.Queue
import app.prism.mobile.core.ffi.Schedule
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import java.text.SimpleDateFormat
import java.time.LocalDate
import java.util.Calendar

internal const val QUEUE = "queue"
internal const val QUEUE_NEW = "queue.new"
internal const val RATE = "queue.rate"

/** What was changed in a queue and is still being saved; every change saves itself. */
@Stable
internal class QueueEdits private constructor(private val app: PrismApp) {
    private val drafts = mutableStateMapOf<String, Pair<Long, Queue>>()
    private val writes = Mutex()
    private var turns = 0L

    /** The queue with its unsaved changes; whether it runs is always the core's word. */
    fun of(q: Queue): Queue = drafts[q.id]?.second?.copy(running = q.running, builtin = q.builtin) ?: q

    fun change(id: String, how: (Queue) -> Queue) {
        val saved = app.store.queues.value.firstOrNull { it.id == id } ?: return
        val next = how(of(saved))
        val turn = ++turns
        drafts[id] = turn to next
        app.scope.launch {
            try {
                writes.withLock {
                    if (drafts[id]?.first == turn) {
                        withTimeout(15_000) { app.core.call { it.saveQueue(next) } }
                        withTimeoutOrNull(1000) { app.store.queues.first { l -> l.none { it.id == id } || l.any { it.id == id && same(it, next) } } }
                    }
                }
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e).copy(fix = Fix.RETRY)) { change(id, how) }
            } finally {
                if (drafts[id]?.first == turn) drafts.remove(id)
            }
        }
    }

    // The days are an array, which `==` compares by identity.
    private fun same(a: Queue, b: Queue) = key(a) == key(b)
    private fun key(q: Queue) = listOf(q.name, q.maxConcurrent, q.speedLimit, q.schedule.run { listOf(enabled, startTime, stopTime, days.toList(), onceDate, retryFailed, after) })

    companion object {
        private var one: QueueEdits? = null

        /** Only from the main thread. */
        fun of(app: PrismApp): QueueEdits = one ?: QueueEdits(app).also { one = it }
    }
}

@Composable
internal fun rememberQueue(id: String): Queue? {
    val app = LocalApp.current
    val all by app.store.queues.collectAsStateWithLifecycle()
    return all.firstOrNull { it.id == id }?.let { QueueEdits.of(app).of(it) }
}

// ----- words ------------------------------------------------------------------------------------

private val DAYS = listOf(tk("Mo"), tk("Tu"), tk("We"), tk("Th"), tk("Fr"), tk("Sa"), tk("Su"))
private val LONG_DAYS = listOf(tk("Monday"), tk("Tuesday"), tk("Wednesday"), tk("Thursday"), tk("Friday"), tk("Saturday"), tk("Sunday"))

internal enum class Repeat { Once, Daily, Days }

internal fun repeatOf(s: Schedule): Repeat = if (s.onceDate != null) Repeat.Once else if (s.days.size in 1..6) Repeat.Days else Repeat.Daily

/** The next day on which [start] is still to come: today, or tomorrow when it is over. */
internal fun nextDay(start: String?, now: LocalDateTime): String {
    val at = start?.let { runCatching { LocalTime.parse(it.take(5)) }.getOrNull() }
    val over = at != null && at <= now.toLocalTime().truncatedTo(ChronoUnit.MINUTES)
    return now.toLocalDate().plusDays(if (over) 1 else 0).toString()
}

/** The schedule after another way to repeat was picked; as on the PC, but never for a time that is over. */
internal fun Schedule.repeating(r: Repeat, now: LocalDateTime): Schedule = when (r) {
    Repeat.Once -> copy(onceDate = onceDate ?: nextDay(startTime, now), days = ByteArray(0))
    Repeat.Daily -> copy(onceDate = null, days = ByteArray(0))
    Repeat.Days -> copy(onceDate = null, days = if (days.size in 1..6) days else byteArrayOf(1, 2, 3, 4, 5))
}

/** Once, today, at a time that is over: tomorrow is what is meant. */
internal fun Schedule.upcoming(now: LocalDateTime): Schedule = if (onceDate == now.toLocalDate().toString()) copy(onceDate = nextDay(startTime, now)) else this

/** The last day can't be taken away: no day at all means every day. */
internal fun Schedule.toggled(day: Int): Schedule {
    val now = days.map { it.toInt() }
    val next = if (day in now) now - day else (now + day).sorted()
    return if (next.isEmpty()) this else copy(days = ByteArray(next.size) { next[it].toByte() })
}

internal fun today(): String = LocalDate.now().toString()

/** "01:00" as the phone writes the time; [hours24] is its switch. */
internal fun timeName(hm: String, hours24: Boolean): String {
    val (h, m) = hm.split(':').map { it.toInt() }
    val at = Calendar.getInstance().apply { set(Calendar.HOUR_OF_DAY, h); set(Calendar.MINUTE, m) }.time
    return SimpleDateFormat(if (hours24) "H:mm" else "h:mm a", I18n.locale).format(at)
}

internal fun dayName(date: String): String = runCatching {
    formatDate(LocalDate.parse(date).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()).let { if (date == today()) t("Today") else if (date == LocalDate.now().minusDays(1).toString()) t("Yesterday") else it }
}.getOrDefault(date)

internal fun scheduleSummary(s: Schedule, hours24: Boolean): String {
    val at = s.startTime?.let { timeName(it, hours24) } ?: "—"
    val once = s.onceDate
    val days = s.days.map { it.toInt() }
    return when {
        once != null -> t("{date} at {time}", "date" to dayName(once), "time" to at)
        days.isEmpty() || days.size == 7 -> t("Daily at {time}", "time" to at)
        days == listOf(1, 2, 3, 4, 5) -> t("Weekdays at {time}", "time" to at)
        days == listOf(6, 7) -> t("Weekends at {time}", "time" to at)
        else -> t("{days} at {time}", "days" to days.joinToString(" ") { t(DAYS[it - 1]) }, "time" to at)
    }
}

@Composable
internal fun hours24(): Boolean = DateFormat.is24HourFormat(LocalContext.current)

// ----- the list of queues -----------------------------------------------------------------------

/** The queues; from the scheduler side with when they start. */
@Composable
internal fun QueuesScreen(schedule: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val every by app.store.queues.collectAsStateWithLifecycle()
    val queues = every.filter { app.later.pending != "queue." + it.id }
    val items by app.store.items.collectAsStateWithLifecycle()
    val counts = remember(items) { items.all.filter { !it.trashed && it.queueId != null && it.status != Status.COMPLETED }.groupingBy { it.queueId }.eachCount() }
    val hours24 = hours24()
    Page(
        if (schedule) t("Scheduler") else t("Queues"), Modifier.testTag(if (schedule) "scheduler" else "queues"),
        actions = { IconButton("plus", t("New queue"), { nav.open(QUEUE_NEW) }, Modifier.testTag("queue.add"), filled = true, size = 44.dp) },
    ) {
        Text(
            if (schedule) t("A queue can start and stop by itself, for example at night.") else t("A queue downloads a few files at a time, with its own limits."),
            Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text3,
        )
        if (schedule) NextStart(queues)
        if (schedule && queues.any { it.schedule.enabled } && !startsByItself()) Card(Modifier.padding(horizontal = EDGE, vertical = 8.dp)) { BatteryRow() }
        if (queues.isEmpty()) NotReady() else Card(Modifier.padding(horizontal = EDGE, vertical = 8.dp)) {
            queues.forEachIndexed { i, saved ->
                val q = QueueEdits.of(app).of(saved)
                val state = if (q.running) t("Running") else if (q.schedule.enabled) scheduleSummary(q.schedule, hours24) else t("Manual start")
                if (i > 0) Divider(52.dp)
                ListRow(
                    displayName(q.name), Modifier.testTag("queue.${q.id}"), detail = state + " · " + t("{count} files", "count" to (counts[q.id] ?: 0)),
                    icon = if (q.schedule.enabled) "status-scheduled" else "queue", iconTint = if (q.running) Prism.colors.accent else androidx.compose.ui.graphics.Color.Unspecified,
                    trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
                ) { nav.open(QUEUE, "id" to q.id) }
            }
        }
    }
}

@Composable
private fun NextStart(queues: List<Queue>) {
    val app = LocalApp.current
    val next by produceState<Long?>(null, queues) { value = runCatching { app.core.call { it.nextScheduledStart() } }.getOrNull() }
    val at = next ?: return
    Text(t("Next run {time}", "time" to startName(at)), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.smallStrong, color = Prism.colors.accent)
}

/** From Android 12 on a hidden app may begin work only with unrestricted battery use; otherwise it can only remind. */
@Composable
private fun startsByItself(): Boolean {
    val context = LocalContext.current
    var free by remember { mutableStateOf(context.batteryFree()) }
    LifecycleResumeEffect(Unit) {
        free = context.batteryFree()
        onPauseOrDispose { }
    }
    return free || Build.VERSION.SDK_INT < 31
}

@Composable
private fun BatteryRow() {
    val context = LocalContext.current
    ListRow(
        t("Unrestricted battery use"), Modifier.testTag("queue.battery"), detail = t("With it a queue starts by itself. Without it a notification asks you to open Prism when it's time."),
        icon = "battery", detailLines = 6, trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
    ) { context.askForBattery() }
}

/** A start in the future: `formatDate` knows today, but not tomorrow. */
@Composable
private fun startName(at: Long): String {
    val day = java.time.Instant.ofEpochMilli(at).atZone(java.time.ZoneId.systemDefault())
    val time = timeName("%02d:%02d".format(java.util.Locale.ROOT, day.hour, day.minute), hours24())
    return when (day.toLocalDate()) {
        LocalDate.now() -> t("Today {time}", "time" to time)
        LocalDate.now().plusDays(1) -> t("Tomorrow {time}", "time" to time)
        else -> formatDate(at) + " " + time
    }
}

@Composable
internal fun NewQueueSheet() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    var name by rememberSaveable { mutableStateOf("") }
    // Made once: a second try after an error doesn't make a second queue.
    val id = rememberSaveable { "q-" + System.currentTimeMillis().toString(36) }
    fun save() {
        if (name.isBlank()) return
        doing.run {
            val fresh = Queue(
                id, name.trim(), 2u, 0uL, app.store.queues.value.size.toLong(), builtin = false, running = false,
                schedule = Schedule(false, "01:00", null, ByteArray(0), null, true, AfterQueue.NOTHING),
            )
            app.core.call { it.saveQueue(fresh) }
            withTimeoutOrNull(1000) { app.store.queues.first { l -> l.any { it.id == id } } }
            nav.replace(Route(QUEUE, "id" to id))
        }
    }
    SheetBody(t("New queue"), { nav.close(entry) }, footer = {
        doing.problem?.let { ErrorLine(it.plainAgain()) { save() } }
        PrismButton(t("Create queue"), { save() }, Modifier.fillMaxWidth().testTag("queue.create"), enabled = name.isNotBlank(), busy = doing.busy)
    }) {
        TextField(name, { name = it }, Modifier.padding(horizontal = 20.dp, vertical = 8.dp).ready().testTag("queue.name"), label = t("Queue name"), hint = t("Night downloads"), onAction = { save() })
    }
}

// ----- one queue --------------------------------------------------------------------------------

@Composable
internal fun QueueScreen(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val edits = QueueEdits.of(app)
    val queues by app.store.queues.collectAsStateWithLifecycle()
    val q = rememberQueue(id)
    // Deleted here or by an import of settings.
    LaunchedEffect(q == null, queues.isEmpty()) { if (q == null && queues.isNotEmpty()) nav.close(entry) }
    val items by app.store.items.collectAsStateWithLifecycle()
    val files = remember(items, id) { items.all.filter { it.queueId == id && !it.trashed && it.status != Status.COMPLETED }.sortedBy(Item::position) }
    val drop = {
        nav.close(entry)
        // Its downloads stay in the list and can be started one by one.
        app.later.run("queue.$id", t("Deleted: {name}", "name" to displayName(q?.name.orEmpty()))) { app.core.told { it.deleteQueue(id) } }
    }
    var renaming by rememberSaveable { mutableStateOf(false) }
    if (q == null) {
        Page(t("Queues")) { SkeletonRows(5) }
        return
    }
    if (renaming) Rename(q.name, { renaming = false }) { name -> edits.change(id) { it.copy(name = name) } }
    val list = rememberLazyListState()
    val order = rememberReorder(files, list, 1) { item, by -> app.scope.launchSafely(app) { app.core.call { it.moveInQueue(listOf(item.id), by.toLong()) } } }
    LazyColumn(Modifier.fillMaxSize().testTag("queue"), list, contentPadding = LocalSpace.current) {
        item(key = "head") {
            Column {
                PageHeader(displayName(q.name), actions = { QueueMenu(q, { renaming = true }, drop) })
                QueueBody(q, edits)
                GroupTitle(t("Files") + if (files.isEmpty()) "" else " · ${files.size}")
                if (files.isEmpty()) Text(
                    t("This queue is empty. Add downloads to it from their menu in the list: {command}.", "command" to t("Move to queue")),
                    Modifier.padding(horizontal = 20.dp, vertical = 6.dp), color = Prism.colors.text3,
                )
            }
        }
        itemsIndexed(order.shown, key = { _, it -> it.id }, contentType = { _, _ -> "file" }) { i, item -> QueueFile(item, i, order.shown.size, order, Modifier.animateItem()) { nav.open("item", "id" to item.id) } }
    }
}

@Composable
private fun QueueMenu(q: Queue, onRename: () -> Unit, onDelete: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    androidx.compose.foundation.layout.Box {
        IconButton("more", t("More"), { open = true }, filled = true, size = 44.dp)
        Menu(open, { open = false }) {
            MenuItem(t("Rename"), { open = false; onRename() }, "rename")
            if (!q.builtin) MenuItem(t("Delete queue"), { open = false; onDelete() }, "delete", danger = true)
        }
    }
}

@Composable
internal fun Rename(now: String, onDismiss: () -> Unit, title: String = t("Rename"), onName: (String) -> Unit) {
    var name by rememberSaveable { mutableStateOf(now) }
    ConfirmDialog(title, t("Save"), { name.trim().let { if (it.isNotEmpty() && it != now) onName(it) } }, onDismiss) {
        TextField(name, { name = it }, Modifier.ready().testTag("rename"), error = if (name.isBlank()) t("Give it a name.") else null, onAction = {
            if (name.isNotBlank()) {
                onDismiss()
                if (name.trim() != now) onName(name.trim())
            }
        })
    }
}

@Composable
private fun QueueBody(q: Queue, edits: QueueEdits) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val doing = rememberDoing()
    val s = q.schedule
    val hours24 = hours24()
    fun plan(how: (Schedule) -> Schedule) = edits.change(q.id) { it.copy(schedule = how(it.schedule)) }
    Row(Modifier.padding(horizontal = EDGE, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        PrismButton(
            if (q.running) t("Stop") else t("Run now"), { doing.run { app.core.call { if (q.running) it.stopQueue(q.id) else it.startQueue(q.id) } } },
            Modifier.testTag("queue.run"), kind = if (q.running) ButtonKind.Secondary else ButtonKind.Primary, icon = if (q.running) "stop-queue" else "start-queue", busy = doing.busy, small = true,
        )
        Text(if (q.running) t("Running") else if (s.enabled) scheduleSummary(s, hours24) else t("Manual start"), Modifier.weight(1f), style = Prism.type.small, color = Prism.colors.text2)
    }
    doing.problem?.let { ErrorLine(it.plainAgain(), Modifier.padding(horizontal = EDGE)) }
    Card(Modifier.padding(horizontal = EDGE, vertical = 8.dp)) {
        ListRow(t("Start by itself"), Modifier.testTag("queue.schedule"), detail = t("The device wakes Prism up at that time. It may be a few minutes late when it saves battery."), detailLines = 6, on = s.enabled, onToggle = { on -> plan { it.copy(enabled = on, startTime = it.startTime ?: "01:00") } })
        Shown(s.enabled && !startsByItself()) {
            Divider()
            BatteryRow()
        }
        Shown(s.enabled) {
            Divider()
            val repeat = repeatOf(s)
            Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                SegmentedControl(listOf(Repeat.Once to t("Once"), Repeat.Daily to t("Every day"), Repeat.Days to t("On days")), repeat, { r -> plan { it.repeating(r, LocalDateTime.now()) } })
                Shown(repeat == Repeat.Days) {
                    FlowRow(Modifier.padding(top = 10.dp), Arrangement.spacedBy(6.dp)) {
                        DAYS.forEachIndexed { i, d ->
                            val on = (i + 1).toByte() in s.days
                            val long = t(LONG_DAYS[i])
                            Chip(t(d), on, { plan { it.toggled(i + 1) } }, Modifier.semantics { contentDescription = long })
                        }
                    }
                }
            }
            Shown(repeat == Repeat.Once) {
                Divider()
                ValueRow(Modifier.testTag("queue.date"), t("Date"), null, dayName(s.onceDate.orEmpty())) { nav.open(DATE, "id" to q.id) }
            }
            Divider()
            ValueRow(Modifier.testTag("queue.start"), t("Start at"), null, s.startTime?.let { timeName(it, hours24) }, empty = "—") { nav.open(TIME, "id" to q.id) }
            Divider()
            ListRow(t("Stop at a time"), detail = t("Unfinished files pause and continue next time"), on = s.stopTime != null, onToggle = { on -> plan { it.copy(stopTime = if (on) "07:00" else null) } })
            Shown(s.stopTime != null) {
                Divider()
                ValueRow(Modifier.testTag("queue.stop"), t("Stop at"), null, s.stopTime?.let { timeName(it, hours24) }) { nav.open(TIME, "id" to q.id, "stop" to "1") }
            }
        }
    }
    Card(Modifier.padding(horizontal = EDGE, vertical = 8.dp)) {
        val most = 16
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 12.dp, top = 8.dp, bottom = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Text(t("Downloads at a time"), Modifier.weight(1f), style = Prism.type.bodyMedium)
            val n = q.maxConcurrent.toInt()
            Stepper("$n", t("Downloads at a time"), n > 1, n < most, { by -> edits.change(q.id) { it.copy(maxConcurrent = (it.maxConcurrent.toInt() + by).coerceIn(1, most).toUInt()) } }, null)
        }
        Divider()
        ValueRow(Modifier.testTag("queue.limit"), t("Speed limit"), t("for the whole queue"), rateName(q.speedLimit.toLong())) { nav.open(RATE, "id" to q.id) }
        Divider()
        ListRow(t("Retry failed downloads"), on = s.retryFailed, onToggle = { on -> plan { it.copy(retryFailed = on) } })
        Divider()
        ListRow(t("Play a sound when the queue is finished"), on = s.after == AfterQueue.SOUND, onToggle = { on -> plan { it.copy(after = if (on) AfterQueue.SOUND else AfterQueue.NOTHING) } })
    }
}

/** The speed limit of a queue, with a few to tap. */
@Composable
internal fun QueueRateSheet(id: String) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val edits = QueueEdits.of(LocalApp.current)
    val q = rememberQueue(id)
    SheetBody(t("Speed limit"), { nav.close(entry) }) {
        if (q == null) SkeletonRows(3) else RateField(q.speedLimit.toLong()) { v ->
            edits.change(id) { it.copy(speedLimit = v.toULong()) }
            nav.close(entry)
        }
    }
}

@Composable
private fun RateField(now: Long, onRate: (Long) -> Unit) {
    var text by rememberSaveable { mutableStateOf(if (now > 0) formatSpeed(now) else "") }
    var refused by remember { mutableStateOf<String?>(null) }
    fun save() = try {
        onRate(rateOf(text))
    } catch (e: Refused) {
        refused = e.why
    }
    TextField(text, { text = it; refused = null }, Modifier.padding(horizontal = 20.dp, vertical = 4.dp).testTag("edit.field"), hint = t("No limit"), help = t("e.g. 500k, 2M, 1.5 MB/s. Empty = unlimited."), error = refused, onAction = { save() })
    FlowRow(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) {
        for (v in QUICK_RATES) {
            val value = if (v > 0) formatSpeed(v) else ""
            Chip(rateName(v), text == value, { text = value; refused = null })
        }
    }
    PrismButton(t("Save"), { save() }, Modifier.fillMaxWidth().padding(horizontal = 20.dp).testTag("edit.save"))
}

internal val QUICK_RATES = listOf(0L, 512L shl 10, 1L shl 20, 2L shl 20, 5L shl 20, 10L shl 20)
