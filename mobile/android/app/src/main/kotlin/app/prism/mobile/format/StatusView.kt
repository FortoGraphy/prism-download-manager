package app.prism.mobile.format

import androidx.compose.runtime.Immutable
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.tr
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk

enum class Tone { Accent, Success, Warning, Danger, Info, Neutral }

/** How a state of a download is called and drawn (`app/src/lib/present.ts`). */
@Immutable
data class StatusView(val key: String, val icon: String, val tone: Tone) {
    val label get() = t(key)
}

private val VIEWS = mapOf(
    Status.IDLE to StatusView(tk("Stopped"), "status-paused", Tone.Neutral),
    Status.QUEUED to StatusView(tk("Queued"), "status-queued", Tone.Neutral),
    Status.CONNECTING to StatusView(tk("Connecting"), "status-waiting", Tone.Accent),
    Status.DOWNLOADING to StatusView(tk("Downloading"), "status-downloading", Tone.Accent),
    Status.RETRYING to StatusView(tk("Retrying"), "status-waiting", Tone.Warning),
    Status.PAUSED to StatusView(tk("Paused"), "status-paused", Tone.Warning),
    Status.PROCESSING to StatusView(tk("Processing"), "status-merging", Tone.Info),
    Status.COMPLETED to StatusView(tk("Completed"), "status-completed", Tone.Success),
    Status.FAILED to StatusView(tk("Failed"), "status-error", Tone.Danger),
)

private val HOLDS = mapOf(
    Hold.OFFLINE to StatusView(tk("Waiting for a connection"), "status-waiting", Tone.Warning),
    Hold.WIFI to StatusView(tk("Waiting for Wi-Fi"), "wifi", Tone.Warning),
    Hold.POWER to StatusView(tk("Waiting because of the battery"), "status-waiting", Tone.Warning),
    Hold.SYSTEM to StatusView(tk("The system is downloading it"), "status-downloading", Tone.Accent),
)

/** What holds a download back wins over its state. */
fun statusView(status: Status, hold: Hold? = null): StatusView = hold?.let(HOLDS::getValue) ?: VIEWS.getValue(status)

/**
 * The state of several running downloads in one word, `null` when their speed says it. A server is
 * asked, what came is put together, or the last of them has just ended.
 */
internal fun together(states: List<Status>, comes: Boolean): Status? = when {
    Status.DOWNLOADING in states -> null
    Status.PROCESSING in states -> Status.PROCESSING
    states.isNotEmpty() && states.all { it == Status.COMPLETED } -> Status.COMPLETED
    comes -> null
    else -> Status.CONNECTING
}

/** It runs, but nothing came yet: the site or the server is only being asked. */
fun Item.looks(p: Progress?) = status.isActive() && hold == null && downloaded == 0uL && (p?.downloaded ?: 0uL) == 0uL && status != Status.DOWNLOADING

/** What is said about such a download, in the slip, in the list and in its beam alike. */
fun looking(item: Item, p: Progress?): String = p?.detail?.tr()?.takeIf { it.isNotEmpty() } ?: when {
    item.kind == ItemKind.VIDEO -> t("Finding the video…")
    item.size == null && item.kind != ItemKind.TORRENT -> t("Finding out what it is…")
    else -> statusView(Status.CONNECTING).label
}

/** The numbers of a download, from the running progress when there is one. */
@Immutable
data class Numbers(val done: Long, val total: Long?, val speed: Long, val etaSecs: Long?, val fraction: Float?)

fun numbers(item: Item, p: Progress?): Numbers {
    val done = (p?.downloaded ?: item.downloaded).toLong()
    val finished = item.status == Status.COMPLETED
    // A part of a video has no size until it's cut; its share comes with the progress.
    val share = if (finished) null else p?.fraction
    val total = if (share != null) null else (p?.size ?: item.size)?.toLong()
    val fraction = when {
        finished -> 1f
        share != null -> share.toFloat().coerceIn(0f, 1f)
        else -> percent(done, total)?.let { (it / 100).toFloat() }
    }
    // The core leaves the last speed of the download standing there while the parts are being joined.
    val still = finishing(item, p)
    return Numbers(done, total, p?.speed?.toLong()?.takeIf { !still } ?: 0, p?.etaSecs?.toLong()?.takeIf { !still }, fraction)
}

/** All its bytes are here and it is being put together: "100 %" would stand there the whole time. */
fun finishing(item: Item, p: Progress?): Boolean = (p?.status?.takeIf { item.status.isActive() } ?: item.status) == Status.PROCESSING && p?.fraction == null

/** "12.4 of 27 MB", or the size alone when it's done. */
fun bytesLine(item: Item, n: Numbers): String = when {
    item.status == Status.COMPLETED -> formatBytes(n.total ?: n.done)
    n.total == null -> if (n.done > 0) formatBytes(n.done) else ""
    n.done <= 0 -> formatBytes(n.total)
    else -> t("{done} of {total}", "done" to formatBytes(n.done), "total" to formatBytes(n.total))
}

/**
 * The second line of a row: "45 % · 3.2 MB/s · 4 min", one line always. With [size] also how much
 * of it is here, where there is room; a download without a percent says it anyway. [queue] is the
 * name of the queue that will start it; it stands last, where a long one may be cut.
 */
fun progressLine(item: Item, p: Progress?, size: Boolean = false, queue: String? = null): String {
    val n = numbers(item, p)
    val status = p?.status ?: item.status
    val parts = ArrayList<String>(4)
    when {
        item.status == Status.COMPLETED -> {
            parts += formatBytes(n.total ?: n.done)
            item.finishedAt?.let { parts += formatDate(it).inside() }
        }
        item.status == Status.FAILED -> parts += item.error?.tr() ?: statusView(Status.FAILED).label
        item.hold != null -> {
            parts += statusView(status, item.hold).label
            bytesLine(item, n).takeIf { it.isNotEmpty() }?.let { parts += it }
        }
        status == Status.DOWNLOADING -> {
            n.fraction?.let { parts += formatPercent(it * 100.0) }
            if (size || n.fraction == null) bytesLine(item, n).takeIf { it.isNotEmpty() }?.let { parts += it }
            if (n.speed > 0) parts += formatSpeed(n.speed)
            if (n.speed > 0 && n.etaSecs != null) parts += formatEta(n.etaSecs)
        }
        item.looks(p) -> parts += looking(item, p)
        // The reason is the server's or the network's own English sentence; it belongs to details.
        status == Status.RETRYING -> {
            parts += statusView(status).label
            bytesLine(item, n).takeIf { it.isNotEmpty() }?.let { parts += it }
        }
        else -> {
            parts += p?.detail?.tr()?.takeIf { it.isNotEmpty() } ?: statusView(status).label
            bytesLine(item, n).takeIf { it.isNotEmpty() }?.let { parts += it }
            if (status == Status.IDLE && queue != null) parts += queue
        }
    }
    return parts.joinToString(" · ")
}

/** What a row shows as its name: a video by its title. */
val Item.title: String get() = shown(media?.title?.takeIf { it.isNotBlank() && kind != app.prism.mobile.core.ffi.ItemKind.RECEIVED } ?: fileName)

// Marks that turn the direction of a text: with them "gpj.exe" can look like "exe.jpg".
private val TURNS = Regex("[\\u200E\\u200F\\u202A-\\u202E\\u2066-\\u2069]")
private val BREAKS = Regex("[\\p{Cntrl}\\u2028\\u2029]+")

/** A name from the internet as it may be shown: on one line and in the order it really has. */
fun shown(name: String): String = name.replace(TURNS, "").replace(BREAKS, " ").trim()

/** The whole row as one sentence for a screen reader. */
fun spoken(item: Item, p: Progress?): String = "${item.title}, ${progressLine(item, p).replace(" · ", ", ")}"
