package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.WebSession
import app.prism.mobile.core.isActive
import app.prism.mobile.core.tr
import app.prism.mobile.feature.browser.signIn
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.counted
import app.prism.mobile.format.numbers
import app.prism.mobile.format.progressLine
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.withContext

/** Whether "Change quality" makes sense: a video that isn't here yet. */
fun Item.canChangeQuality(): Boolean = kind == ItemKind.VIDEO && status != Status.COMPLETED && status != Status.PROCESSING

/**
 * What was just added, live: a picture, a name, the beam, and under it "Change quality" and
 * "Cancel". Hosted by the sharing sheet, the browser and Prism Tube; it needs only `LocalApp`.
 *
 * @param onQuality Opens the route `quality` with the download's `id`; `null`: without the button.
 * @param onFiles Lets the user pick the files of a torrent; `null`: without the button.
 * @param onCancel Runs after it was cancelled; `null`: without the button.
 */
@Composable
fun AddedCard(first: Item, modifier: Modifier = Modifier, onQuality: ((Item) -> Unit)? = null, onCancel: (() -> Unit)? = null, onOpen: ((Item) -> Unit)? = null, onFiles: ((Item) -> Unit)? = null) {
    val app = LocalApp.current
    val items by app.store.items.collectAsStateWithLifecycle()
    val item = items[first.id] ?: first
    val p by app.store.progress(first.id).collectAsStateWithLifecycle()
    val over = item.status == Status.COMPLETED
    val failed = item.status == Status.FAILED
    // What a torrent brings is known only when somebody of its people has told.
    val files by produceState(0, item.id, item.size, onFiles != null) {
        if (onFiles != null && item.isTorrent && item.size != null) value = runCatching { app.core.call { it.torrentFiles(item.id) } }.getOrNull()?.count { it.picked } ?: 0
    }
    val inside = if (files > 1 && !failed) t("{count} files", "count" to files) + " · " else ""
    Column(modifier.padding(bottom = 8.dp).testTag("added")) {
        ListRow(
            item.title, detail = item.error?.takeIf { failed }?.tr() ?: (inside + progressLine(item, counted(p))), detailLines = if (failed) 4 else 2,
            leading = { Thumbnail(item.media?.thumbnail, item.icon, item.tint, width = if (item.kind == ItemKind.VIDEO) 84.dp else 48.dp, height = 48.dp, badge = item.media?.duration?.let { formatClock(it).ifEmpty { null } }) },
            onClick = onOpen?.let { { it(item) } },
        )
        if (!over && !failed) ProgressBeam(numbers(item, p).fraction, Prism.colors.ray(0), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), active = item.hold == null)
        val quality = onQuality?.takeIf { item.canChangeQuality() }
        // Small files are here before anybody can cancel them; a finished file is never deleted here.
        val cancel = onCancel?.takeIf { !over }
        val pick = onFiles?.takeIf { files > 1 && !over && !failed }
        if (quality != null || pick != null || cancel != null) Row(Modifier.padding(horizontal = 12.dp), Arrangement.spacedBy(4.dp)) {
            if (quality != null) PrismButton(t("Change quality"), { quality(item) }, Modifier.testTag("added.quality"), ButtonKind.Ghost, icon = "video", small = true)
            if (pick != null) PrismButton(t("Choose files…"), { pick(item) }, Modifier.testTag("added.files"), ButtonKind.Ghost, icon = "files", small = true)
            if (cancel != null) PrismButton(if (failed) t("Remove") else t("Cancel"), {
                app.actions.cancel(listOf(item))
                cancel()
            }, Modifier.testTag("added.cancel"), ButtonKind.Ghost, icon = "close", small = true)
        }
    }
}

/**
 * "Change quality": the download waits while the user picks. A new choice takes its place; closed
 * without one, it goes on.
 */
@Composable
fun QualitySheet(id: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val first = remember(id) { app.store.items.value[id] }
    var url by remember(id) { mutableStateOf<String?>(null) }
    var session by remember(id) { mutableStateOf<WebSession?>(null) }
    var problem by remember(id) { mutableStateOf<Problem?>(null) }
    var done by remember(id) { mutableStateOf(false) }
    val ran = remember(id) { first?.status?.isActive() == true }
    LaunchedEffect(id) {
        try {
            val ask = app.core.call { it.askAgain(id) } as? Ask.Video
            if (ask == null || first == null) nav.close(entry)
            else {
                if (ran) app.core.call { it.pauseItems(listOf(id)) }
                session = withContext(Dispatchers.IO) { signIn(ask.pageUrl) }
                url = ask.pageUrl
            }
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    // Behind other apps it goes on: the system may end Prism there, and nobody would start it again.
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { if (ran && !done) app.actions.run { it.startItems(listOf(id)) } }
    LifecycleEventEffect(Lifecycle.Event.ON_START) { if (ran && !done && url != null) app.actions.run { it.pauseItems(listOf(id)) } }
    DisposableEffect(id) { onDispose { if (ran && !done) app.actions.run { it.startItems(listOf(id)) } } }
    val page = url
    if (page != null) return VideoSheet(page, { nav.close(entry) }, t("Change quality"), replaces = id, session = session) { done = true }
    SheetBody(t("Change quality"), { nav.close(entry) }) {
        val wrong = problem
        if (wrong == null) SkeletonRows(2) else ErrorLine(wrong.copy(fix = Fix.NONE), Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
    }
}
