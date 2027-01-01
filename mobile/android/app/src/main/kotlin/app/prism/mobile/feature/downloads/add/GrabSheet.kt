package app.prism.mobile.feature.downloads

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Chip
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Slider
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.fadeTop
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.components.scrolled
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.GrabFile
import app.prism.mobile.core.ffi.GrabProject
import app.prism.mobile.core.ffi.GrabRequest
import app.prism.mobile.core.ffi.GrabScope
import app.prism.mobile.core.ffi.GrabUpdate
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.feature.settings.categoryIcon
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.inside
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import kotlin.math.roundToInt
import kotlinx.coroutines.flow.update

/** "Site grabber": goes through a site and lists the files its pages link to. */
@Composable
internal fun GrabSheet(first: String, onBack: () -> Unit, onClose: () -> Unit) {
    val app = LocalApp.current
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    var url by rememberSaveable { mutableStateOf(first) }
    var depth by remember { mutableFloatStateOf((settings?.at("grabber", "defaultDepth") as? Number)?.toFloat() ?: 2f) }
    var scope by remember { mutableStateOf(GrabScope.SITE) }
    var kinds by remember { mutableStateOf(emptySet<String>()) }
    var embedded by remember { mutableStateOf(false) }
    var keep by remember { mutableStateOf(true) }
    var more by remember { mutableStateOf(false) }
    var project by remember { mutableStateOf<String?>(null) }
    var running by remember { mutableStateOf(false) }
    var pages by remember { mutableIntStateOf(0) }
    var waiting by remember { mutableIntStateOf(0) }
    val files = remember { mutableStateListOf<GrabFile>() }
    var picked by remember { mutableStateOf(emptySet<String>()) }
    var saved by remember { mutableStateOf(emptyList<GrabProject>()) }
    val asking = rememberDoing()
    val doing = rememberDoing()
    val added = rememberAdded(onClose)
    // What was said before the core's answer with the project's ID came.
    val early = remember { ArrayList<Event.Grab>() }
    val seen = remember { HashSet<String>() }
    fun hear(e: Event.Grab) {
        if (project == null) {
            early += e
            return
        }
        if (e.project != project) return
        when (val u = e.update) {
            is GrabUpdate.Page -> {
                pages = u.pages.toInt()
                waiting = u.queued.toInt()
            }
            is GrabUpdate.Found -> if (seen.add(u.file.url)) {
                files += u.file
            }
            is GrabUpdate.Finished -> {
                pages = u.pages.toInt()
                waiting = 0
                running = false
            }
        }
    }
    LaunchedEffect(Unit) { app.store.events.collect { if (it is Event.Grab && running) hear(it) } }
    LaunchedEffect(project) { if (project == null) saved = runCatching { app.core.call { it.grabProjects() } }.getOrDefault(emptyList()) }
    val now by rememberUpdatedState(project.takeIf { running })
    DisposableEffect(Unit) { onDispose { now?.let { p -> app.actions.run { it.grabStop(p) } } } }
    val find = {
        if (!running && url.isNotBlank()) asking.run {
            pages = 0
            waiting = 0
            files.clear()
            seen.clear()
            early.clear()
            picked = emptySet()
            running = true
            val address = url.trim().let { if ("://" in it) it else "https://$it" }
            try {
                project = app.core.call { it.grabStart(GrabRequest(null, address, depth.toInt().toUInt(), scope, categories.filter { k -> k.id in kinds }.flatMap { k -> k.extensions }, embedded), null) }.id
                val missed = early.toList()
                early.clear()
                missed.forEach { hear(it) }
            } catch (e: Exception) {
                running = false
                throw e
            }
        }
    }
    val size = files.fold(0uL) { a, f -> if (f.url in picked) a + (f.size ?: 0uL) else a }
    val results = project != null
    val search = {
        project?.takeIf { running }?.let { p -> app.actions.run { it.grabStop(p) } }
        running = false
        project = null
    }
    // Back from the files leads to the search they came from.
    BackHandler(results) { search() }
    var at by remember { mutableStateOf<Start>(Start.Now) }
    val over = rememberOver(size.takeIf { files.all { f -> f.url !in picked || f.size != null } })
    SheetBody(t("Site grabber"), onClose, scroll = !results, onBack = { if (results) search() else onBack() }, footer = {
        // Nothing is ticked beforehand: a site can link to hundreds of files nobody asked for.
        if (results && picked.isEmpty()) PrismButton(t("Choose what to download"), {}, Modifier.fillMaxWidth().testTag("add.download"), enabled = false)
        else if (results) StartButtons(t("Download {count} files", "count" to picked.size), doing.busy, picked.isNotEmpty(), at, over) { s, how ->
            doing.run {
                app.asks.storage()
                val items = app.core.call { it.grabDownload(project!!, files.map { f -> f.url }.filter { u -> u in picked }, keep, s, how == How.Mobile) }
                if (how == How.Wifi) app.core.call { core -> items.forEach { core.changeItem(it.id, change(wifiOnly = true)) } }
                added(items)
            }
        } else PrismButton(t("Find files"), find, Modifier.fillMaxWidth().testTag("add.next"), icon = "search", enabled = url.isNotBlank(), busy = running)
    }) {
        if (results) {
            val lines = rememberLazyListState()
            LazyColumn(Modifier.fillMaxWidth().fadeTop { lines.scrolled() }, lines) {
                item("head") {
                    Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(8.dp)) {
                        Text(shown(url), style = Prism.type.bodyStrong, maxLines = 2)
                        if (running) ProgressBeam(null, Prism.colors.accent)
                        Text(
                            listOfNotNull(t("Pages scanned") + ": $pages", if (waiting > 0) t("In queue") + ": $waiting" else null, if (files.isEmpty()) null else t("{count} files", "count" to files.size)).joinToString(" · "),
                            style = Prism.type.small, color = Prism.colors.text2,
                        )
                        if (running) PrismButton(t("Stop"), { project?.let { p -> app.actions.run { it.grabStop(p) } } }, kind = ButtonKind.Secondary, icon = "close", small = true)
                        else PrismButton(t("Another search"), { project = null }, kind = ButtonKind.Secondary, icon = "search", small = true)
                        doing.problem?.let { ErrorLine(it.copy(fix = Fix.NONE)) }
                    }
                }
                if (files.isEmpty() && !running) item("none") { EmptyState("search", t("No files found"), detail = t("Try a greater depth, other file types or a wider area.")) }
                if (files.isNotEmpty()) {
                    item("space") { SpaceLine(size.takeIf { it > 0uL }) }
                    item("keep") { ListRow(t("Keep the site’s folder structure"), icon = "folder", on = keep, onToggle = { keep = it }) }
                    item("picked") { PickedLine(picked.size, files.size, size) { picked = if (picked.size == files.size) emptySet() else files.map { it.url }.toSet() } }
                    items(files, { it.url }) { f ->
                        PickRow(f.url in picked, shown(f.fileName), listOfNotNull(f.size?.let { formatBytes(it) }, Uri.parse(f.url).host).joinToString(" · "), { Icon(f.icon, null, size = 20.dp, tint = Prism.colors.tint(f.tint)) }) {
                            picked = if (f.url in picked) picked - f.url else picked + f.url
                        }
                    }
                }
            }
            return@SheetBody
        }
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
            Text(t("Prism goes through the pages from this address and lists the files they link to."), style = Prism.type.body, color = Prism.colors.text2)
            TextField(url, { url = it }, Modifier.testTag("grab.url"), label = t("Start page"), hint = "https://", icon = "globe", keyboard = KeyboardType.Uri, onAction = find)
            asking.problem?.let { ErrorLine(it.fixable(null), onFix = rememberFix(url = url) { find() }) }
        }
        Choice(t("File types to collect")) {
            Chips {
                Chip(t("All"), kinds.isEmpty(), { kinds = emptySet() })
                categories.filter { it.extensions.isNotEmpty() }.forEach { k -> Chip(displayName(k.name), k.id in kinds, { kinds = if (k.id in kinds) kinds - k.id else kinds + k.id }, icon = categoryIcon(k)) }
            }
        }
        Fold(t("More options"), more, { more = it }, Modifier.testTag("add.more"))
        if (more) Choice(t("Link depth")) {
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Slider(depth, 0f..10f, { depth = it }, t("Link depth"), { it.roundToInt().toString() }, Modifier.weight(1f), 1f)
                Text(depth.roundToInt().toString(), Modifier.widthIn(min = 24.dp), style = Prism.type.bodyStrong, align = TextAlign.End)
            }
        }
        if (more) Choice(t("Follow links on")) {
            Chips {
                listOf(GrabScope.FOLDER to t("This folder"), GrabScope.SITE to t("Same host"), GrabScope.DOMAIN to t("Same site"), GrabScope.ANYWHERE to t("Any site")).forEach { (id, name) -> Chip(name, scope == id, { scope = id }) }
            }
        }
        if (more) ListRow(t("Include embedded media"), icon = "images", on = embedded, onToggle = { embedded = it })
        if (saved.isNotEmpty()) SectionHeader(t("Found earlier"))
        saved.forEach { p ->
            ListRow(shown(p.name), detail = listOf(t("{count} files", "count" to p.files.size), formatDate(p.updatedAt).inside()).joinToString(" · "), icon = "globe", trailing = {
                IconButton("trash", t("Delete {name}", "name" to shown(p.name)), {
                    app.actions.run { it.grabDelete(p.id) }
                    saved = saved - p
                }, iconSize = 18.dp)
            }) {
                url = p.url
                files.clear()
                files.addAll(p.files)
                picked = emptySet()
                project = p.id
            }
        }
    }
}
