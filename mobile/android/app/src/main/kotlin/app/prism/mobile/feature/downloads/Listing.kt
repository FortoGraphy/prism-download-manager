package app.prism.mobile.feature.downloads

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.Items
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.MobileData
import app.prism.mobile.core.ffi.NetworkSettings
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.unread
import app.prism.mobile.format.title
import app.prism.mobile.i18n.tk
import java.text.Collator
import java.util.Locale

/** What the list shows. Only the ones that have something are offered. */
enum class Shelf(val label: String, val icon: String) {
    All(tk("All"), "all"),
    Unfinished(tk("Unfinished"), "unfinished"),
    Downloading(tk("Downloading"), "status-downloading"),
    /** What stands for now: one part goes on by itself, the other one the user has stopped. */
    Waiting(tk("Waiting and paused"), "status-waiting"),
    Completed(tk("Completed"), "status-completed"),
    Failed(tk("Failed"), "status-error"),
    Missing(tk("Missing"), "warning"),
    Trash(tk("Trash"), "trash"),
}

/** The orders of the list on the PC (`store.ts`). [ascending] is where each starts. */
enum class Sort(val label: String, val ascending: Boolean = false) {
    Added(tk("Added")),
    Name(tk("Name"), true),
    Size(tk("Size")),
    Status(tk("Status")),
    Progress(tk("Progress")),
    Speed(tk("Speed")),
    Left(tk("Time left"), true),
    Category(tk("Category")),
    Folder(tk("Folder"));

    /** Changes while downloads run, so the list is put in order again now and then. */
    val moving get() = this == Progress || this == Speed || this == Left
}

/** What the user chose to see. */
@Immutable
data class Wanted(
    val shelf: Shelf = Shelf.All,
    val category: String? = null,
    val queue: String? = null,
    val sort: Sort = Sort.Added,
    val ascending: Boolean = false,
    val search: String = "",
    /** One kind of files, by the colour the core gives it ("type-video"). */
    val kind: String? = null,
) {
    /** The same order again turns it round, as a click on a column's title does on the PC. */
    fun sorted(by: Sort) = if (by == sort) copy(ascending = !ascending) else copy(sort = by, ascending = by.ascending)

    val narrowed get() = shelf != Shelf.All || category != null || queue != null || kind != null || search.isNotBlank()

    /** What the button of the filter stands for; the other filters are in sight. */
    val filtered get() = category != null || queue != null || kind != null || shelf in HIDDEN

    /** All of it again, in the same order. */
    fun whole() = Wanted(sort = sort, ascending = ascending)
}

/** The filters in sight: they don't overlap, and "All" is both of the next two. */
private val SHELVES = listOf(Shelf.All, Shelf.Unfinished, Shelf.Completed, Shelf.Trash)

/** Those of them that have something. "All 13, Completed 13" would be one thing twice, so then there is none. */
fun shelves(counts: Map<Shelf, Int>, on: Shelf): List<Shelf> {
    val there = SHELVES.filter { it == Shelf.All || (counts[it] ?: 0) > 0 || it == on }
    return if (on == Shelf.All && there.size == 2 && counts[there[1]] == counts[Shelf.All]) emptyList() else there
}

/** Filters that only the sheet of the filter has: they are parts of "Unfinished" and "Completed". */
val HIDDEN = listOf(Shelf.Downloading, Shelf.Waiting, Shelf.Failed, Shelf.Missing)

/** What all of the downloads show. */
@Immutable
data class Listing(
    /** Not finished, then finished; with another filter or order all of them are in [open]. */
    val open: List<Item> = emptyList(),
    val done: List<Item> = emptyList(),
    val counts: Map<Shelf, Int> = emptyMap(),
    /** The same of what answers the search. */
    val hits: Map<Shelf, Int> = counts,
    /** Ids of categories that something is in. */
    val categories: Set<String> = emptySet(),
    val queues: Set<String> = emptySet(),
    val kinds: Set<String> = emptySet(),
    /** All of the list without the trash. */
    val total: Int = 0,
    val wanted: Wanted = Wanted(),
) {
    val rows: List<Item> by lazy(LazyThreadSafetyMode.NONE) { open + done }

    /** Nothing that was asked for is here. */
    val nothing: Boolean get() = open.isEmpty() && done.isEmpty()
}

/** The home screen: what happens now, what waits for the user, and what came last. */
@Immutable
data class Now(
    /** The four running downloads begun last: the beams, the newest on top. */
    val running: List<Item> = emptyList(),
    /** Those that run beyond them. */
    val more: List<Item> = emptyList(),
    /** Can't go on without the user: an error, Wi-Fi only. */
    val need: List<Item> = emptyList(),
    /** Goes on by itself, or was paused. */
    val waiting: List<Item> = emptyList(),
    /** The last finished ones. */
    val recent: List<Item> = emptyList(),
    /** All of the list without the trash, and what is in the trash. */
    val total: Int = 0,
    val trashed: Int = 0,
    /** What "Pause all" and "Resume all" would do something with. */
    val goes: Int = 0,
    val stands: Int = 0,
) {
    val rows: List<Item> by lazy(LazyThreadSafetyMode.NONE) { more + need + waiting + recent }

    /** The heading of [waiting]. What is paused doesn't wait: nothing happens until the user says so. */
    val standing: String get() = if (waiting.none(Item::stands)) tk("Waiting") else if (waiting.all(Item::stands)) tk("Paused") else Shelf.Waiting.label
}

private const val BEAMS = 4
private const val RECENT = 5

fun Item.runs() = status.isActive() && hold == null

/** It was paused, or added without beginning: only the user moves it. */
private fun Item.stands() = status == Status.PAUSED || status == Status.IDLE

private fun Item.on(shelf: Shelf, missing: Set<String>) = when (shelf) {
    Shelf.All -> !trashed
    Shelf.Trash -> trashed
    Shelf.Unfinished -> !trashed && status != Status.COMPLETED
    Shelf.Downloading -> !trashed && runs()
    Shelf.Waiting -> !trashed && status != Status.COMPLETED && status != Status.FAILED && !runs()
    Shelf.Completed -> !trashed && status == Status.COMPLETED
    Shelf.Failed -> !trashed && status == Status.FAILED
    Shelf.Missing -> !trashed && status == Status.COMPLETED && id in missing
}

/** The words of a search are looked for in the name, the title, the site, the address and the note. */
internal fun Item.answers(search: String, locale: Locale): Boolean {
    val words = search.trim().lowercase(locale).split(' ').filter { it.isNotEmpty() }
    if (words.isEmpty()) return true
    val text = listOfNotNull(fileName, media?.title, media?.site, host, url, description).joinToString("\n").lowercase(locale)
    return words.all { it in text }
}

/** The user has to do something about it; the rest goes on by itself, also what the user told to wait for Wi-Fi. */
val Item.needs: Boolean get() = !trashed && (status == Status.FAILED || status != Status.COMPLETED && hold == Hold.WIFI && !wifiOnly)

/**
 * @param leaving Beams that have just reached their end: they stay a moment longer, so the eye
 * sees them finish before the row moves down.
 * @param onlyWifi Settings keep everything to Wi-Fi: that is an answer too, nobody is asked again.
 */
fun now(all: List<Item>, leaving: Set<String> = emptySet(), onlyWifi: Boolean = false): Now {
    val asks = { i: Item -> i.needs && (i.status == Status.FAILED || !onlyWifi) }
    val newest = compareByDescending<Item> { it.addedAt }.thenByDescending { it.position }.thenByDescending { it.id }
    val here = all.filter { !it.trashed }
    val runs = here.filter { it.runs() || it.id in leaving && it.status == Status.COMPLETED }.sortedWith(newest)
    val beams = runs.take(BEAMS)
    val lit = beams.mapTo(HashSet()) { it.id }
    val system = here.filter { it.status != Status.COMPLETED && it.hold == Hold.SYSTEM }.sortedWith(newest)
    val rest = here.filter { it.status != Status.COMPLETED && !it.runs() && !asks(it) && it.hold != Hold.SYSTEM }
    // What goes on by itself in the order it will; what was paused after it.
    val (paused, queued) = rest.partition(Item::stands)
    val recent = here.filter { it.status == Status.COMPLETED && it.id !in lit }.sortedWith(compareByDescending<Item> { it.finishedAt ?: it.addedAt }.thenByDescending { it.id }).take(RECENT)
    return Now(
        beams, runs.drop(BEAMS).filter { it.status != Status.COMPLETED } + system, here.filter(asks).sortedWith(newest),
        queued.sortedWith(compareBy<Item> { it.position }.thenBy { it.addedAt }.thenBy { it.id }) + paused.sortedWith(newest), recent,
        here.size, all.size - here.size,
        goes = here.count { it.status != Status.COMPLETED && it.status != Status.FAILED && it.status != Status.PAUSED && it.status != Status.IDLE },
        stands = paused.size,
    )
}

fun listing(all: List<Item>, wanted: Wanted, missing: Set<String>, progress: (String) -> Progress?, locale: Locale): Listing {
    val counts = HashMap<Shelf, Int>()
    val searching = wanted.search.isNotBlank()
    val hits = if (searching) HashMap<Shelf, Int>() else counts
    val categories = HashSet<String>()
    val queues = HashSet<String>()
    val kinds = HashSet<String>()
    for (i in all) {
        for (s in Shelf.entries) if (i.on(s, missing)) counts[s] = (counts[s] ?: 0) + 1
        if (searching && i.answers(wanted.search, locale)) for (s in Shelf.entries) if (i.on(s, missing)) hits[s] = (hits[s] ?: 0) + 1
        if (i.trashed) continue
        categories += i.category
        kinds += i.tint
        i.queueId?.let { queues += it }
    }
    // What was chosen may be gone meanwhile (the last failed one was removed).
    val shelf = wanted.shelf.takeIf { (counts[it] ?: 0) > 0 } ?: Shelf.All
    val category = wanted.category?.takeIf { it in categories || shelf == Shelf.Trash }
    val queue = wanted.queue?.takeIf { it in queues }
    val kind = wanted.kind?.takeIf { it in kinds || shelf == Shelf.Trash }
    // Taken once: the numbers change while the list is being sorted, and sorting ends the app over an order that doesn't hold.
    val now = if (wanted.sort.moving) all.associate { it.id to progress(it.id) } else emptyMap()
    val order = if (queue != null && wanted.sort == Sort.Added) compareBy<Item>({ it.position }, { it.id }) else order(wanted, now::get, locale)
    val asked = { i: Item -> i.on(shelf, missing) && (category == null || i.category == category) && (kind == null || i.tint == kind) && (queue == null || i.queueId == queue) && (!searching || i.answers(wanted.search, locale)) }
    val rows = all.filter(asked).sortedWith(order)
    // As they came: what isn't finished first. Whoever asks for another order gets one over all of them.
    val (done, open) = if (shelf == Shelf.All && wanted.sort == Sort.Added) rows.partition { it.status == Status.COMPLETED } else emptyList<Item>() to rows
    return Listing(open, done, counts, hits, categories, queues, kinds, counts[Shelf.All] ?: 0, wanted.copy(shelf = shelf, category = category, queue = queue, kind = kind))
}

private fun order(w: Wanted, progress: (String) -> Progress?, locale: Locale): Comparator<Item> {
    fun turned(by: Comparator<Item>) = if (w.ascending) by else by.reversed()
    val way: Comparator<Item> = when (w.sort) {
        // Added together they have the same time; their places say which came first.
        Sort.Added -> turned(compareBy({ it.addedAt }, { it.position }))
        Sort.Name -> turned(names(locale) { it.title })
        Sort.Size -> known(w.ascending) { it.size?.toLong() ?: it.downloaded.toLong().takeIf { n -> n > 0 && it.status == Status.COMPLETED } }
        Sort.Status -> turned(compareBy { it.status.ordinal })
        Sort.Progress -> known(w.ascending) { share(it, progress(it.id)) }
        Sort.Speed -> known(w.ascending) { progress(it.id)?.speed?.toLong()?.takeIf { n -> n > 0 } }
        Sort.Left -> known(w.ascending) { progress(it.id)?.etaSecs?.toLong() }
        Sort.Category -> turned(compareBy { it.category })
        Sort.Folder -> turned(names(locale) { it.saveDir })
    }
    // The same place for the same downloads, whatever order they came in.
    return way.thenByDescending { it.addedAt }.thenByDescending { it.position }.thenBy { it.id }
}

/** By a number that not all of them have; those without it are at the end, whichever way it goes. */
private fun <T : Comparable<T>> known(ascending: Boolean, of: (Item) -> T?): Comparator<Item> = Comparator { a, b ->
    val x = of(a)
    val y = of(b)
    if (x == null || y == null) (x == null).compareTo(y == null) else if (ascending) x.compareTo(y) else y.compareTo(x)
}

/** As people order names: "č" after "c", "file 2" and "File 10" without regard to case. */
private fun names(locale: Locale, of: (Item) -> String): Comparator<Item> {
    val collator = Collator.getInstance(locale).apply { strength = Collator.SECONDARY }
    val keys = HashMap<String, java.text.CollationKey>()
    return Comparator { a, b -> keys.getOrPut(a.id) { collator.getCollationKey(of(a)) }.compareTo(keys.getOrPut(b.id) { collator.getCollationKey(of(b)) }) }
}

private fun share(i: Item, p: Progress?): Double? {
    if (i.status == Status.COMPLETED) return 1.0
    val size = (p?.size ?: i.size)?.toDouble() ?: return p?.fraction
    return if (size <= 0) 0.0 else (p?.downloaded ?: i.downloaded).toDouble() / size
}

/** The ids between two rows, both included, in the order of the screen. */
fun between(ids: List<String>, from: String, to: String): List<String> {
    val a = ids.indexOf(from)
    val b = ids.indexOf(to)
    if (a < 0 || b < 0) return emptyList()
    return ids.subList(minOf(a, b), maxOf(a, b) + 1)
}

/** The list for the screen; `null` until the core has read it: an empty one would say that nothing is here. */
internal fun <T> listed(items: Items, make: (List<Item>) -> T): T? = if (items === Items.NONE) null else make(items.all)

/** Nothing uses mobile data, whatever is said about one download: only Settings change that. */
val NetworkSettings.closed: Boolean get() = policy == MobileData.WIFI_ONLY

/** "Only on Wi-Fi" is on: by its own switch, or because Settings say it. */
val Item.onWifi: Boolean get() = wifiOnly || wifiBySettings

/** The one thing the button of a row does. */
enum class Tap { Pause, Resume, Retry, Open, Again, Restore, Delete }

fun Item.tap(missing: Boolean): Tap = when {
    trashed -> Tap.Restore
    status == Status.COMPLETED -> if (missing) Tap.Again else Tap.Open
    status == Status.FAILED -> Tap.Retry
    status == Status.PAUSED || status == Status.IDLE -> Tap.Resume
    // Nothing goes on yet that could be paused.
    unread -> Tap.Delete
    else -> Tap.Pause
}

val Item.isTorrent get() = kind == ItemKind.TORRENT
