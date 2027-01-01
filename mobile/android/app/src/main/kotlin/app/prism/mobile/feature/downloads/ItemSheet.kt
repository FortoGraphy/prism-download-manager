package app.prism.mobile.feature.downloads

import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ActionTile
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.StatusLabel
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.fixable
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.ArchiveState
import app.prism.mobile.core.ffi.Details
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.Seed
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.TorrentFile
import app.prism.mobile.core.isActive
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.core.unread
import app.prism.mobile.feature.files.JobCross
import app.prism.mobile.feature.files.calmed
import app.prism.mobile.feature.files.deed
import app.prism.mobile.feature.files.fromDisk
import app.prism.mobile.feature.files.rememberFileDoer
import app.prism.mobile.feature.files.tryWords
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.StatusView
import app.prism.mobile.format.Tone
import app.prism.mobile.format.bytesLine
import app.prism.mobile.format.counted
import app.prism.mobile.format.finishing
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.formatEta
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.numbers
import app.prism.mobile.format.shown
import app.prism.mobile.format.statusView
import app.prism.mobile.format.title
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** One download: a sheet on a phone, the second column on a wide window. */
@Composable
fun ItemSheet(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val items by app.store.items.collectAsStateWithLifecycle()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val item = items[id]
    // Removed meanwhile (also from the notification or another window): there is nothing to show.
    // What was opened from the trash stays.
    var binned by rememberSaveable { mutableStateOf<Boolean?>(null) }
    val gone = item == null || item.trashed && binned == false
    LaunchedEffect(gone, item?.trashed, phase) { if (gone && phase !is Phase.Starting) nav.close(entry) else if (item != null) binned = item.trashed }
    SideEffect { Aside.id = id }
    // "Remove finished at once" waits with this one until it isn't looked at.
    DisposableEffect(id) {
        app.core.tell { it.showItem(id, true) }
        onDispose { app.core.tell { it.showItem(id, false) } }
    }
    // Beside the list it would only be replaced by the same (see DownloadsAside).
    val beside = remember(nav.twoPane) { nav.stack().any { it.id == entry.id } }
    val stays = beside && !LocalWindow.current.low
    if (item != null) ItemDetail(item, onClose = if (stays) null else ({ nav.close(entry) }))
}

/** The pages under the first one; only a torrent has them. */
private enum class Part(val label: String) { Files(tk("Files")), Peers(tk("Peers")) }

/** The graph, the connections and the peers: only the detail asks for them, twice a second. */
@Composable
private fun rememberDetails(item: Item, seeding: Boolean): Details? {
    val app = LocalApp.current
    val owner = LocalLifecycleOwner.current
    var details by remember(item.id) { mutableStateOf<Details?>(null) }
    LaunchedEffect(item.id, item.status, item.hold, seeding, owner) {
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            do {
                try {
                    details = app.core.call { it.details(item.id) }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    // It was removed just now; the sheet closes by itself.
                    android.util.Log.w("Prism", "no details", e)
                }
                delay(1000)
            } while (item.status.isActive() || seeding)
        }
    }
    return details
}

/**
 * What it is and how it goes, the one thing the user wants with it now, four more beside it and
 * the first facts. The rest is under "More details", and what a torrent is made of a step further.
 *
 * @param onClose `null` when it stands beside the list by itself and there is nothing to close.
 */
@Composable
fun ItemDetail(item: Item, onClose: (() -> Unit)?) {
    val app = LocalApp.current
    val seeds by app.store.seeding.collectAsStateWithLifecycle()
    val jobs by app.store.mediaJobs.collectAsStateWithLifecycle()
    val missing = homeModel().missing.collectAsStateWithLifecycle().value
    val details = rememberDetails(item, item.id in seeds)
    val gone = item.status == Status.COMPLETED && item.id in missing
    var part by rememberSaveable(item.id) { mutableStateOf<Part?>(null) }
    var whole by rememberSaveable(item.id) { mutableStateOf(false) }
    val now = part.takeIf { item.isTorrent && !item.trashed }
    val sheets = LocalNav.current.sheets.size
    // Asked again when the sheet that picks them has closed.
    val files by produceState<List<TorrentFile>?>(null, item.id, item.isTorrent, sheets) {
        if (item.isTorrent) value = try {
            app.core.call { it.torrentFiles(item.id) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            emptyList()
        }
    }
    if (now != null) {
        BackHandler { part = null }
        return SheetBody(t(now.label), onClose, Modifier.testTag("detail.${now.name.lowercase()}"), onBack = { part = null }) {
            when (now) {
                Part.Files -> TorrentFiles(item, files)
                Part.Peers -> Peers(item, details, seeds[item.id] ?: details?.seed)
            }
        }
    }
    val unfinished = item.status != Status.COMPLETED && !item.trashed
    SheetBody(t("Details"), onClose, Modifier.testTag("detail"), actions = { More(item, gone) }, head = { Head(item, gone) }) {
        if (unfinished) Going(item)
        if (!item.trashed) Trouble(item, gone)
        Buttons(item, gone, onClose)
        if (item.status == Status.COMPLETED && !item.trashed) Column(Modifier.animateContentSize(Prism.motion.move()).calmed()) {
            jobs.filter { item.path in it.inputs && it.state != MediaJobState.CANCELLED }.takeLast(3).forEach { key(it.id) { JobRow(it) } }
        }
        Facts(item, whole) {
            if (item.isTorrent && !item.trashed) {
                Divider(16.dp)
                Step(t("Files"), files?.count { it.picked }?.takeIf { it > 0 }?.toString(), "detail.files.open") { part = Part.Files }
                Divider(16.dp)
                Step(t("Peers"), (details?.peers?.size ?: 0).takeIf { it > 0 }?.toString(), "detail.peers.open") { part = Part.Peers }
            }
        }
        if (whole && unfinished) {
            if (item.runs()) details?.speedHistory?.takeIf { it.size > 3 }?.let { Card(Modifier.padding(horizontal = 20.dp, vertical = 6.dp), padding = 16.dp) { SpeedGraph(it) } }
            if (item.kind != ItemKind.RECEIVED) Connections(item, details)
        }
        val turn by animateFloatAsState(if (whole) 180f else 0f, Prism.motion.move(), label = "more")
        Row(
            Modifier.align(Alignment.CenterHorizontally).press(Radii.small) { whole = !whole }.heightIn(min = 48.dp).padding(horizontal = 14.dp).testTag("detail.whole"),
            Arrangement.spacedBy(6.dp), Alignment.CenterVertically,
        ) {
            Text(if (whole) t("Fewer details") else t("More details"), style = Prism.type.smallStrong, color = Prism.colors.accent, maxLines = 1)
            Icon("chevron-down", null, Modifier.graphicsLayer { rotationZ = turn }, size = 16.dp, tint = Prism.colors.accent)
        }
    }
}

/** A line that leads to a page of the sheet. */
@Composable
private fun Step(name: String, count: String?, tag: String, onClick: () -> Unit) {
    val c = Prism.colors
    Row(Modifier.fillMaxWidth().press(Radii.small, onClick = onClick).padding(start = 16.dp, end = 12.dp).heightIn(min = 48.dp).testTag(tag), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Text(name, Modifier.weight(1f), Prism.type.body, c.text2, maxLines = 1)
        if (count != null) Text(count, style = Prism.type.bodyStrong.copy(fontFeatureSettings = TABULAR), maxLines = 1)
        Icon("chevron-right", null, size = 18.dp, tint = c.text3)
    }
}

/** Everything else that can be done with it, as in its row. */
@Composable
private fun More(item: Item, missing: Boolean) {
    if (item.trashed) return
    var menu by remember { mutableStateOf(false) }
    Box {
        IconButton("more", t("More"), { menu = true }, Modifier.testTag("detail.more"), filled = true, size = 36.dp, iconSize = 18.dp)
        ActMenu(menu, listOf(item), if (missing) setOf(item.id) else emptySet(), { menu = false }, tiles(item, missing) + setOf(Act.Open, Act.Resume, if (item.hold == Hold.WIFI) Act.MobileData else Act.Pause))
    }
}

@Composable
private fun Head(item: Item, missing: Boolean) {
    val app = LocalApp.current
    val p by app.store.progress(item.id).collectAsStateWithLifecycle()
    val picture = item.media?.thumbnail
    Row(Modifier.fillMaxWidth().padding(vertical = 2.dp).semantics(mergeDescendants = true) { heading() }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Thumbnail(picture, item.icon, item.tint, width = if (picture == null) 52.dp else 88.dp, height = 52.dp, badge = if (picture == null) null else item.media?.duration?.let(::formatClock))
        Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
            Text(shown(item.title), style = Prism.type.bodyStrong, maxLines = 3)
            val status = p?.status?.takeIf { item.status.isActive() } ?: item.status
            val view = when {
                item.trashed -> StatusView(tk("In the trash"), "trash", Tone.Neutral)
                missing -> StatusView(tk("The file is missing"), "status-error", Tone.Danger)
                else -> statusView(status, item.hold)
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                StatusLabel(view, Modifier.weight(1f, fill = false))
                if (item.status == Status.COMPLETED && !missing || item.downloaded == 0uL && !item.runs()) item.size?.let { Text(" · " + formatBytes(it), style = Prism.type.small, color = Prism.colors.text2, maxLines = 1) }
            }
        }
    }
}

/** How far it is: the percent and the speed big, below them how much there is and how long it takes. */
@Composable
private fun Going(item: Item) {
    val app = LocalApp.current
    val c = Prism.colors
    val p = counted(app.store.progress(item.id).collectAsStateWithLifecycle().value)
    val n = numbers(item, p)
    val moving = item.runs()
    val percent = n.fraction?.takeIf { !finishing(item, p) }?.let { formatPercent(it * 100.0) }
    val bytes = bytesLine(item, n).takeIf { it.isNotEmpty() }
    // Of one that stands before its first byte the state and the size above say enough.
    if (!moving && item.downloaded == 0uL) return
    val big = Prism.type.h1.copy(fontFeatureSettings = TABULAR)
    Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
        Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.SpaceBetween) {
            Text(percent ?: bytes ?: t("Connecting"), Modifier.alignByBaseline(), big, maxLines = 1)
            if (moving && n.speed > 0) Text(formatSpeed(n.speed), Modifier.alignByBaseline(), big, maxLines = 1)
        }
        ProgressBeam(n.fraction, if (moving) c.ray(rayOf(item.id)) else c.text3, active = moving)
        val under = listOfNotNull(bytes.takeIf { percent != null }, p?.detail?.tr()?.takeIf { it.isNotEmpty() && moving && (n.speed <= 0 || item.media != null) }).joinToString(" · ")
        val left = n.etaSecs?.takeIf { moving && n.speed > 0 }?.let { t("{time} left", "time" to formatEta(it)) }
        if (under.isNotEmpty() || left != null) Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, Arrangement.spacedBy(10.dp)) {
            Text(under, Modifier.weight(1f), Prism.type.small.copy(fontFeatureSettings = TABULAR), c.text2, maxLines = 2)
            if (left != null) Text(left, style = Prism.type.small.copy(fontFeatureSettings = TABULAR), color = c.text2, maxLines = 1)
        }
    }
}

/** What is wrong and what helps. */
@Composable
private fun Trouble(item: Item, missing: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val pad = Modifier.padding(horizontal = 20.dp, vertical = 6.dp)
    val archive = item.archive
    when {
        item.status == Status.FAILED -> {
            // The main button below is what helps.
            ErrorLine(Problem(item.error ?: Problem.unknown, Fix.NONE, item.errorDetail), pad) {}
        }
        missing -> Text(t("The file isn't in its folder any more. It was moved, renamed or deleted outside Prism."), pad, color = Prism.colors.text2)
        archive != null -> {
            val (icon, words) = when (archive.state) {
                ArchiveState.EXTRACTING -> "compressed" to t("Extracting…")
                ArchiveState.EXTRACTED -> "check" to (archive.folder?.let { t("Extracted to {folder}", "folder" to shown(Folders.shown(it))) } ?: t("Extracted"))
                ArchiveState.NEEDS_PASSWORD -> "lock" to t("The archive needs a password.")
                ArchiveState.WAITING -> "status-waiting" to t("Waiting for the other parts of the archive")
                ArchiveState.FAILED -> "status-error" to (archive.problem?.tr() ?: t("The archive can't be extracted."))
            }
            val bad = archive.state == ArchiveState.FAILED
            ListRow(words, icon = icon, iconTint = if (bad) Prism.colors.danger else Color.Unspecified, titleLines = 4, trailing = {
                when (archive.state) {
                    ArchiveState.EXTRACTING -> Spinner(20.dp)
                    ArchiveState.NEEDS_PASSWORD -> PrismButton(t("Enter password…"), { nav.open("archive", "path" to item.path) }, Modifier.testTag("item.password"), ButtonKind.Secondary, small = true)
                    ArchiveState.EXTRACTED -> archive.folder?.takeIf { nav.has("folder") }?.let { f -> PrismButton(t("Open"), { nav.open("folder", "path" to f) }, kind = ButtonKind.Secondary, small = true) }
                    ArchiveState.FAILED -> PrismButton(t("Try again"), { nav.open("archive", "path" to item.path, "go" to "1") }, kind = ButtonKind.Secondary, small = true)
                    ArchiveState.WAITING -> Unit
                }
            })
        }
    }
}

/** Converting and making smaller of this file, as long as Prism runs. */
@Composable
private fun JobRow(j: MediaJob) {
    val doer = rememberFileDoer()
    val busy = j.state == MediaJobState.QUEUED || j.state == MediaJobState.PREPARING || j.state == MediaJobState.RUNNING
    val shrinking = j.op == "shrink"
    val failed = j.state == MediaJobState.FAILED
    ListRow(
        when {
            failed -> deed(j)
            busy -> if (shrinking) t("Making it smaller…") else if (j.op == "gif") t("Making a GIF") else t("Converting…")
            else -> if (shrinking) t("Made smaller") else t("Converted")
        },
        detail = when {
            busy -> listOfNotNull(tryWords(j), j.progress?.let { formatPercent((if (it > 1.0) it / 100 else it) * 100.0) }).joinToString(" · ")
            j.state == MediaJobState.DONE -> listOfNotNull(j.output?.substringAfterLast('/')?.let { shown(middleTruncate(it, 40)) }, j.after?.let { formatBytes(it) }).joinToString(" · ")
            else -> null
        },
        icon = if (shrinking) "shrink" else "convert",
        under = if (failed) ({ Text(j.problem?.tr() ?: t("This file can't be converted."), style = Prism.type.small, color = Prism.colors.danger) }) else null,
        trailing = {
            val out = j.output
            val name = shown(middleTruncate(j.name, 48))
            if (j.state == MediaJobState.DONE && out != null) PrismButton(t("Open"), { doer.open(fromDisk(File(out))) }, kind = ButtonKind.Secondary, small = true)
            JobCross(j, name, busy)
        },
    )
}

private class Fact(val name: String, val value: String, val code: Boolean = false)

/** Where it is from, where it is and since when; with [whole] everything that is known about it. */
@Composable
private fun Facts(item: Item, whole: Boolean, steps: @Composable () -> Unit) {
    val app = LocalApp.current
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val queues by app.store.queues.collectAsStateWithLifecycle()
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val doer = rememberDoer()
    // Settings can say it for everything; then this one can't say no.
    val always = settings?.mobile?.network?.closed == true
    val media = item.media
    val done = item.status == Status.COMPLETED
    val first = buildList {
        if (item.host.isNotEmpty()) add(Fact(if (item.kind == ItemKind.RECEIVED) t("From (sender)") else t("Site"), shown(item.host)))
        add(Fact(if (done) t("Saved in") else t("Folder"), shown(Folders.shown(item.saveDir).replace("/", " › "))))
        if (done) item.finishedAt?.let { add(Fact(t("Downloaded"), formatDate(it))) } else add(Fact(t("Added"), formatDate(item.addedAt)))
    }
    val rest = if (!whole) emptyList() else buildList {
        if (media?.title != null) add(Fact(t("File name"), shown(item.fileName)))
        item.size?.let { add(Fact(t("Size"), formatBytes(it))) }
        media?.quality?.let { add(Fact(t("Quality"), it)) }
        val from = media?.partStart
        val to = media?.partEnd
        if (from != null || to != null) add(Fact(t("Part"), formatClock(from ?: 0.0) + " – " + (to?.let { formatClock(it) } ?: t("the end"))))
        categories.firstOrNull { it.id == item.category }?.let { add(Fact(t("Category"), displayName(it.name))) }
        queues.firstOrNull { it.id == item.queueId }?.let { add(Fact(t("Queue"), displayName(it.name))) }
        if (item.speedLimit > 0uL && !done) add(Fact(t("Speed limit"), formatSpeed(item.speedLimit)))
        if (item.description.isNotEmpty()) add(Fact(t("Description"), item.description))
        if (done) add(Fact(t("Added"), formatDate(item.addedAt)))
        if (item.resumable == false && !done) add(Fact(t("Resuming"), t("The server can't continue it; after a pause it starts again.")))
        item.link?.let { add(Fact(t("Address"), shown(it), true)) }
        item.checksum?.takeIf { it.isNotEmpty() }?.let { add(Fact(t("Checksum"), it, true)) }
    }
    @Composable
    fun line(f: Fact) {
        val c = Prism.colors
        // A short value stands beside its name; a long one has a line of its own.
        if (!f.code && f.value.length <= 30) Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
            Text(f.name, style = Prism.type.body, color = c.text2)
            SelectionContainer(Modifier.weight(1f)) { Text(f.value, Modifier.fillMaxWidth(), style = Prism.type.body, maxLines = 2, align = TextAlign.End) }
        } else Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 11.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(2.dp)) {
            Text(f.name, style = Prism.type.small, color = c.text2)
            SelectionContainer { Text(f.value, style = if (f.code) Prism.type.mono else Prism.type.body, maxLines = if (f.code) 5 else 8) }
        }
    }
    Card(Modifier.padding(horizontal = 20.dp, vertical = 8.dp).animateContentSize(Prism.motion.move()).testTag("detail.facts")) {
        first.forEachIndexed { i, f ->
            if (i > 0) Divider(16.dp)
            line(f)
        }
        steps()
        rest.forEach {
            Divider(16.dp)
            line(it)
        }
        if (whole && !done && item.kind != ItemKind.RECEIVED && !item.trashed && !item.unread) {
            Divider(16.dp)
            ListRow(
                t("Wi-Fi only"), Modifier.testTag("item.wifi"),
                when {
                    always -> t("On for all downloads in Settings › Mobile data & battery.")
                    item.wifiBySettings && !item.wifiOnly -> t("On for all torrents in Settings › Mobile data & battery.")
                    else -> t("It waits when you are on mobile data.")
                },
                enabled = !always, on = always || item.onWifi, detailLines = 3, onToggle = { on -> doer.keepToWifi(listOf(item), on) },
            )
        }
    }
}

/** The parts of the file and who downloads them. */
@Composable
private fun Connections(item: Item, details: Details?) {
    val c = Prism.colors
    val runs = remember(details) { details?.let(::runs).orEmpty() }
    Card(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), padding = 16.dp) {
        Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
            if (runs.isNotEmpty()) {
                Text(t("File map"), Modifier.semantics { heading() }, Prism.type.bodyStrong)
                FileMap(runs, height = 26.dp)
                if (details != null && details.piecesTotal > 0u) Text(t("Pieces {done} / {total}", "done" to details.piecesDone, "total" to details.piecesTotal), style = Prism.type.small, color = c.text2)
            }
            val open = details?.segments.orEmpty().sortedBy { it.start }.withIndex().filter { it.value.state != "done" }
            if (open.isEmpty()) {
                if (!item.isTorrent || runs.isEmpty()) Text(t("No active connections."), color = c.text2)
            } else open.take(32).forEach { (i, s) ->
                val have = (s.pos - minOf(s.start, s.pos)).toLong()
                val whole = (s.end - minOf(s.start, s.end)).toLong()
                Column(Modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(5.dp)) {
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
                        Text(t("{done} of {total}", "done" to formatBytes(have), "total" to formatBytes(whole)), Modifier.weight(1f), Prism.type.small, maxLines = 1)
                        Text(if (s.speed > 0uL) formatSpeed(s.speed) else if (s.state == "active") t("Connecting") else t("Waiting"), style = Prism.type.small, color = c.text2, maxLines = 1)
                    }
                    ProgressBeam(if (whole > 0) (have.toDouble() / whole).toFloat() else null, c.spectrum[i % c.spectrum.size], height = 4.dp, active = s.speed > 0uL)
                }
            }
        }
    }
}

/** The files of a torrent; those without a mark aren't downloaded. */
@Composable
private fun TorrentFiles(item: Item, files: List<TorrentFile>?) {
    val nav = LocalNav.current
    val all = files ?: return SkeletonRows(3)
    if (all.isEmpty()) return EmptyState("files", t("The files aren't known yet."), detail = t("They come from the others who share the torrent."))
    Card(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) {
        if (item.status != Status.COMPLETED) {
            ListRow(t("Choose files…"), Modifier.testTag("item.files"), t("Selected {count} of {total}", "count" to all.count { it.picked }, "total" to all.size), "files", trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open("act", "do" to "files", "ids" to item.id) }
            Divider()
        }
        all.filter { it.picked }.take(100).forEachIndexed { i, f ->
            if (i > 0) Divider()
            ListRow(shown(f.path.substringAfterLast('/')), detail = formatBytes(f.size), leading = { Icon(f.icon, null, tint = Prism.colors.tint(f.tint)) })
        }
    }
}

/** Who a torrent comes from and who it goes to. */
@Composable
private fun Peers(item: Item, details: Details?, seed: Seed?) {
    val app = LocalApp.current
    val c = Prism.colors
    if (item.status == Status.COMPLETED) Card(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) {
        ListRow(
            if (seed == null) t("Not seeding") else if (seed.held == null) t("Seeding") else t("Seeding is waiting"),
            detail = if (seed == null) t("Others can't download it from you now.")
            else listOfNotNull(t("Uploaded {size}", "size" to formatBytes(seed.uploaded)), t("ratio {ratio}", "ratio" to "%.2f".format(I18n.locale, seed.ratio)), if (seed.speed > 0uL) formatSpeed(seed.speed) else null).joinToString(" · "),
            icon = "upload", iconTint = if (seed == null) Color.Unspecified else c.success,
        )
        PrismButton(if (seed == null) t("Start seeding") else t("Stop seeding"), { app.actions.run { if (seed == null) it.startSeeding(item.id) else it.stopSeeding(item.id) } }, Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 16.dp).testTag("item.seed"), ButtonKind.Secondary, if (seed == null) "play" else "pause")
    }
    val peers = details?.peers.orEmpty()
    if (peers.isEmpty()) return Text(t("No peers connected yet."), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), color = c.text2)
    Card(Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) {
        Text(t("Connected: {count}", "count" to peers.size), Modifier.padding(horizontal = 16.dp, vertical = 12.dp), Prism.type.small, c.text2)
        peers.take(60).forEach { p ->
            Divider()
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 9.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(p.address, style = Prism.type.mono, maxLines = 1)
                    Text(p.client?.let(::shown) ?: t("Unknown program"), style = Prism.type.small, color = c.text2, maxLines = 1)
                }
                Column(horizontalAlignment = Alignment.End) {
                    Text(formatSpeed(p.speed), style = Prism.type.small, maxLines = 1)
                    Text(formatBytes(p.downloaded), style = Prism.type.small, color = c.text2, maxLines = 1)
                }
            }
        }
    }
}

/** The acts that stand as tiles under the main button; the menu leaves them out. */
private fun tiles(item: Item, missing: Boolean): Set<Act> = when {
    item.status != Status.COMPLETED -> setOf(Act.Limit, Act.Delete)
    missing -> setOf(Act.Delete)
    else -> setOf(Act.Share, Act.Send, Act.Move, Act.Delete)
}

/** What the user wants with it now over the whole width, and four more things under it. */
@Composable
private fun Buttons(item: Item, missing: Boolean, onClose: (() -> Unit)?) {
    val doer = rememberDoer()
    val context = LocalContext.current
    val tap = item.tap(missing)
    // What helps it now is the main thing; a pause is a tile then.
    val waits = item.hold == Hold.WIFI && !item.trashed
    // When a download is removed, the next one takes its place in the second column: a double
    // tap must not hit that one too.
    val since = remember(item.id) { SystemClock.uptimeMillis() }
    fun once(block: () -> Unit) {
        if (SystemClock.uptimeMillis() - since > 600) block()
    }
    val can = remember(item, missing) { doer.can(listOf(item), if (missing) setOf(item.id) else emptySet()) }
    // What went wrong may have a better answer than trying again.
    val help = if (item.status == Status.FAILED && !item.trashed) help(item, missing) else null
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(10.dp)) {
        when {
            waits -> PrismButton(if (doer.kept()) t("Mobile data settings") else t("Download now"), { once { doer.overMobile(item) } }, Modifier.fillMaxWidth().testTag("detail.now"), icon = if (doer.kept()) "settings" else "download")
            help != null -> PrismButton(help.label, { once(help.go) }, Modifier.fillMaxWidth().testTag("detail.main"))
            // Its tiles say all that can be done with it.
            tap == Tap.Delete -> Unit
            else -> PrismButton(tap.label(), {
                once {
                    doer.tap(item, missing)
                    if (tap == Tap.Open && !doer.inside(item)) onClose?.invoke()
                }
            }, Modifier.fillMaxWidth().testTag("detail.main"), if (tap == Tap.Pause) ButtonKind.Secondary else ButtonKind.Primary, tap.icon(item))
        }
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(8.dp)) {
            val one = Modifier.weight(1f).fillMaxHeight()
            if (item.trashed) ActionTile(t("Delete permanently"), "delete", { once { doer.run(Act.DeleteForGood, listOf(item)) } }, one.testTag("item.remove"), danger = true)
            else {
                if (item.status != Status.COMPLETED) {
                    if (waits) ActionTile(t("Pause"), "pause", { once { doer.run(Act.Pause, listOf(item)) } }, one.testTag("detail.pause"))
                    if (!item.unread) ActionTile(t("Speed limit"), "speed-limiter", { doer.run(Act.Limit, listOf(item)) }, one.testTag("detail.limit"))
                } else {
                    if (Act.Share in can) ActionTile(t("Share"), "share", { doer.run(Act.Share, listOf(item)) }, one.testTag("detail.share"))
                    if (Act.Send in can) ActionTile(t("Prism Send"), "send", { doer.run(Act.Send, listOf(item)) }, one.testTag("detail.send"))
                    if (Act.Move in can) ActionTile(t("Move"), "folder-open", { doer.run(Act.Move, listOf(item)) }, one.testTag("detail.move"))
                }
                val link = item.link
                if (link != null && (item.status != Status.COMPLETED || missing)) ActionTile(t("Share link"), "link", { Outlet.shareLink(context, link) }, one.testTag("detail.link"))
                ActionTile(t("Delete"), "trash", { once { doer.delete(listOf(item)) } }, one.testTag("item.remove"))
            }
        }
    }
}
