package app.prism.mobile.feature.files

import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemScope
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.BarButton
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.MenuLine
import app.prism.mobile.components.MoreLink
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SettingsButton
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.UpTo
import app.prism.mobile.components.floats
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Category
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.MediaJob
import app.prism.mobile.core.ffi.MediaJobState
import app.prism.mobile.core.ffi.Storage
import app.prism.mobile.core.tr
import app.prism.mobile.feature.downloads.CheckMark
import app.prism.mobile.feature.downloads.ChosenHead
import app.prism.mobile.feature.downloads.pickedGap
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.inside
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Picking
import app.prism.mobile.nav.Tab
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Which files are chosen. It is kept over rotation; thousands of them only as long as the app runs. */
internal class Chosen(paths: Collection<String> = emptyList()) {
    var paths by mutableStateOf(paths.toSet())

    val any get() = paths.isNotEmpty()

    fun flip(path: String) {
        paths = if (path in paths) paths - path else paths + path
    }

    fun clear() {
        paths = emptySet()
    }

    companion object {
        val Saver = listSaver<Chosen, String>({ if (it.paths.size <= 100) it.paths.toList() else emptyList() }, { Chosen(it) })
    }
}

/** What stands under the last row: the system's bars, the app's own bar and the small player. */
@Composable
internal fun filesSpace(more: Dp = 0.dp, sides: Dp = 0.dp): PaddingValues {
    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    return PaddingValues(space.calculateStartPadding(way) + sides, space.calculateTopPadding(), space.calculateEndPadding(way) + sides, space.calculateBottomPadding() + more)
}

/** The files of one kind (`null`: all of them), a step under [FilesScreen]. */
internal const val KIND = "files.kind"

/** What of the newest stands on the first screen: pictures, and the other files under them. */

/** The place of the folders among the kinds; no category has such an id. */
private const val FOLDERS = "/"

/**
 * What is in the phone. The first screen leads by kinds and shows the newest; a page of it
 * ([whole]) lists everything of one [kind] (`null`: of all kinds).
 */
@Composable
fun FilesScreen(kind: String? = null, whole: Boolean = false) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val library = LocalLibrary
    val files by library.files.collectAsStateWithLifecycle()
    val problem by library.problem.collectAsStateWithLifecycle()
    val storage by library.storage.collectAsStateWithLifecycle()
    val look by library.look.collectAsStateWithLifecycle()
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val phase by app.store.phase.collectAsStateWithLifecycle()
    var search by rememberSaveable { mutableStateOf("") }
    var searching by rememberSaveable { mutableStateOf(false) }
    val chosen = rememberSaveable(saver = Chosen.Saver) { Chosen() }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(library, owner) { owner.repeatOnLifecycle(Lifecycle.State.STARTED) { library.watch() } }

    // Opened from a download: a folder of a torrent, or one category.
    val wish = if (whole) null else nav.wish(Tab.Files)
    LaunchedEffect(wish) {
        if (wish == null) return@LaunchedEffect
        nav.granted(Tab.Files)
        wish["category"]?.let { nav.open(KIND, "id" to it) }
        wish["path"]?.let { nav.open("folder", "path" to it) }
    }

    val order = remember(categories) { categories.map { it.id } }
    val root = settings?.downloadDir
    // As many as one finds behind the tile.
    val folders by produceState(0, files, root) { value = withContext(Dispatchers.IO) { root?.let { File(it).listFiles() }?.count { it.isDirectory && !coming(it.name) } ?: 0 } }
    val names = settings?.showCategories != false
    // Filtering thousands of names isn't for the main thread; the old rows stay until it's done.
    val shown by produceState<Shown?>(null, files, order, search, look) {
        val all = files ?: return@produceState
        value = withContext(Dispatchers.Default) { arrange(all, order, kind, search, look.sort, look.grid, I18n.locale) }
    }
    val s = shown
    // The first screen is a beginning, not a list: a search and a page show everything.
    val home = !whole && !searching
    val tiles = if (home) emptyList() else s?.tiles.orEmpty()
    val rows = if (home) emptyList() else s?.rows.orEmpty()
    // Two columns of rows with tiles between them would fall apart, so a wide window has rows only.
    val rowsOnly = LocalWindow.current.width != Width.Compact
    val front = (if (home) s?.front.orEmpty() else emptyList()).let { f -> if (rowsOnly) f.map { it.first to false } else f }
    LaunchedEffect(s?.total) { if (chosen.any && files != null) chosen.paths = chosen.paths.intersect(files!!.mapTo(HashSet()) { it.path }) }

    // What a new search doesn't show isn't picked any more: "Delete" would take files nobody sees.
    LaunchedEffect(s) { if (searching && search.isNotEmpty() && chosen.any && s != null) chosen.paths = chosen.paths.intersect(s.all.mapTo(HashSet()) { it.path }) }

    BackHandler(searching) { searching = false; search = "" }
    BackHandler(chosen.any) { chosen.clear() }
    val doer = rememberFileDoer(onRenamed = { _, _ -> chosen.clear() }, onDeleted = { chosen.clear() })
    val grid = rememberLazyGridState()
    Picking(chosen.any)
    // "Files" tapped again: to the beginning of the list.
    val turn = remember { nav.again }
    LaunchedEffect(nav.again) {
        if (nav.again == turn) return@LaunchedEffect
        chosen.clear()
        searching = false
        search = ""
        if (grid.firstVisibleItemIndex > 24) grid.scrollToItem(24)
        grid.animateScrollToItem(0)
    }
    LaunchedEffect(look.sort) { if (grid.firstVisibleItemIndex > 4) grid.scrollToItem(0) }

    fun tap(f: LibraryFile) = if (chosen.any) chosen.flip(f.path) else doer.open(f, s?.all ?: listOf(f))

    Box(Modifier.fillMaxSize().calmed().testTag("files")) {
        LazyVerticalGrid(Columns, Modifier.fillMaxSize(), grid, filesSpace(if (chosen.any) 84.dp else 0.dp, EDGE)) {
            line("header") {
                if (searching) SearchHead(search, { search = it }) { searching = false; search = "" }
                else if (whole && !chosen.any) PageHeader(if (kind == null) t("All files") else categoryName(categories.firstOrNull { it.id == kind }, kind)) {
                    if (s != null && s.count > 0) IconButton("search", t("Search files"), { searching = true }, Modifier.testTag("files.search"), filled = true, size = 44.dp)
                }
                else Head(chosen, s, { searching = true })
            }
            line("jobs") { Jobs(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) }
            when {
                s == null && phase is Phase.Failed -> line("failed") { ErrorState((phase as Phase.Failed).problem.copy(fix = Fix.RETRY), onFix = rememberFix { app.core.start() }) }
                s == null && problem != null -> line("failed") { ErrorState(problem!!, onFix = rememberFix { library.refresh() }) }
                s == null -> line("skeleton") { Waiting(look.grid) }
                s.total == 0 -> line("empty") {
                    Column { EmptyState("folder", t("No files yet"), detail = if (Folders.goesWithApp(app, settings?.downloadDir)) t("Without access, files go to Prism's own folder. Uninstalling Prism deletes them.") else t("What you download is in the folder Download/Prism.").replace("d/P", "d/\u2060P"), action = t("Add a download"), onAction = { nav.open("add") }); Older(library) }
                }
                else -> {
                    problem?.let { p -> line("problem") { ErrorLine(p, Modifier.padding(horizontal = 20.dp, vertical = 6.dp), onFix = rememberFix { library.refresh() }) } }
                    if (home) line("kinds") { Kinds(if (names) s.categories else emptyList(), categories, folders) }
                    line("order") { Order(if (home) t(look.sort.label) else t("{count} files", "count" to s.count), home, look, library) }
                    if (s.count == 0) line("nothing") { EmptyState("search", t("No file matches."), action = t("Clear search").takeIf { search.isNotEmpty() }, onAction = { search = "" }) }
                    items(front, { it.first.path }, span = { GridItemSpan(if (it.second) 1 else if (maxLineSpan >= 5) maxLineSpan / 2 else maxLineSpan) }, contentType = { if (it.second) "tile" else "row" }) { (f, tile) ->
                        if (tile) Tile(f, chosen, glide(), { tap(f) }) { chosen.flip(f.path) } else FileRow(f, chosen, glide().edges(), { tap(f) }, { chosen.flip(f.path) })
                    }
                    items(tiles, { it.path }, contentType = { "tile" }) { f -> Tile(f, chosen, glide(), { tap(f) }) { chosen.flip(f.path) } }
                    if (tiles.isNotEmpty() && rows.isNotEmpty()) line("rest") {
                        Text(t("Other files"), Modifier.padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 4.dp).semantics { heading() }, Prism.type.h3)
                    }
                    items(rows, { it.path }, span = { GridItemSpan(if (maxLineSpan >= 5) maxLineSpan / 2 else maxLineSpan) }, contentType = { "row" }) { f -> FileRow(f, chosen, glide().edges(), { tap(f) }, { chosen.flip(f.path) }, place = kind == null) }
                    if (home) {
                        if (s.count > front.size) line("all") {
                            Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) { MoreLink(t("All {count}", "count" to s.count), { nav.open(KIND) }, Modifier.testTag("files.everything")) }
                        }
                        line("older") { Older(library) }
                        storage?.let { st -> line("storage") { Room(st) { nav.open("storage") } } }
                    }
                }
            }
        }
        val motion = Prism.motion
        val gone by remember { derivedStateOf { grid.firstVisibleItemIndex > 0 } }
        AnimatedVisibility(chosen.any && gone, enter = fadeIn(motion.fade()), exit = fadeOut(motion.fade())) {
            ChosenHead(chosen.paths.size, filesSpace().calculateTopPadding(), { chosen.paths = s?.all.orEmpty().mapTo(LinkedHashSet()) { it.path } }.takeIf { s != null && chosen.paths.size < s.count }, { chosen.clear() })
        }
        AnimatedVisibility(
            chosen.any, Modifier.align(Alignment.BottomCenter).padding(bottom = filesSpace().calculateBottomPadding() + pickedGap()),
            enter = fadeIn(motion.fade()) + slideInVertically(motion.enter()) { if (motion.moves) it / 2 else 0 }, exit = fadeOut(motion.fade()) + slideOutVertically(motion.exit()) { if (motion.moves) it / 2 else 0 },
        ) { ChosenBar(remember(chosen.paths, files) { files.orEmpty().filter { it.path in chosen.paths } }, doer) { chosen.clear() } }
    }
}

/** Tiles stand as far from the edge as everything else; a line goes from edge to edge and has its own margins. */
private val EDGE = 14.dp

/** As many tiles as fit; an even number of them when rows stand two beside each other. */
private object Columns : GridCells {
    override fun Density.calculateCrossAxisCellSizes(availableSize: Int, spacing: Int): List<Int> {
        val fit = ((availableSize + spacing) / (136.dp.roundToPx() + spacing)).coerceAtLeast(1)
        val count = if (fit >= 5 && fit % 2 == 1) fit - 1 else fit
        val room = availableSize - spacing * (count - 1)
        return List(count) { room / count + if (it < room % count) 1 else 0 }
    }
}

private fun LazyGridScope.line(key: String, content: @Composable () -> Unit) = item(key, { GridItemSpan(maxLineSpan) }, key) {
    // By the same movement as the files, or these would slide over the lines when something above them comes or goes.
    Box(Modifier.animateItem(null, Prism.motion.move(), null).edges()) { content() }
}

private fun Modifier.edges() = layout { measurable, constraints ->
    val by = EDGE.roundToPx()
    val placed = measurable.measure(constraints.copy(minWidth = constraints.maxWidth + 2 * by, maxWidth = constraints.maxWidth + 2 * by))
    layout(constraints.maxWidth, placed.height) { placed.place(-by, 0) }
}

@Composable
private fun LazyGridItemScope.glide() = Modifier.animateItem(null, Prism.motion.move(), Prism.motion.fade())

@Composable
private fun Head(chosen: Chosen, s: Shown?, onSearch: () -> Unit) {
    val nav = LocalNav.current
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 18.dp, top = 12.dp, bottom = 8.dp).heightIn(min = 48.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        if (chosen.any) {
            Text(t("Selected: {count}", "count" to chosen.paths.size), Modifier.weight(1f).semantics { heading(); liveRegion = LiveRegionMode.Polite }, Prism.type.h2, maxLines = 2)
            val all = s != null && chosen.paths.size >= s.count
            if (!all) PrismButton(t("Select all"), { chosen.paths = s?.all.orEmpty().mapTo(LinkedHashSet()) { it.path } }, Modifier.testTag("files.all"), kind = ButtonKind.Ghost, small = true)
            IconButton("close", t("Cancel the selection"), { chosen.clear() }, filled = true, size = 44.dp)
        } else {
            Box(Modifier.weight(1f)) { UpTo(1.4f) { Text(t("Files"), Modifier.semantics { heading() }, Prism.type.h1) } }
            if (s != null && s.total > 0) IconButton("search", t("Search files"), onSearch, Modifier.testTag("files.search"), filled = true, size = 44.dp)
            SettingsButton()
        }
    }
}

@Composable
private fun SearchHead(value: String, onChange: (String) -> Unit, onClose: () -> Unit) {
    val focus = remember { FocusRequester() }
    var asked by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        // Only when it opens, not after every rotation.
        if (!asked) runCatching { focus.requestFocus() }
        asked = true
    }
    Row(Modifier.fillMaxWidth().padding(start = 8.dp, end = 16.dp, top = 12.dp, bottom = 8.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
        IconButton("arrow-left", t("Close the search"), onClose)
        SearchField(value, onChange, t("Search files"), Modifier.weight(1f).focusRequester(focus).testTag("files.query"))
    }
}

/** The way to the files by what they are, two beside each other; on a wide window all in one row. */
@Composable
private fun Kinds(kinds: List<Pair<String, Int>>, all: List<Category>, folders: Int) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val c = Prism.colors
    // The last one leads to the folders themselves.
    val tiles = kinds + (FOLDERS to folders)
    // What stands beside: its tile is marked.
    val entry = LocalEntry.current
    val open by remember(nav, entry) { derivedStateOf { nav.beside(entry)?.route?.let { if (it.name == "folder") FOLDERS else if (it.name == KIND) it["id"] else null } } }
    val names = tiles.map { (id, _) -> if (id == FOLDERS) t("Folders") else categoryName(all.firstOrNull { it.id == id }, id) }
    val narrow = LocalWindow.current.width == Width.Compact
    val scale = LocalDensity.current.fontScale
    BoxWithConstraints(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
        val room = maxWidth + GAP
        // Never so many that only the pictures are left; large letters need the whole width sooner.
        val least = 152.dp * scale.coerceIn(1f, 2f) + GAP
        val across = if (narrow) (if (scale > 1.25f) 1 else 2) else if (room / tiles.size >= least) tiles.size else (room / least).toInt().coerceIn(1, 4)
        // One size of letters for all of them: a long word gets smaller together with the others.
        val measurer = rememberTextMeasurer()
        val style = Prism.type.bodyStrong
        val wide = with(LocalDensity.current) { (room / across - GAP - 70.dp).toPx() }
        val size = remember(names, wide, style, scale) { listOf(1f, 0.96f, 0.92f, 0.88f).firstOrNull { k -> names.all { measurer.measure(it, style.copy(fontSize = style.fontSize * k), maxLines = 1).size.width <= wide } } ?: 0.88f }
        Column(verticalArrangement = Arrangement.spacedBy(GAP)) {
            for (line in tiles.indices.chunked(across)) Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(GAP)) {
                for (i in line) {
                    val (id, count) = tiles[i]
                    if (id == FOLDERS) KindTile(names[i], size, count, "folder", c.text2, open == id, Modifier.weight(1f).testTag("files.folders")) { settings?.downloadDir?.let { nav.open("folder", "path" to it) } }
                    else KindTile(names[i], size, count, all.firstOrNull { it.id == id }?.icon ?: "folder", c.tint(categoryTint(id)), open == id, Modifier.weight(1f).testTag("files.kind.$id")) { nav.open(KIND, "id" to id) }
                }
                repeat(across - line.size) { Spacer(Modifier.weight(1f)) }
            }
        }
    }
}

private val GAP = 8.dp

@Composable
private fun KindTile(name: String, size: Float, count: Int, icon: String, tint: Color, open: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        modifier.press(Radii.row, onClick = onClick).background(c.raised, Radii.row).background(if (open) c.accentSoft else Color.Transparent, Radii.row).border(1.dp, if (open) c.accentBorder else c.line, Radii.row).padding(10.dp).semantics(mergeDescendants = true) { selected = open },
        Arrangement.spacedBy(11.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.size(38.dp).background(tint.copy(alpha = 0.14f), Radii.small), Alignment.Center) { Icon(icon, null, size = 20.dp, tint = tint) }
        Column(Modifier.weight(1f)) {
            Text(name, style = Prism.type.bodyStrong.let { it.copy(fontSize = it.fontSize * size) }, maxLines = 1)
            Text("%,d".format(I18n.locale, count), style = Prism.type.small, color = c.text2, maxLines = 1)
        }
    }
}

/** After a new installation the system hides what the one before had downloaded. */
@Composable
private fun Older(library: Library) {
    val app = LocalApp.current
    val context = LocalContext.current
    var hidden by remember { mutableStateOf(app.asks.older && !Folders.hasAllFiles(context)) }
    LifecycleResumeEffect(Unit) {
        val now = app.asks.older && !Folders.hasAllFiles(context)
        if (hidden && !now) library.refresh()
        hidden = now
        onPauseOrDispose { }
    }
    if (hidden) ListRow(
        t("Older files in Download/Prism are hidden"), Modifier.testTag("files.older"), t("They are from an earlier installation. Allow access to all files to see them here."), "folder", detailLines = 3,
    ) { Folders.allFilesIntent(context)?.let { runCatching { context.startActivity(it) } } }
}

/** What Prism takes and what is left, on one line at the end; the rest is in Storage. */
@Composable
private fun Room(s: Storage, onClick: () -> Unit) = Row(
    Modifier.padding(horizontal = 20.dp, vertical = 12.dp).fillMaxWidth().press(Radii.row, onClick = onClick).background(Prism.colors.raised, Radii.row).border(1.dp, Prism.colors.line, Radii.row)
        .heightIn(min = 52.dp).padding(start = 14.dp, end = 12.dp).testTag("files.storage").semantics(mergeDescendants = true) {},
    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
) {
    Icon("hard-drive", null, size = 20.dp, tint = Prism.colors.text2)
    Text(t("Prism takes {size}", "size" to formatBytes(s.usedByPrism)) + " · " + t("{size} free", "size" to formatBytes(s.free)), Modifier.weight(1f), Prism.type.small, Prism.colors.text2, maxLines = 2)
    Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3)
}

/** The names of Prism's own categories are translated, those of the user stay as they are. */
internal fun categoryName(c: Category?, id: String): String = when {
    c == null -> id
    else -> displayName(c.name)
}

/** The heading over the files, and one button for how they stand: their order, and pictures or a list. */
@Composable
private fun Order(title: String, large: Boolean, look: FilesLook, library: Library) {
    var open by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 10.dp, top = if (large) 12.dp else 2.dp), verticalAlignment = Alignment.CenterVertically) {
        if (large) Text(title, Modifier.weight(1f).semantics { heading() }, Prism.type.h3) else Text(title, Modifier.weight(1f), Prism.type.small, Prism.colors.text2)
        Box {
            IconButton("sort-desc", t("Sort and layout"), { open = true }, Modifier.testTag("files.sort"), tint = Prism.colors.text2, iconSize = 20.dp)
            Menu(open, { open = false }) {
                for (x in FileSort.entries) MenuItem(t(x.label), { open = false; library.look { copy(sort = x) } }, selected = x == look.sort)
                MenuLine()
                MenuItem(t("Grid"), { open = false; library.look { copy(grid = true) } }, selected = look.grid)
                MenuItem(t("List"), { open = false; library.look { copy(grid = false) } }, selected = !look.grid)
            }
        }
    }
}

/** "12 MB · today 10:35" */
@Composable
internal fun fileLine(f: LibraryFile, long: Boolean = true): String {
    val categories by LocalApp.current.store.categories.collectAsStateWithLifecycle()
    // Of a folder it is worth more how much is in it.
    val inside by if (f.isFolder) produceState<Int?>(null, f.path, f.changedAt) { value = withContext(Dispatchers.IO) { File(f.path).list()?.count { !coming(it) } } } else remember { mutableStateOf(null) }
    return remember(f, long, categories, inside) {
        val folder = f.folder.substringAfterLast('/').takeIf { long && it.isNotEmpty() }
        // The folder of a category is told by the name people know from the buttons above.
        val place = folder?.let { d -> categories.firstOrNull { it.builtin && (it.saveDir?.substringAfterLast('/') ?: it.name) == d }?.let { t(it.name) } ?: shown(d) }
        listOfNotNull(inside?.let { if (it == 0) t("Empty") else t("{count} files", "count" to it) }, formatBytes(f.size).takeIf { !f.isFolder || f.size > 0uL }, formatDate(f.changedAt).inside(), place).joinToString(" · ")
    }
}

/** The same words as in a row and in Downloads: a time that says how long ago gets old while one looks at it. */
@Composable
private fun tileLine(f: LibraryFile): String = remember(f) { listOfNotNull(formatBytes(f.size).takeIf { !f.isFolder || f.size > 0uL }, formatDate(f.changedAt).inside()).joinToString("\n") }

@Composable
private fun Tile(f: LibraryFile, chosen: Chosen, modifier: Modifier, onClick: () -> Unit, onHold: () -> Unit) {
    val c = Prism.colors
    val on = f.path in chosen.paths
    val nav = LocalNav.current
    val name = shown(f.shownName)
    val line = tileLine(f)
    val shape = RoundedCornerShape(18.dp)
    Column(
        modifier.padding(6.dp).fillMaxWidth().press(shape, onLongClick = onHold, longLabel = t("Select"), onClick = onClick)
            .testTag("file.${f.name}").semantics(mergeDescendants = true) { contentDescription = "$name, ${line.replace(" · ", ", ")}"; if (chosen.any) selected = on },
    ) {
        Box {
            FileThumbnail(f.path, f.changedAt, rememberLength(f), Modifier.fillMaxWidth().aspectRatio(169 / 96f).then(if (on) Modifier.border(2.dp, c.accent, shape) else Modifier), shape, web = f.thumbnail, icon = f.icon, tint = f.tint)
            if (chosen.any) Mark(on, Modifier.align(Alignment.TopEnd).padding(8.dp))
        }
        Row(Modifier.padding(start = 6.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(if (f.title.isNullOrBlank()) middleTruncate(name, 34) else name, style = Prism.type.smallStrong, maxLines = 2)
                // With large letters or in a narrow column the time goes under the size.
                Text(line, style = Prism.type.caption, color = c.text3, maxLines = 2)
            }
            if (!chosen.any) IconButton("more", t("Options: {name}", "name" to name), { nav.open("file", "path" to f.path) }, tint = c.text3, size = 44.dp, iconSize = 18.dp)
        }
    }
}

@Composable
internal fun FileRow(f: LibraryFile, chosen: Chosen?, modifier: Modifier, onClick: () -> Unit, onHold: (() -> Unit)?, place: Boolean = true) {
    val nav = LocalNav.current
    val on = chosen != null && f.path in chosen.paths
    val name = shown(f.shownName)
    val line = fileLine(f, place)
    val choosing = chosen?.any == true
    ListRow(
        if (f.title.isNullOrBlank()) middleTruncate(name, 60) else name,
        modifier.testTag("file.${f.name}").semantics { contentDescription = "$name, ${line.replace(" · ", ", ")}"; if (choosing) selected = on },
        detail = line, detailLines = 2, selected = on,
        leading = {
            Box {
                if (f.isFolder) Box(Modifier.size(48.dp).background(Prism.colors.accentSoft, Radii.control), Alignment.Center) { Icon("folder", null, size = 22.dp, tint = Prism.colors.accent) }
                else FileThumbnail(f.path, f.changedAt, null, Modifier.size(48.dp), web = f.thumbnail, icon = f.icon, tint = f.tint)
            }
        },
        trailing = if (choosing) ({ Box(Modifier.size(48.dp), Alignment.Center) { CheckMark(if (on) ToggleableState.On else ToggleableState.Off) } }) else ({ IconButton("more", t("Options: {name}", "name" to name), { nav.open("file", "path" to f.path) }, tint = Prism.colors.text3, iconSize = 20.dp) }),
        onLongClick = onHold, onClick = onClick,
    )
}

/** The square of a choice, seen on any picture. */
@Composable
private fun Mark(on: Boolean, modifier: Modifier = Modifier) {
    val c = Prism.colors
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier.size(24.dp).background(if (on) c.accentSolid else Color.Black.copy(alpha = 0.45f), shape).border(1.5.dp, if (on) c.accentSolid else Color.White.copy(alpha = 0.9f), shape),
        Alignment.Center,
    ) { if (on) Icon("check", null, size = 16.dp, tint = c.onAccent) }
}

/** What can be done with the chosen files. */
@Composable
private fun ChosenBar(files: List<LibraryFile>, doer: FileDoer, onDone: () -> Unit) {
    val c = Prism.colors
    var menu by remember { mutableStateOf(false) }
    val can = remember(files) { doer.can(files) }
    fun run(a: FileAct) {
        doer.run(a, files)
        // The window of a new name can still be closed.
        if (a != FileAct.Rename) onDone()
    }
    val first = listOf(FileAct.Share, FileAct.Send, FileAct.Move, FileAct.Delete).filter { it in can }
    val rest = can.filter { it !in first }
    Row(
        Modifier.padding(horizontal = 16.dp).widthIn(max = 460.dp).fillMaxWidth().floats(Radii.bar).padding(6.dp).testTag("files.actions"),
        Arrangement.SpaceEvenly, Alignment.CenterVertically,
    ) {
        for (a in first) BarButton(
            a.icon, if (a == FileAct.Move) t("Move") else if (a == FileAct.Send) t("Prism Send") else t(a.label), { run(a) }, Modifier.testTag("files.act.${a.name}"), files.isNotEmpty(), a.danger, t(a.label),
        )
        if (rest.isNotEmpty()) Box {
            BarButton("more-vertical", t("More…"), { menu = true }, Modifier.testTag("files.act.more"), says = t("More"))
            Menu(menu, { menu = false }) { ActItems(rest) { menu = false; run(it) } }
        }
    }
}

@Composable
internal fun ActItems(acts: List<FileAct>, onRun: (FileAct) -> Unit) {
    var group = -1
    for (a in acts) {
        if (group >= 0 && a.group != group) MenuLine()
        group = a.group
        MenuItem(t(a.label), { onRun(a) }, a.icon, danger = a.danger)
    }
}

/** Conversions that run, wait or didn't work; with [under] only of files in that folder. A finished one is among the files. */
@Composable
internal fun Jobs(modifier: Modifier = Modifier, under: String? = null) {
    val app = LocalApp.current
    val jobs by app.store.mediaJobs.collectAsStateWithLifecycle()
    val shown = remember(jobs, under) { jobs.filter { it.state != MediaJobState.DONE && it.state != MediaJobState.CANCELLED && (under == null || it.inputs.any { f -> f.startsWith("$under/") }) } }
    if (shown.isEmpty()) return
    Card(modifier.testTag("files.jobs")) {
        shown.forEachIndexed { i, j ->
            if (i > 0) Line(16.dp)
            JobRow(j)
        }
    }
}

/** A result over the limit is made again, smaller: then the beam goes back, and this says why. */
internal fun tryWords(j: MediaJob): String? = if (j.attempt > 1u) t("Still too big, try {count}", "count" to j.attempt.toInt()) else null

@Composable
private fun JobRow(j: MediaJob) {
    val c = Prism.colors
    val failed = j.state == MediaJobState.FAILED
    val name = shown(middleTruncate(j.name, 48))
    val what = when {
        failed -> deed(j) + " · " + (j.problem?.tr() ?: t("Failed"))
        j.state == MediaJobState.QUEUED -> t("Waiting")
        j.op == "shrink" -> t("Making smaller")
        j.op == "zip" -> t("Packing into ZIP")
        j.op == "gif" -> t("Making a GIF")
        else -> t("Converting")
    }
    val share = j.progress?.let { if (it > 1.0) it / 100 else it }?.takeIf { !failed && j.state == MediaJobState.RUNNING }
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 10.dp, bottom = 10.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
            Text(name, style = Prism.type.bodyMedium, maxLines = 1)
            Text(listOfNotNull(what, tryWords(j).takeIf { !failed }, share?.let { formatPercent(it * 100) }).joinToString(" · "), style = Prism.type.small, color = if (failed) c.danger else c.text2, maxLines = 3)
            if (!failed) ProgressBeam(share?.toFloat(), c.accent, active = j.state != MediaJobState.QUEUED, label = name)
        }
        JobCross(j, name, !failed)
    }
}

/** Cancels a conversion that is [busy]; puts one away that is over. */
@Composable
internal fun JobCross(j: MediaJob, name: String, busy: Boolean) {
    val app = LocalApp.current
    IconButton("close", if (busy) t("Cancel: {name}", "name" to name) else t("Hide: {name}", "name" to name), { if (Crossed.first()) app.actions.close(j) }, Modifier.testTag("job.close"), iconSize = 18.dp)
}

/** When a job was closed its row leaves and the next one is under the finger: a second tap so soon was meant for the first. */
private object Crossed {
    private const val CALM = 350L
    private var at = -CALM

    /** Whether [time] is too soon after a cross. */
    fun soon(time: Long) = time - at < CALM

    fun first(): Boolean {
        val now = SystemClock.uptimeMillis()
        if (soon(now)) return false
        at = now
        return true
    }
}

/**
 * The same for all that stands around the crosses: without its last job the card goes, and what was
 * under it comes there. By the time of the touch itself, which can be handled later.
 */
internal fun Modifier.calmed() = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent(PointerEventPass.Initial).changes.forEach { if (Crossed.soon(it.uptimeMillis)) it.consume() }
    }
}

@Composable
private fun Waiting(grid: Boolean) = Column {
    if (grid) repeat(2) {
        Row(Modifier.padding(horizontal = 12.dp)) {
            repeat(2) {
                Column(Modifier.weight(1f).padding(6.dp), Arrangement.spacedBy(8.dp)) {
                    Skeleton(Modifier.fillMaxWidth().aspectRatio(169 / 96f), RoundedCornerShape(18.dp))
                    Skeleton(Modifier.fillMaxWidth(0.7f).height(12.dp))
                }
            }
        }
    }
    SkeletonRows(if (grid) 3 else 7)
}

/** The files of one folder: what a torrent or an archive brought. */
@Composable
fun FolderScreen(path: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val library = LocalLibrary
    val all by library.files.collectAsStateWithLifecycle()
    var again by remember { mutableStateOf(0) }
    val doer = rememberFileDoer(onRenamed = { _, _ -> again++ }, onDeleted = { again++ })
    // Also what isn't among the files of Prism, as in a torrent, comes back with Undo.
    val gone by library.bin.files.collectAsStateWithLifecycle()
    // `null` while it reads, an empty answer when it's gone.
    val read by produceState<Pair<Boolean, List<LibraryFile>>?>(null, path, all, again, gone) {
        value = withContext(Dispatchers.IO) {
            val dir = File(path)
            val inside = runCatching { app.canList(dir) }.getOrDefault(false)
            inside to if (inside) dir.listFiles().orEmpty().filter { !coming(it.name) }.map(::fromDisk).sortedWith(compareBy({ !it.isFolder }, { it.name.lowercase(I18n.locale) })) else emptyList()
        }
    }
    val list = remember(read, gone) { read?.let { (there, files) -> (there && !library.bin.has(path)) to library.bin.without(files) } }
    val root = app.store.settings.collectAsStateWithLifecycle().value?.downloadDir
    val name = if (path == root) t("Folders") else shown(File(path).name)
    LazyVerticalGrid(GridCells.Adaptive(320.dp), Modifier.fillMaxSize().calmed().testTag("folder"), contentPadding = filesSpace(sides = EDGE)) {
        line("header") { PageHeader(name) }
        line("jobs") { Jobs(Modifier.padding(horizontal = 20.dp, vertical = 6.dp), path) }
        val l = list
        when {
            l == null -> line("skeleton") { SkeletonRows(6) }
            !l.first -> line("gone") { EmptyState("folder", t("The folder isn't there any more."), action = t("Back"), onAction = { nav.back() }) }
            l.second.isEmpty() -> line("empty") { EmptyState("folder", t("The folder is empty.")) }
            else -> {
                line("where") { Text(shown(Folders.shown(path)), Modifier.padding(horizontal = 20.dp).padding(bottom = 8.dp), Prism.type.small, Prism.colors.text2) }
                items(l.second, { it.path }, contentType = { "row" }) { f -> FileRow(f, null, glide().edges(), { doer.open(f, l.second) }, null) }
            }
        }
        line("end") { Spacer(Modifier.width(1.dp).height(8.dp)) }
    }
}
