package app.prism.mobile.feature.downloads

import android.net.Uri
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Chip
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.fadeTop
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.components.scrolled
import app.prism.mobile.core.ffi.Batch
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import kotlin.math.abs
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit

/** The addresses a pattern begins and ends with: `img[01-20].jpg` gives the first two and the last. */
internal fun patternExamples(pattern: String): List<String> {
    val m = Regex("""\[(\d+)-(\d+)]""").find(pattern) ?: return emptyList()
    val from = m.groupValues[1].toLongOrNull() ?: return emptyList()
    val to = m.groupValues[2].toLongOrNull() ?: return emptyList()
    val wide = if (m.groupValues[1].startsWith("0")) m.groupValues[1].length else 0
    fun one(n: Long) = pattern.replaceRange(m.range, n.toString().padStart(wide, '0'))
    val step = if (to >= from) 1 else -1
    val count = kotlin.math.abs(to - from) + 1
    return if (count <= 3) (0 until count).map { one(from + it * step) } else listOf(one(from), one(from + step), "…", one(to))
}

/** "Download links": which of many, and where to. */
@Composable
internal fun LinksSheet(batch: Batch, onClose: () -> Unit) {
    val app = LocalApp.current
    val links = batch.links
    var picked by remember(batch.id) { mutableStateOf(links.map { it.url }.toSet()) }
    // What the server said; 0: nothing.
    val sizes = remember(batch.id) { mutableStateMapOf<String, ULong>().apply { links.forEach { l -> l.size?.let { put(l.url, it) } } } }
    var kind by remember(batch.id) { mutableStateOf<String?>(null) }
    var folder by remember(batch.id) { mutableStateOf<String?>(null) }
    var wifi by remember(batch.id) { mutableStateOf(false) }
    var done by remember(batch.id) { mutableStateOf(false) }
    val doing = rememberDoing()
    val added = rememberAdded(onClose)
    DisposableEffect(batch.id) { onDispose { if (!done) app.actions.run { it.batchCancel(batch.id) } } }
    // A few at a time, and not for thousands of them.
    LaunchedEffect(batch.id) {
        val few = Semaphore(4)
        links.filter { it.url !in sizes }.take(120).forEach { l ->
            launch { few.withPermit { sizes[l.url] = runCatching { app.core.call { it.batchSize(batch.id, l.url) } }.getOrNull() ?: 0uL } }
        }
    }
    val kinds = remember(batch.id) { links.map { it.tint }.distinct() }
    val shownLinks = if (kind == null) links else links.filter { it.tint == kind }
    val size = picked.fold(0uL) { a, u -> a + (sizes[u] ?: 0uL) }
    var at by remember(batch.id) { mutableStateOf<Start>(Start.Now) }
    var more by remember(batch.id) { mutableStateOf(false) }
    // As long as one size isn't known, the whole isn't either.
    val over = rememberOver(size.takeIf { picked.all { u -> (sizes[u] ?: 0uL) > 0uL } }, wifiOnly = wifi)
    val start = { s: Start, how: How ->
        doing.run {
            app.asks.storage()
            val items = app.core.call { it.batchConfirm(batch.id, links.map { l -> l.url }.filter { u -> u in picked }, folder, s, if (wifi || how == How.Wifi) true else null, overMobile = how == How.Mobile) }
            done = true
            added(items)
        }
    }
    SheetBody(t("Download links"), onClose, scroll = false, footer = { StartButtons(t("Download {count} files", "count" to picked.size), doing.busy, picked.isNotEmpty(), at, over, start) }) {
        // Fewer rows don't make the sheet lower: what was just tapped would run away from the finger.
        var tall by remember(batch.id) { mutableIntStateOf(0) }
        val lines = rememberLazyListState()
        LazyColumn(Modifier.fillMaxWidth().fadeTop { lines.scrolled() }.heightIn(min = if (kind == null) 0.dp else with(LocalDensity.current) { tall.toDp() }).onSizeChanged { if (kind == null) tall = it.height }, lines) {
            doing.problem?.let { p -> item("failed") { ErrorLine(p.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), rememberFix { start(at, How.Plain) }) } }
            item("space") { SpaceLine(size.takeIf { it > 0uL }) }
            item("over") { OverLine(over) }
            item("more") { Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more")) }
            if (more) item("where") { FolderRow(folder, null, { folder = it }) }
            if (more) item("when") { WhenRow(at) { at = it } }
            if (more) item("wifi") { ListRow(t("Wi-Fi only"), icon = "wifi", on = wifi, onToggle = { wifi = it }) }
            if (kinds.size > 1) item("kinds") {
                Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
                    Chip(t("All"), kind == null, { kind = null; picked = links.map { it.url }.toSet() }, count = links.size)
                    kinds.forEach { k -> Chip(kindName(k), kind == k, { kind = k; picked = links.filter { it.tint == k }.map { it.url }.toSet() }, count = links.count { it.tint == k }) }
                }
            }
            item("picked") { PickedLine(picked.size, shownLinks.size, size) { picked = if (picked.size == shownLinks.size) emptySet() else shownLinks.map { it.url }.toSet() } }
            itemsIndexed(shownLinks, { i, l -> "$i ${l.url}" }) { _, l ->
                PickRow(l.url in picked, shown(l.fileName), listOfNotNull(sizes[l.url]?.takeIf { it > 0uL }?.let { formatBytes(it) }, Uri.parse(l.url).host).joinToString(" · "), { Icon(l.icon, null, size = 20.dp, tint = Prism.colors.tint(l.tint)) }) {
                    picked = if (l.url in picked) picked - l.url else picked + l.url
                }
            }
        }
    }
}

/** The kind of files a colour of the design stands for. */
@Composable
private fun kindName(tint: String): String = when (tint) {
    "type-video" -> t("Video")
    "type-audio" -> t("Music")
    "type-image" -> t("Images")
    "type-document" -> t("Documents")
    "type-archive" -> t("Compressed")
    "type-program" -> t("Programs")
    else -> t("Other")
}
