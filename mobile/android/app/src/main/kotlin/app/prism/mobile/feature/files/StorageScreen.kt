package app.prism.mobile.feature.files

import android.os.StatFs
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.Storage
import app.prism.mobile.feature.downloads.Shelf
import app.prism.mobile.feature.player.player
import app.prism.mobile.feature.settings.rememberPublicFolder
import app.prism.mobile.format.formatBytes
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import coil3.imageLoader
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Where the space of the phone went, and what can give some of it back. */
@Composable
fun StorageScreen() {
    val app = LocalApp.current
    val library = LocalLibrary
    val storage by library.storage.collectAsStateWithLifecycle()
    val files by library.files.collectAsStateWithLifecycle()
    val problem by library.problem.collectAsStateWithLifecycle()
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(library, owner) { owner.repeatOnLifecycle(Lifecycle.State.STARTED) { library.watch() } }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(filesSpace()).testTag("storage"), horizontalAlignment = Alignment.CenterHorizontally) {
        PageHeader(t("Storage"))
        Column(Modifier.widthIn(max = 720.dp)) {
            val s = storage
            when {
                s != null -> {
                    problem?.let { ErrorLine(it, Modifier.padding(horizontal = 20.dp, vertical = 6.dp), onFix = rememberFix { library.refresh() }) }
                    Body(s, remember(files) { files.orEmpty().sortedByDescending { it.size } })
                }
                problem != null -> ErrorState(problem!!, onFix = rememberFix { library.refresh() })
                else -> SkeletonRows(6)
            }
        }
    }
}

@Composable
private fun Body(s: Storage, bySize: List<LibraryFile>) {
    val largest = bySize.take(5)
    val app = LocalApp.current
    val nav = LocalNav.current
    val c = Prism.colors
    val library = LocalLibrary
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val settings by app.store.settings.collectAsStateWithLifecycle()
    var emptying by remember { mutableStateOf(false) }
    val doer = rememberFileDoer()
    Device(s, settings?.downloadDir)
    if (Folders.goesWithApp(app, settings?.downloadDir)) {
        val allow = rememberPublicFolder()
        Card(Modifier.padding(horizontal = 20.dp).padding(top = 14.dp)) {
            ListRow(
                t("Prism's own folder"), Modifier.testTag("storage.own"), detail = t("Without access, files go to Prism's own folder. Uninstalling Prism deletes them."), icon = "folder", detailLines = 6,
                trailing = { PrismButton(t("Allow"), allow, kind = ButtonKind.Secondary, small = true) },
            )
        }
    }
    SectionHeader(t("Files"))
    Card(Modifier.padding(horizontal = 20.dp)) {
        if (s.categories.isEmpty() && s.unfinished == 0uL) ListRow(t("No files yet"), icon = "folder")
        s.categories.forEachIndexed { i, x ->
            if (i > 0) Line()
            val k = categories.firstOrNull { it.id == x.category }
            ListRow(
                categoryName(k, x.category), Modifier.testTag("storage.${x.category}"), detail = t("{count} files", "count" to x.files.toInt()), icon = k?.icon ?: "folder", iconTint = c.tint(categoryTint(x.category)),
                trailing = { Text(formatBytes(x.bytes), style = Prism.type.bodyMedium, color = c.text2, maxLines = 1) },
            ) { nav.open(Route(KIND, "id" to x.category)) }
        }
        // With them the kinds make the whole number above.
        if (s.unfinished > 0uL) {
            if (s.categories.isNotEmpty()) Line()
            ListRow(
                t("Unfinished downloads"), Modifier.testTag("storage.unfinished"), detail = t("They go on from where they are."), icon = "download",
                trailing = { Text(formatBytes(s.unfinished), style = Prism.type.bodyMedium, color = c.text2, maxLines = 1) },
            ) { nav.open(Route("downloads.all", "shelf" to Shelf.Unfinished.name)) }
        }
    }
    if (largest.isNotEmpty()) {
        SectionHeader(t("Largest files"))
        Card(Modifier.padding(horizontal = 20.dp)) {
            largest.forEachIndexed { i, f ->
                if (i > 0) Line(78.dp)
                FileRow(f, null, Modifier, { doer.open(f, bySize) }, null)
            }
        }
    }
    if (s.trash == 0uL && s.cache == 0uL) return Spacer(Modifier.height(16.dp))
    SectionHeader(t("Can be freed"))
    Card(Modifier.padding(horizontal = 20.dp)) {
        val trash = rememberDoing()
        ListRow(
            t("Trash"), detail = formatBytes(s.trash), icon = "trash",
            trailing = if (s.trash == 0uL) null else ({ PrismButton(t("Empty trash"), { emptying = true }, Modifier.testTag("storage.trash"), kind = ButtonKind.Secondary, small = true, busy = trash.busy) }),
        )
        trash.problem?.let { ErrorLine(it, Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
        if (emptying) ConfirmDialog(
            t("Empty trash?"), t("Empty trash"), {
                trash.run {
                    app.core.call { it.emptyTrash() }
                    library.refresh()
                }
            }, { emptying = false }, t("Downloads in the trash are deleted from the device for good, with their files."), danger = true,
        )
        Line()
        val cache = rememberDoing()
        ListRow(
            t("Cache"), detail = formatBytes(s.cache) + " · " + t("Pictures of videos and other things that come again when needed"), icon = "history",
            trailing = if (s.cache == 0uL) null else ({
                PrismButton(t("Clear"), {
                    cache.run {
                        // The pictures first through the one who writes them, so he knows they are gone.
                        withContext(Dispatchers.IO) { app.imageLoader.diskCache?.clear() }
                        app.imageLoader.memoryCache?.clear()
                        app.player.forgetWatched()
                        app.core.call { it.clearCache() }
                        library.refresh()
                    }
                }, Modifier.testTag("storage.cache"), kind = ButtonKind.Secondary, small = true, busy = cache.busy)
            }),
        )
        cache.problem?.let { ErrorLine(it, Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
    }
    Spacer(Modifier.height(16.dp))
}

/** The whole phone: Prism, everything else, free. */
@Composable
private fun Device(s: Storage, dir: String?) {
    val c = Prism.colors
    val total by produceState(0L, dir, s) { value = withContext(Dispatchers.IO) { runCatching { StatFs(dir ?: return@runCatching 0L).totalBytes }.getOrDefault(0L) } }
    val used = s.usedByPrism.toLong()
    val free = s.free.toLong()
    val other = (total - free - used).coerceAtLeast(0)
    val words = "Prism: ${formatBytes(used)}, " + (if (total > 0) t("Other apps and the system") + ": ${formatBytes(other)}, " else "") + t("{size} free", "size" to formatBytes(free))
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp).semantics(mergeDescendants = true) { contentDescription = words }, Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(formatBytes(used), style = Prism.type.display, maxLines = 1)
            Text(t("used by Prism"), Modifier.padding(bottom = 6.dp), Prism.type.body, c.text2, maxLines = 2)
        }
        val parts = remember(s, total) { shares(listOf(used.toDouble(), other.toDouble(), free.toDouble())) }
        Row(Modifier.fillMaxWidth().height(12.dp).clip(RoundedCornerShape(9.dp)), Arrangement.spacedBy(3.dp)) {
            for ((i, x) in parts.withIndex()) if (x > 0) Box(Modifier.weight(x).height(12.dp).background(listOf(c.accent, c.text3.copy(alpha = 0.5f), c.track)[i], RoundedCornerShape(3.dp)))
        }
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Legend(c.accent, "Prism", used)
            if (total > 0) Legend(c.text3.copy(alpha = 0.5f), t("Other apps and the system"), other)
            Legend(c.track, t("Free"), free)
        }
    }
}

@Composable
private fun Legend(color: Color, name: String, bytes: Long) = Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
    Box(Modifier.size(10.dp).background(color, RoundedCornerShape(3.dp)))
    Text(name, Modifier.weight(1f), Prism.type.small, Prism.colors.text2, maxLines = 2)
    Text(formatBytes(bytes), style = Prism.type.smallStrong, maxLines = 1)
}
