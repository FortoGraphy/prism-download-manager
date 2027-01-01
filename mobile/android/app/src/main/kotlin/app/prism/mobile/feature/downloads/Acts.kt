package app.prism.mobile.feature.downloads

import android.content.Context
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.MenuLine
import app.prism.mobile.core.ffi.ArchiveState
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemChange
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.MobileData
import app.prism.mobile.core.ffi.NetworkSettings
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.label
import app.prism.mobile.core.unread
import app.prism.mobile.feature.browser.again
import app.prism.mobile.feature.files.Handful
import app.prism.mobile.feature.files.Pictures
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab

/** Everything that can be done with downloads, in the order and the groups of the PC's menu. */
enum class Act(val label: String, val icon: String, val group: Int, val danger: Boolean = false) {
    Restore(tk("Restore"), "restore", 0),
    Open(tk("Open"), "open-file", 0),
    Share(tk("Share"), "share", 0),
    Send(tk("Send with Prism Send…"), "send", 0),
    Gallery(tk("Save to Gallery"), "images", 0),
    Password(tk("Enter password…"), "key", 1),
    Extract(tk("Extract here"), "compressed", 1),
    Convert(tk("Convert to…"), "convert", 1),
    Shrink(tk("Make smaller…"), "shrink", 1),
    Resume(tk("Resume"), "resume", 2),
    Pause(tk("Pause"), "pause", 2),
    MobileData(tk("Download now over mobile data"), "cellular", 2),
    Again(tk("Download again"), "download-again", 2),
    Quality(tk("Change quality"), "video", 2),
    Address(tk("Change address"), "refresh-url", 2),
    Files(tk("Choose files…"), "files", 2),
    Limit(tk("Speed limit…"), "speed-limiter", 2),
    Rename(tk("Rename…"), "rename", 3),
    Move(tk("Move to folder…"), "folder-open", 3),
    Category(tk("Move to category"), "tag", 3),
    Queue(tk("Move to queue"), "queue", 3),
    Up(tk("Move up in queue"), "arrow-up", 3),
    Down(tk("Move down in queue"), "arrow-down", 3),
    Note(tk("Description"), "message", 3),
    CopyLink(tk("Copy link"), "copy", 4),
    Page(tk("Open the page"), "globe", 4),
    Keep(tk("Keep in list"), "pin", 4),
    WifiOnly(tk("Only on Wi-Fi"), "wifi", 4),
    Delete(tk("Delete"), "trash", 5, danger = true),
    DeleteFiles(tk("Delete with files"), "delete-completed", 5, danger = true),
    DeleteForGood(tk("Delete permanently…"), "delete", 5, danger = true),
}

private val MEDIA = setOf("type-video", "type-audio", "type-image")

/** Which of them make sense for these downloads. What doesn't isn't shown at all. */
fun acts(items: List<Item>, missing: Set<String> = emptySet(), categories: Boolean = true, send: Boolean = false, hidden: Boolean = false, network: NetworkSettings? = null): List<Act> {
    if (items.isEmpty()) return emptyList()
    val one = items.singleOrNull()
    if (items.any { it.trashed }) return listOf(Act.Restore, Act.DeleteForGood)
    // The core knows no download behind a link that waits to be read: nothing of it can be changed.
    if (items.any { it.unread }) {
        val rest = acts(items.filter { !it.unread })
        return Act.entries.filter { a ->
            a == Act.Delete || a == Act.CopyLink && items.any { it.link != null } || a == Act.Pause && a in rest || a == Act.Resume && items.any { it.tap(false) == Tap.Resume }
        }
    }
    val here = items.filter { it.status == Status.COMPLETED && it.id !in missing }
    val open = items.filter { it.status != Status.COMPLETED }
    return Act.entries.filter { a ->
        when (a) {
            Act.Open -> one != null && here.size == 1
            Act.Share -> here.size == items.size
            Act.Send -> send && here.size == items.size
            Act.Gallery -> hidden && here.size == items.size
            Act.Password -> one?.archive?.state == ArchiveState.NEEDS_PASSWORD
            Act.Extract -> here.size == items.size && items.all { it.extractable && it.archive?.state != ArchiveState.EXTRACTING && it.archive?.state != ArchiveState.NEEDS_PASSWORD }
            Act.Convert, Act.Shrink -> here.size == items.size && items.all { it.tint in MEDIA && !it.isTorrent }
            Act.Resume -> open.any { it.status == Status.PAUSED || it.status == Status.IDLE || it.status == Status.FAILED }
            Act.Pause -> open.any { it.status != Status.PAUSED && it.status != Status.IDLE && it.status != Status.FAILED }
            Act.MobileData -> open.any { it.hold == Hold.WIFI } && network?.closed != true
            Act.Again -> items.all { it.kind != ItemKind.RECEIVED && !it.isTorrent } && items.any { it.begun }
            Act.Quality -> one?.canChangeQuality() == true
            Act.Address -> one != null && open.size == 1 && one.kind != ItemKind.TORRENT && one.kind != ItemKind.RECEIVED
            Act.Files -> one != null && one.isTorrent && open.size == 1
            Act.Limit -> open.size == items.size
            Act.Rename -> one != null && !one.isTorrent && (open.size == 1 || here.size == 1)
            // Running and partly downloaded ones only stay in the list of what can't move.
            Act.Move -> items.any { it.status == Status.COMPLETED && it.id !in missing || it.downloaded == 0uL }
            Act.Category -> categories
            Act.Queue -> open.size == items.size
            Act.Up, Act.Down -> open.size == items.size && items.all { it.queueId != null } && items.map { it.queueId }.toSet().size == 1
            Act.Note -> one != null
            Act.CopyLink -> items.any { it.link != null }
            Act.Page -> one != null && page(one) != null
            Act.Keep -> here.isNotEmpty() || items.all { it.pinned }
            Act.WifiOnly -> open.isNotEmpty() && network?.closed != true
            Act.Delete, Act.DeleteFiles -> true
            Act.Restore, Act.DeleteForGood -> false
        }
    }
}

/** It was started once. One that only waits for its first start has nothing to download "again". */
private val Item.begun: Boolean get() = lastTryAt != null || downloaded > 0uL || status == Status.COMPLETED || status == Status.FAILED

/** Its address, when it has one: a torrent that came as a file is only "torrent:its name" to the core. */
val Item.link: String? get() = url.takeIf { kind != ItemKind.RECEIVED && it.isNotEmpty() && !it.startsWith("torrent:") }

/** The page a download comes from: of a video its own, of a file where its link was. */
fun page(i: Item): String? = (i.media?.pageUrl?.takeIf { it.isNotEmpty() } ?: i.referer)?.takeIf { it.startsWith("http://") || it.startsWith("https://") }

/**
 * The downloads a sheet is about. A route is saved with the screen, so many of them are only
 * kept here; when the system ends the app meanwhile, such a sheet closes.
 */
internal object Several {
    private const val MOST = 300
    private val kept = LinkedHashMap<String, List<String>>()
    private var next = 0

    fun put(ids: List<String>): String {
        if (ids.size <= MOST) return ids.joinToString(",")
        while (kept.size > 4) kept.remove(kept.keys.first())
        return "#${next++}".also { kept[it] = ids }
    }

    fun get(text: String): List<String> = if (text.startsWith("#")) kept[text].orEmpty() else text.split(',').filter { it.isNotEmpty() }
}

/** The screen of Prism Send that takes files from elsewhere (`paths` from [Handful]), once there is one. */
private const val SEND = "sendTo"

/** Does an [Act] with downloads: at once, or in a sheet when it needs something from the user. */
@Stable
class Doer(private val app: PrismApp, private val nav: Nav, private val context: Context) {
    fun can(items: List<Item>, missing: Set<String>): List<Act> = acts(
        items, missing, app.store.settings.value?.showCategories != false, send = nav.has(SEND),
        hidden = items.all { Outlet.hiddenFromGallery(context, it.path) }, network = network(),
    )

    fun run(act: Act, items: List<Item>) {
        val ids = items.map { it.id }
        val first = items.firstOrNull() ?: return
        when (act) {
            Act.Restore -> app.actions.run { it.restoreItems(ids) }
            Act.Open -> open(first)
            Act.Share -> Outlet.share(context, items.map { it.path })
            Act.Send -> nav.open(SEND, "paths" to Handful.put(items.map { it.path }))
            Act.Gallery -> Outlet.toGallery(context, items.map { it.path })
            Act.Password -> nav.open("archive", "path" to first.path)
            Act.Extract -> if (items.size == 1) nav.open("archive", "path" to first.path, "go" to "1") else app.actions.run { core -> ids.forEach { core.extractArchive(it, null, false) } }
            Act.Resume -> app.actions.resume(*items.filter { it.status == Status.PAUSED || it.status == Status.IDLE || it.status == Status.FAILED }.map { it.id }.toTypedArray())
            Act.Pause -> app.actions.pause(*items.filter { it.tap(false) == Tap.Pause }.map { it.id }.toTypedArray())
            Act.MobileData -> app.actions.run { core -> core.answerMobileData(items.filter { it.hold == Hold.WIFI }.map { it.id }, true) }
            // What isn't finished has no file that would be replaced.
            Act.Again -> if (items.any { it.status == Status.COMPLETED }) sheet("again", ids) else app.actions.run { core -> items.forEach { core.again(it) } }
            Act.Quality -> nav.open("quality", "id" to first.id)
            Act.Address -> nav.open(Route("repair", "id" to first.id, "fix" to Fix.CHANGE_ADDRESS.name))
            Act.Files -> sheet("files", ids)
            Act.Limit -> sheet("limit", ids)
            Act.Convert -> nav.open("convert", "paths" to Handful.put(items.map { it.path }))
            Act.Shrink -> nav.open("shrink", "paths" to Handful.put(items.map { it.path }))
            Act.Rename -> sheet("rename", ids)
            Act.Move -> sheet("move", ids)
            Act.Category -> sheet("category", ids)
            Act.Queue -> sheet("queue", ids)
            Act.Note -> sheet("note", ids)
            Act.Up -> app.actions.run { it.moveInQueue(ids, -1) }
            Act.Down -> app.actions.run { it.moveInQueue(ids, 1) }
            Act.CopyLink -> Outlet.copy(context, items.mapNotNull { it.link }.joinToString("\n"), if (items.size == 1) t("Link copied") else t("Links copied"))
            Act.Page -> page(first)?.let { nav.open("browser", "url" to it) }
            Act.Keep -> items.all { it.pinned }.let { on -> app.actions.run { it.setPinned(ids, !on) } }
            Act.WifiOnly -> items.filter { it.status != Status.COMPLETED }.let { l -> keepToWifi(l, !l.all { it.onWifi }) }
            Act.Delete -> delete(items)
            Act.DeleteFiles -> app.actions.deleteWithFiles(items)
            Act.DeleteForGood -> sheet("delete", ids)
        }
    }

    /** Off is also the yes a torrent needs when Settings keep all of them to Wi-Fi. */
    fun keepToWifi(items: List<Item>, on: Boolean) = app.actions.run { core ->
        items.filter { on || it.wifiOnly }.forEach { core.changeItem(it.id, change(wifiOnly = on)) }
        val kept = items.filter { it.wifiBySettings }.map { it.id }
        if (!on && kept.isNotEmpty()) core.answerMobileData(kept, true)
    }

    /** What helps a download that waits for Wi-Fi: a yes for this one, or Settings when they keep everything there. */
    fun overMobile(item: Item) {
        if (kept()) nav.visit(Route("settings", "at" to "network")) else run(Act.MobileData, listOf(item))
    }

    fun kept(): Boolean = network()?.closed == true

    /** What Settings say about mobile data here. Abroad they can close them even to what has a yes. */
    private fun network(): NetworkSettings? = app.store.settings.value?.mobile?.network?.let { if (app.monitors.roams && !it.roaming) it.copy(policy = MobileData.WIFI_ONLY) else it }

    /** Asks first when Settings say so, or when it can't be taken back. */
    fun delete(items: List<Item>) {
        val ask = app.store.settings.value?.confirmDelete != false || app.actions.deletesForGood(files = false) || items.any { it.trashed }
        if (ask) sheet("delete", items.map { it.id }) else app.actions.delete(items)
    }

    /** Videos and music in Prism's own player, folders of torrents among the files, the rest in other apps. */
    fun open(item: Item) {
        val folder = item.isTorrent && java.io.File(item.path).isDirectory
        when {
            folder -> nav.open(Route(Tab.Files.route, "path" to item.path))
            nav.has("player") && (item.tint == "type-video" || item.tint == "type-audio") -> nav.open("player", "path" to item.path)
            Pictures.can(item.path) -> nav.open("picture", "path" to item.path)
            isArchive(item.path) -> nav.open("archive", "path" to item.path)
            else -> Outlet.open(context, item.path)
        }
    }

    /** Whether [open] stays in Prism, where a sheet can wait for the way back. */
    fun inside(item: Item): Boolean = !(item.isTorrent && java.io.File(item.path).isDirectory)

    /** What the one button of a row does. */
    fun tap(item: Item, missing: Boolean) = when (item.tap(missing)) {
        Tap.Pause -> app.actions.pause(item.id)
        Tap.Resume, Tap.Retry -> app.actions.resume(item.id)
        Tap.Open -> open(item)
        Tap.Again -> app.actions.run { it.again(item) }
        Tap.Restore -> app.actions.run { it.restoreItems(listOf(item.id)) }
        Tap.Delete -> delete(listOf(item))
    }

    fun sheet(what: String, ids: List<String>, with: String? = null) = nav.open("act", "do" to what, "ids" to Several.put(ids), "with" to with)
}

@Composable
fun rememberDoer(): Doer {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    return remember(app, nav, context) { Doer(app, nav, context) }
}

/** What people do most, in this order: only these are in a menu at first. */
private val COMMON = listOf(Act.Restore, Act.MobileData, Act.Password, Act.Share, Act.Send, Act.Extract, Act.Files, Act.Quality, Act.Limit, Act.Move, Act.Rename, Act.CopyLink, Act.Again, Act.Delete, Act.DeleteForGood)

/** The most a menu may have before the rest hides under "More". */
private const val MOST = 6

/** The first few of [all] that people want most, in the order of the menu; everything when it isn't many more. */
internal fun common(all: List<Act>, room: Int): List<Act> {
    if (all.size <= room) return all
    // Deleting is always in sight, and "More" takes a place too.
    val last = all.filter { it == Act.Delete || it == Act.DeleteForGood }.take(1)
    return (COMMON.filter { it in all && it !in last }.take(room - 1 - last.size) + last).sortedBy { it.ordinal }
}

/** The menu of one download or of several; put it in the same `Box` as its button. */
@Composable
fun ActMenu(open: Boolean, items: List<Item>, missing: Set<String>, onClose: () -> Unit, without: Set<Act> = emptySet(), first: @Composable (() -> Unit)? = null, onDone: () -> Unit = {}) {
    val doer = rememberDoer()
    var whole by remember { mutableStateOf(false) }
    LaunchedEffect(open) { if (open) whole = false }
    Menu(open, onClose) {
        first?.invoke()
        var group = -1
        val all = remember(items, missing, without) { doer.can(items, missing) - without }
        val shown = if (whole) all else common(all, if (first == null) MOST else MOST - 1)
        for (a in shown) {
            if (whole && group >= 0 && a.group != group) MenuLine()
            group = a.group
            val on = when (a) {
                Act.Keep -> items.all { it.pinned }
                Act.WifiOnly -> items.all { it.status == Status.COMPLETED || it.onWifi }
                else -> null
            }
            MenuItem(if (a == Act.CopyLink && items.size > 1) t("Copy links") else t(a.label), {
                onClose()
                doer.run(a, items)
                onDone()
            }, a.icon, on, a.danger)
        }
        if (shown.size < all.size) MenuItem(t("More"), { whole = true }, "more")
    }
}

internal fun change(
    fileName: String? = null, category: String? = null, url: String? = null, speedLimit: ULong? = null, username: String? = null, password: String? = null, wifiOnly: Boolean? = null,
    description: String? = null,
) = ItemChange(fileName, null, description, category, url, null, speedLimit, null, username, password, wifiOnly)
