package app.prism.mobile.feature.downloads

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.Pill
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.fixable
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.isActive
import app.prism.mobile.core.label
import app.prism.mobile.feature.files.FileThumbnail
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.counted
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.numbers
import app.prism.mobile.format.progressLine
import app.prism.mobile.format.steady
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.LocalLook
import app.prism.mobile.theme.Prism
import kotlin.math.abs
import kotlinx.coroutines.launch

/** How far a row has to be pulled before letting go does something. */
private val FAR = 92.dp

/** Digits of one width: numbers that change don't push the text beside them. */
internal const val TABULAR = "tnum, cv05"

/**
 * One download of a list: what it is, how it's going and one thing to do. A tap opens a finished
 * file and shows the details of any other; pulled left it is deleted, pulled right paused or
 * continued; held it is chosen.
 */
@Composable
fun DownloadRow(
    item: Item, modifier: Modifier = Modifier, selected: Boolean = false, missing: Boolean = false,
    /** `null` while nothing is being chosen. */
    chosen: Boolean? = null,
    onHold: (() -> Unit)? = null,
    onChoose: () -> Unit = {},
) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val doer = rememberDoer()
    val c = Prism.colors
    val p by app.store.progress(item.id).collectAsStateWithLifecycle()
    val n = numbers(item, p)
    val window = LocalWindow.current
    // What stands in a queue that doesn't run says in which one: it starts it.
    val queue = if (item.status == Status.IDLE && item.queueId != null) app.store.queues.collectAsStateWithLifecycle().value.firstOrNull { it.id == item.queueId }?.let { displayName(it.name) } else null
    fun line(p: Progress?) = if (missing) t("The file is missing") else progressLine(item, p, size = window.width != Width.Compact, queue = queue)
    val line = line(counted(p))
    val words = item.title + ", " + line(p?.steady()).replace(" · ", ", ")
    val tap = item.tap(missing)
    val help = help(item, missing)
    val compact = LocalLook.current.compact
    // Beside the list its details show; a file is opened from there.
    val details = nav.twoPane && !window.low || tap != Tap.Open
    val show = { nav.open("item", "id" to item.id) }
    val act = help?.label ?: tap.label()
    val more = t("Details")
    val delete = t("Delete")
    // Whoever doesn't see the colour hears which row the details beside the list are about.
    val lit = selected
    Pulled(
        modifier, enabled = chosen == null, right = if (tap == Tap.Open || tap == Tap.Again || tap == Tap.Delete) null else tap.icon(item), onRight = { doer.tap(item, missing) },
        onLeft = { doer.delete(listOf(item)) },
    ) {
        Row(
            Modifier.fillMaxWidth().testTag("item.${item.id}")
                .press(RectangleShape, shrink = false, onLongClick = onHold, longLabel = t("Select"), onClick = { if (chosen != null) onChoose() else if (details) show() else doer.open(item) })
                .background(if (chosen == true || selected) c.accentSoft else Color.Transparent).lit(item.id)
                .defaultMinSize(minHeight = if (compact) 58.dp else 66.dp).padding(start = 14.dp, end = 4.dp, top = if (compact) 6.dp else 10.dp, bottom = if (compact) 6.dp else 10.dp)
                .semantics(mergeDescendants = true) {
                    contentDescription = words
                    if (chosen != null || lit) this.selected = chosen ?: true
                    customActions = listOf(
                        CustomAccessibilityAction(act) { help?.go?.invoke() ?: doer.tap(item, missing); true },
                        CustomAccessibilityAction(more) { show(); true },
                        CustomAccessibilityAction(delete) { doer.delete(listOf(item)); true },
                    )
                },
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            Box {
                ItemPicture(item, missing, width = 44.dp)
                if (item.pinned) Icon("pin", null, Modifier.align(Alignment.TopEnd).offset(4.dp, (-4).dp).background(c.raised, CircleShape).padding(2.dp), 12.dp, c.text2)
            }
            // Large letters may take another line; cut, a row wouldn't say what it is read for.
            val large = LocalDensity.current.fontScale > 1.3f
            Column(Modifier.weight(1f)) {
                Column(Modifier.clearAndSetSemantics { }, Arrangement.spacedBy(2.dp)) {
                    // A file name keeps its end: that's where "part 1" and the type are.
                    val file = item.media?.title.isNullOrBlank()
                    Text(if (file && large) middleTruncate(item.title, 40) else item.title, style = Prism.type.bodyMedium, maxLines = if (file && !large) 1 else 2, overflow = if (file && !large) TextOverflow.MiddleEllipsis else TextOverflow.Ellipsis)
                    Text(line, style = Prism.type.small.copy(fontFeatureSettings = TABULAR), color = if (item.status == Status.FAILED || missing) c.danger else c.text2, maxLines = if (item.status == Status.FAILED) 3 else if (item.hold != null || large) 2 else 1)
                    val moving = status(item, p).isActive() && item.hold == null
                    if (!item.trashed && item.status != Status.COMPLETED && item.status != Status.FAILED && (moving || (n.fraction ?: 0f) > 0f)) {
                        ProgressBeam(n.fraction, if (moving) c.accent else c.text3, Modifier.padding(top = 2.dp, end = 4.dp), 4.dp, active = moving)
                    }
                }
                // Beside large letters a button would leave them a column of two syllables.
                if (large && help != null && chosen == null) Pill(help.label, help.go, Modifier.padding(top = 4.dp).testTag("item.${item.id}.action"), description = help.label + ": " + item.title)
            }
            when {
                chosen != null -> Box(Modifier.size(48.dp), Alignment.Center) { CheckMark(if (chosen) ToggleableState.On else ToggleableState.Off) }
                help != null -> if (!large) Pill(help.label, help.go, Modifier.padding(end = 8.dp).testTag("item.${item.id}.action"), description = help.label + ": " + item.title)
                tap == Tap.Open -> RowMenu(item)
                else -> IconButton(tap.icon(item), act + ": " + item.title, { doer.tap(item, missing) }, Modifier.testTag("item.${item.id}.action"), tint = c.text)
            }
        }
    }
}

/** What runs says its state itself; what stands has the one of the list. */
private fun status(item: Item, p: Progress?): Status = p?.status?.takeIf { item.status != Status.COMPLETED && item.status != Status.FAILED && item.status != Status.PAUSED } ?: item.status

/**
 * The picture of a download: of a finished file its own, of a video the one from its page. In a list
 * it is as wide as the others, so all names begin on one line; its length stands in the details.
 */
@Composable
internal fun ItemPicture(item: Item, missing: Boolean, width: Dp, height: Dp = 44.dp) {
    val here = item.status == Status.COMPLETED && !missing && !item.trashed && !item.isTorrent
    val wide = item.media?.thumbnail != null || here && (item.tint == "type-video" || item.tint == "type-image")
    val w = if (wide) width else height
    if (here && item.tint in OWN) FileThumbnail(
        item.path, item.finishedAt ?: 0, item.media?.duration?.let(::formatClock)?.takeIf { w > height }, Modifier.size(w, height), web = item.media?.thumbnail, icon = item.icon, tint = item.tint,
    ) else Thumbnail(item.media?.thumbnail, item.icon, item.tint, width = w, height = height, badge = item.media?.duration?.let(::formatClock)?.takeIf { w > height })
}

private val OWN = setOf("type-video", "type-image", "type-audio")

/** What helps a download that can't go on, or that isn't where it was: a word and what it does. */
class Help(val label: String, val go: () -> Unit)

@Composable
internal fun help(item: Item, missing: Boolean): Help? {
    val doer = rememberDoer()
    val app = LocalApp.current
    return when {
        item.trashed -> Help(t("Restore")) { doer.tap(item, missing) }
        missing -> if (item.kind == ItemKind.RECEIVED || item.isTorrent) null else Help(t("Download again")) { doer.tap(item, missing) }
        item.status == Status.FAILED -> {
            val problem = Problem(item.error ?: Problem.unknown, item.fix.takeIf { it != Fix.NONE } ?: Fix.RETRY).fixable(item)
            val fix = rememberFix(item) { app.actions.resume(item.id) }
            Help(problem.fix.short()) { fix(problem.fix) }
        }
        item.hold == Hold.WIFI && item.status != Status.COMPLETED && !item.wifiOnly -> Help(if (doer.kept()) t("Settings") else t("Download now")) { doer.overMobile(item) }
        else -> null
    }
}

/** The words of a button in a row, where there isn't room for more. */
private fun Fix.short(): String = when (this) {
    Fix.OPEN_BROWSER -> t("Open the page")
    Fix.CHOOSE_FOLDER -> t("Choose folder")
    else -> label() ?: t("Try again")
}

/** "…" of a finished file: its details first, then what people do most, the rest one step further. */
@Composable
private fun RowMenu(item: Item) {
    val nav = LocalNav.current
    var menu by remember { mutableStateOf(false) }
    Box {
        IconButton("more", t("More") + ": " + item.title, { menu = true }, Modifier.testTag("item.${item.id}.action"), tint = Prism.colors.text2)
        ActMenu(menu, listOf(item), emptySet(), { menu = false }, setOf(Act.Open), first = {
            MenuItem(t("Details"), { menu = false; nav.open("item", "id" to item.id) }, "info")
        })
    }
}

internal fun Tap.icon(item: Item): String = when (this) {
    Tap.Pause -> "pause"
    Tap.Resume -> "resume"
    Tap.Retry -> "retry"
    Tap.Open -> if (item.tint == "type-video" || item.tint == "type-audio") "play" else if (item.isTorrent) "folder-open" else "open-file"
    Tap.Again -> "download-again"
    Tap.Restore -> "restore"
    Tap.Delete -> "trash"
}

internal fun Tap.label(): String = when (this) {
    Tap.Pause -> t("Pause")
    Tap.Resume -> t("Resume")
    Tap.Retry -> t("Try again")
    Tap.Open -> t("Open")
    Tap.Again -> t("Download again")
    Tap.Restore -> t("Restore")
    Tap.Delete -> t("Delete")
}

/** What stands under a finger moves with it; behind it shows what letting go would do. */
@Composable
private fun Pulled(modifier: Modifier, enabled: Boolean, right: String?, onRight: () -> Unit, onLeft: () -> Unit, content: @Composable () -> Unit) {
    val c = Prism.colors
    val scope = rememberCoroutineScope()
    val motion = Prism.motion
    val offset = remember { Animatable(0f) }
    val far = with(LocalDensity.current) { FAR.toPx() }
    val state = rememberDraggableState { by ->
        val to = offset.value + by
        // Beyond the point where it counts, the row follows only a little.
        val slow = if (abs(to) > far * 1.4f) 0.25f else 1f
        val next = (offset.value + by * slow).coerceIn(-far * 2.2f, if (right == null) 0f else far * 2.2f)
        scope.launch { offset.snapTo(next) }
    }
    Box(modifier.fillMaxWidth().draggable(state, Orientation.Horizontal, enabled = enabled, onDragStopped = {
        val at = offset.value
        if (at <= -far) onLeft() else if (at >= far && right != null) onRight()
        offset.animateTo(0f, motion.move())
    })) {
        val left by remember { derivedStateOf { offset.value < 0f } }
        val shows by remember { derivedStateOf { offset.value != 0f } }
        if (shows) Box(
            Modifier.matchParentSize().padding(vertical = 2.dp).drawBehind {
                val x = offset.value
                val r = CornerRadius(18.dp.toPx())
                val w = abs(x) - 6.dp.toPx()
                if (w > 0) drawRoundRect((if (x < 0) c.danger else c.accentSolid).copy(alpha = if (abs(x) >= far) 1f else 0.35f + 0.4f * abs(x) / far), Offset(if (x < 0) size.width + x + 3.dp.toPx() else 3.dp.toPx(), 0f), Size(w, size.height), r)
            },
        ) {
            Icon(if (left) "trash" else right ?: "resume", null, Modifier.align(if (left) Alignment.CenterEnd else Alignment.CenterStart).padding(horizontal = 30.dp).graphicsLayer { alpha = (abs(offset.value) / far).coerceIn(0f, 1f) }, tint = if (left) Color.White else c.onAccent)
        }
        Box(Modifier.graphicsLayer { translationX = offset.value }) { content() }
    }
}
