package app.prism.mobile.feature.downloads

import android.content.Context
import android.os.SystemClock
import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.FloatClose
import app.prism.mobile.components.Pill
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.ProxyButton
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.fixable
import app.prism.mobile.components.floats
import app.prism.mobile.components.press
import app.prism.mobile.components.putAway
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.SendState
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.feature.files.fromDisk
import app.prism.mobile.feature.files.rememberFileDoer
import app.prism.mobile.feature.send.says
import app.prism.mobile.format.counted
import app.prism.mobile.format.finishing
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.looking
import app.prism.mobile.format.looks
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.numbers
import app.prism.mobile.format.shown
import app.prism.mobile.format.statusView
import app.prism.mobile.format.steady
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** How long a slip stays after the last thing that happened to it. */
private const val STAYS = 4500L

/** Looking for what a link is can take long; without an answer the slip doesn't stand there forever. */
private const val LOOKS = 90_000L

/** To the download in the list: the row lights up; a wide window opens it beside. */
internal fun Nav.showDownload(slips: Slips, id: String) {
    home(Tab.Downloads)
    slips.show(id)
    if (twoPane) open("item", "id" to id)
}

/** What was only put aside: "Stopped" would say that somebody stopped it. */
private fun Item.added(): String? = if (status != Status.IDLE || downloaded > 0uL) null else if (queueId != null) t("Added to the queue") else t("Added (message)")

/** "Downloading · 34 %" and its like: the state of one download in a few words. */
@Composable
internal fun brief(item: Item, p: Progress?): String {
    val n = numbers(item, p)
    val percent = n.fraction?.takeIf { it > 0f && !finishing(item, p) }?.let { formatPercent(it * 100.0) }
    return when {
        item.status == Status.COMPLETED -> listOfNotNull(t("Downloaded"), (n.total ?: n.done).takeIf { it > 0 }?.let { formatBytes(it) }).joinToString(" · ")
        item.status == Status.FAILED -> item.error?.tr() ?: statusView(Status.FAILED).label
        item.hold != null -> listOfNotNull(statusView(item.status, item.hold).label, item.size?.takeIf { it > 0uL && item.hold == Hold.WIFI }?.let { formatBytes(it) }).joinToString(" · ")
        item.looks(p) -> looking(item, p)
        item.added() != null -> item.added().orEmpty()
        // "Joining video and sound", as its row says it.
        item.status == Status.PROCESSING -> listOfNotNull(p?.detail?.tr()?.takeIf { it.isNotEmpty() } ?: statusView(Status.PROCESSING).label, percent).joinToString(" · ")
        else -> listOfNotNull(statusView(p?.status ?: item.status).label, percent).joinToString(" · ")
    }
}

/** The same of several: "Downloading" only when something really runs. */
internal fun brief(items: List<Item>): String {
    val left = items.filter { it.status != Status.COMPLETED }
    val held = left.firstOrNull { it.hold != null }
    val runs = left.any { it.status.isActive() && it.hold == null }
    val queued = left.count { it.status == Status.QUEUED && it.hold == null }
    return when {
        left.isEmpty() -> t("Downloaded")
        runs || queued > 0 -> listOfNotNull(if (runs) t("Downloading") else null, if (queued > 0) t("{count} in the queue", "count" to queued) else null).joinToString(" · ")
        held != null -> statusView(held.status, held.hold).label
        left.map { it.added() }.distinct().singleOrNull() != null -> left.first().added().orEmpty()
        else -> statusView(left.first().status).label
    }
}

/** The offer of notifications on one slip: seen without a tap, it counts as passed. */
private class Offer {
    var seen = false
    var taken = false
}

/** At home the download already stands under the prism: only what can't be done there is said again. */
private fun Slip.saysNothingNew(items: List<Item>): Boolean = sender == null && problem == null && !already && items.isNotEmpty() &&
    items.none { it.status == Status.FAILED || it.canChangeQuality() }

/** The slip with what was just begun, over the bar. A swipe puts it away. [home]: the list of downloads is on the screen. */
@Composable
fun SlipHost(shown: Boolean, home: Boolean, modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val slips = app.slips
    val now = slips.current
    val context = LocalContext.current
    val all by app.store.items.collectAsStateWithLifecycle()
    // As long as the site is asked, the slip waits with its answer.
    val looks = now != null && now.problem == null && now.ids.singleOrNull()?.let { all[it] }?.looks(null) == true
    LaunchedEffect(now, now?.turn, looks) {
        val s = now ?: return@LaunchedEffect
        val reader = (context.getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true
        delay(if (s.ids.isEmpty() && s.problem == null && s.sender == null || looks) LOOKS else if (reader) 20_000 else if (s.problem != null) STAYS + 3000 else STAYS)
        slips.drop(s)
    }
    var last by remember { mutableStateOf(now) }
    if (now != null) last = now
    val motion = Prism.motion
    val offers by app.asks.notifications.collectAsStateWithLifecycle()
    val offer = remember(now) { Offer() }
    DisposableEffect(offer) { onDispose { if (offer.seen && !offer.taken) app.asks.notificationsPassed() } }
    val items = last?.ids.orEmpty().mapNotNull { all[it] }
    val quiet = home && last?.saysNothingNew(items) == true
    val tells = offers && items.isNotEmpty() && items.any { it.status != Status.COMPLETED }
    SideEffect { slips.silent = quiet && !tells }
    AnimatedVisibility(
        now != null && shown && (!quiet || tells), modifier,
        enter = fadeIn(motion.fade()) + if (motion.moves) slideInVertically(motion.enter()) { it / 2 } else fadeIn(motion.fade()),
        exit = fadeOut(motion.fade()) + if (motion.moves) slideOutVertically(motion.exit()) { it / 2 } else fadeOut(motion.fade()),
    ) {
        last?.let {
            when {
                it.sender != null -> Came(slips, it)
                quiet -> SlipFrame(slips, it) {
                    Row(Modifier.padding(end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) { Tell(offer) }
                        FloatClose { slips.drop(it) }
                    }
                }
                else -> Card(slips, it, offer, tells)
            }
        }
    }
}

/** Files that come from another device, and when they are here. */
@Composable
private fun Came(slips: Slips, s: Slip) {
    val nav = LocalNav.current
    val doer = rememberFileDoer()
    val x = s.transfer
    val device = shown(s.sender.orEmpty())
    val good = x?.state == SendState.DONE
    val wrong = x != null && x.over && !good
    val count = x?.fileCount?.toInt() ?: 1
    val path = x?.files?.firstOrNull()?.path?.takeIf { good }
    val show = {
        slips.drop(s)
        nav.open(Tab.Send)
    }
    val part = x?.takeIf { !it.over && it.total > 0uL }?.let { (it.done.toDouble() / it.total.toDouble()).toFloat().coerceIn(0f, 1f) }
    // It may have got another name here, next to one that was called the same.
    val name = path?.let { File(it).name } ?: s.title ?: s.sender.orEmpty()
    SlipCard(
        slips, s, if (count > 1) t("{count} files", "count" to count) else middleTruncate(shown(name), 44),
        when {
            x == null || !x.over -> listOfNotNull(part?.let { formatPercent(it * 100.0) }, t("Receiving from {device}", "device" to device)).joinToString(" · ")
            good -> t("Received") + " · " + formatBytes(x.total)
            else -> says(x, device)
        },
        wrong, show, { Thumbnail(null, if (wrong) "status-error" else s.icon, if (wrong) "danger" else s.tint, width = 44.dp, height = 44.dp) },
        beam = if (x?.over == true) null else ({ ProgressBeam(part, Prism.colors.accent, it, 3.dp) }),
    ) {
        if (path != null) PrismButton(t("Open"), {
            slips.drop(s)
            // Several stand together in their folder.
            if (count == 1) doer.open(fromDisk(File(path))) else File(path).parent?.let { nav.open(Tab.Files.route, "path" to it) }
        }, Modifier.testTag("slip.open"), small = true)
        else PrismButton(t("Show"), show, Modifier.testTag("slip.show"), ButtonKind.Ghost, small = true)
    }
}

@Composable
private fun Card(slips: Slips, s: Slip, offer: Offer, tells: Boolean) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val c = Prism.colors
    val doer = rememberDoer()
    val all by app.store.items.collectAsStateWithLifecycle()
    val items = s.ids.mapNotNull { all[it] }
    val one = items.singleOrNull()
    val p by app.store.progress(one?.id ?: "").collectAsStateWithLifecycle()
    val done = items.isNotEmpty() && items.all { it.status == Status.COMPLETED }
    val failed = one?.takeIf { it.status == Status.FAILED }
    val fix = rememberFix(failed) { failed?.let { app.actions.resume(it.id) } }
    val show = {
        slips.drop(s)
        nav.showDownload(slips, s.ids.first())
    }
    val title = when {
        one != null -> middleTruncate(one.title, 44)
        items.size > 1 -> t("{count} downloads", "count" to items.size)
        else -> s.title?.let { middleTruncate(shown(it), 44) } ?: t("New download")
    }
    val problem = s.problem
    val line = when {
        problem != null -> problem.text.tr()
        s.already && one != null -> t("Already in your list")
        one != null -> brief(one, counted(p))
        items.isEmpty() -> if (s.tint == "type-video") t("Finding the video…") else t("Finding out what it is…")
        else -> brief(items)
    }
    val wrong = problem != null || failed != null
    SlipCard(
        slips, s, title, line, wrong, show.takeIf { s.ids.isNotEmpty() }, said = if (problem == null && !s.already && one != null) brief(one, p?.steady()) else line, under = if (tells && !wrong) ({ Tell(offer) }) else null, picture =
        { Thumbnail(one?.media?.thumbnail, if (wrong) "status-error" else one?.icon ?: s.icon, if (wrong) "danger" else one?.tint ?: s.tint, width = 44.dp, height = 44.dp) },
        beam = if (wrong || done) null else ({ ProgressBeam(one?.let { i -> numbers(i, p).fraction }, c.accent, it, 3.dp, active = items.isEmpty() || items.any { i -> i.status.isActive() && i.hold == null }) }),
    ) {
        val waits = one?.takeIf { it.hold == Hold.WIFI && !it.wifiOnly }
        when {
            (problem ?: failed?.error?.let { Problem(it) })?.proxy == true -> ProxyButton(ButtonKind.Ghost, true, Modifier.testTag("slip.fix")) { slips.drop(s) }
            problem != null -> problem.fix.label()?.takeIf { s.onFix != null }?.let { name ->
                PrismButton(name, {
                    slips.drop(s)
                    s.onFix?.invoke(problem.fix)
                }, Modifier.testTag("slip.fix"), ButtonKind.Ghost, small = true)
            }
            failed != null -> {
                val solve = Problem(failed.error ?: Problem.unknown, failed.fix).fixable(failed)
                PrismButton(solve.fix.label() ?: t("Show"), { if (solve.fix == Fix.NONE) show() else { slips.drop(s); fix(solve.fix) } }, Modifier.testTag("slip.fix"), ButtonKind.Ghost, small = true)
            }
            done && one != null -> PrismButton(t("Open"), {
                slips.drop(s)
                doer.open(one)
            }, Modifier.testTag("slip.open"), small = true)
            waits != null -> PrismButton(if (doer.kept()) t("Settings") else t("Download now"), {
                if (doer.kept()) slips.drop(s)
                doer.overMobile(waits)
            }, Modifier.testTag("slip.now"), ButtonKind.Ghost, small = true)
            // Begun without a question in the quality of Settings: here is the way to another one.
            one != null && !s.already && one.canChangeQuality() -> PrismButton(t("Quality"), {
                slips.drop(s)
                nav.open("quality", "id" to one.id)
            }, Modifier.testTag("slip.quality"), ButtonKind.Ghost, small = true)
            s.ids.isNotEmpty() -> PrismButton(t("Show"), show, Modifier.testTag("slip.show"), ButtonKind.Ghost, small = true)
            else -> Box(Modifier.size(48.dp), Alignment.Center) { Spinner(20.dp) }
        }
    }
}

/** Notifications are offered on slips and on the card of something shared; the tap goes straight to the system's question. */
@Composable
private fun Tell(offer: Offer) {
    LaunchedEffect(offer) { offer.seen = true }
    TellRow(Modifier.padding(horizontal = EDGE).testTag("slip.tell")) { offer.taken = true }
}

/** @param leading As wide as the picture over it, so that the words stand in one line with its name. */
@Composable
internal fun TellRow(modifier: Modifier = Modifier, leading: (@Composable () -> Unit)? = null, onTaken: () -> Unit = {}) {
    val app = LocalApp.current
    Row(modifier.fillMaxWidth().defaultMinSize(minHeight = 52.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        leading?.invoke()
        Text(t("Tell you when it’s done?"), Modifier.weight(1f), Prism.type.small, Prism.colors.text2, maxLines = 2)
        Pill(t("Turn on"), {
            onTaken()
            app.scope.launch { app.asks.notifications(true) }
        })
    }
}

/** Everything in a slip begins on this line. */
private val EDGE = 14.dp

/** How every slip looks: a picture, what it is, one line about it, the button and the beam. [said]: the line for a screen reader, which reads every change of it. */
@Composable
private fun SlipCard(
    slips: Slips, s: Slip, title: String, line: String, wrong: Boolean, show: (() -> Unit)?, picture: @Composable () -> Unit,
    beam: (@Composable (Modifier) -> Unit)?, said: String = line, under: (@Composable () -> Unit)? = null, button: @Composable () -> Unit,
) = SlipFrame(slips, s) {
    val c = Prism.colors
    Row(Modifier.fillMaxWidth().defaultMinSize(minHeight = 64.dp).padding(start = EDGE, end = 4.dp, top = 8.dp, bottom = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).press(Radii.control, enabled = show != null, shrink = false, onClick = { show?.invoke() }).semantics(mergeDescendants = true) {
                contentDescription = "$title, $said"
                liveRegion = LiveRegionMode.Polite
            },
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            Box(contentAlignment = Alignment.Center) { picture() }
            Column(Modifier.weight(1f).clearAndSetSemantics { }, Arrangement.spacedBy(2.dp)) {
                Text(title, style = Prism.type.bodyStrong, maxLines = 1)
                Text(line, style = Prism.type.small.copy(fontFeatureSettings = TABULAR), color = if (wrong) c.danger else c.text2, maxLines = if (wrong) 3 else 1)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            button()
            FloatClose { slips.drop(s) }
        }
    }
    beam?.invoke(Modifier.padding(horizontal = EDGE).padding(bottom = 8.dp))
    under?.invoke()
}

/** The ground of every slip; a swipe puts it away. */
@Composable
private fun SlipFrame(slips: Slips, s: Slip, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.putAway(s) { slips.drop(s) }.padding(horizontal = 16.dp).widthIn(max = 520.dp).fillMaxWidth().testTag("slip").floats(Radii.card), content = content)

/** A row that was just added (or that "Show" led to) is lit for a moment. */
internal fun Modifier.lit(id: String): Modifier = composed {
    val at = LocalApp.current.slips.litAt(id)
    val light = remember(at) { Animatable(if (at != null && SystemClock.uptimeMillis() - at < 2500) 1f else 0f) }
    LaunchedEffect(at) {
        if (light.value == 0f) return@LaunchedEffect
        delay(1100)
        light.animateTo(0f, tween(900))
    }
    val colour = Prism.colors.accentSoft
    drawBehind {
        if (light.value > 0f) {
            // A little wider than a beam's row, so its name doesn't touch the edge.
            val out = 10.dp.toPx()
            drawRoundRect(colour, Offset(-out, 0f), Size(size.width + 2 * out, size.height), CornerRadius(18.dp.toPx()), alpha = light.value)
        }
    }
}

/** What a button that began a download says after it, and what its tap does. */
internal class Begin(val text: String, val icon: String, val busy: Boolean, val fresh: Boolean, val go: () -> Unit)

/** @param word What it says before anything was begun, which [onBegin] does. [open]: when it is here. */
@Composable
internal fun rememberBegin(item: Item?, finding: Boolean, word: String, open: String = t("Open"), onBegin: () -> Unit): Begin {
    val app = LocalApp.current
    val nav = LocalNav.current
    val doer = rememberDoer()
    val p by app.store.progress(item?.id ?: "").collectAsStateWithLifecycle()
    val i = item?.takeIf { !it.trashed }
    val part = i?.let { numbers(it, p).fraction }?.takeIf { it > 0f }
    val text = when {
        i == null -> if (finding) t("Finding out…") else word
        i.status == Status.COMPLETED -> open
        i.hold != null -> t("Waiting…")
        i.status == Status.FAILED -> t("Try again")
        i.looks(p) && i.kind == ItemKind.VIDEO -> t("Finding out…")
        finishing(i, p) -> statusView(Status.PROCESSING).label
        i.status.isActive() -> if (part != null) t("Downloading {percent}", "percent" to formatPercent(part * 100.0)) else t("Starting…")
        // The word the slip and the list have for it; "Resume" is only for what was paused.
        i.status == Status.QUEUED -> t("Queued")
        else -> t("Resume")
    }
    return Begin(text, if (i?.status == Status.COMPLETED) "status-completed" else "download", i == null && finding, i == null || i.status == Status.COMPLETED) {
        when {
            i == null -> onBegin()
            i.status == Status.COMPLETED -> doer.open(i)
            i.status.isActive() || i.status == Status.QUEUED || i.hold != null -> nav.open("item", "id" to i.id)
            else -> doer.tap(i, false)
        }
    }
}

/** "Download" and what became of it, on the button that was tapped. [onBegin]: nothing was begun yet. */
@Composable
fun BeginButton(item: Item?, finding: Boolean, onBegin: () -> Unit, modifier: Modifier = Modifier, kind: ButtonKind = ButtonKind.Primary, icon: Boolean = true) {
    val b = rememberBegin(item, finding, t("Download"), onBegin = onBegin)
    PrismButton(b.text, b.go, modifier, if (b.fresh) kind else ButtonKind.Secondary, icon = b.icon.takeIf { icon && b.fresh }, busy = b.busy, small = true)
}
