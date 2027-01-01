package app.prism.mobile.feature.player

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.ambient
import app.prism.mobile.components.ambientHere
import app.prism.mobile.components.press
import app.prism.mobile.core.ffi.PlayQuality
import app.prism.mobile.core.ffi.PlayStream
import app.prism.mobile.core.ffi.Playback
import app.prism.mobile.core.tr
import app.prism.mobile.feature.files.FileKind
import app.prism.mobile.feature.files.FileThumbnail
import app.prism.mobile.feature.files.LocalLibrary
import app.prism.mobile.feature.files.canShow
import app.prism.mobile.feature.files.kind
import app.prism.mobile.feature.files.kindOf
import app.prism.mobile.feature.files.rememberShare
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab
import app.prism.mobile.nav.WholeWindow
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.io.File

/** A file as a track. */
fun fileTrack(path: String, title: String? = null, by: String? = null, seconds: Double? = null): Track {
    val name = File(path).name
    return Track(path, title?.takeIf { it.isNotBlank() } ?: name.substringBeforeLast('.').ifEmpty { name }, Source.File(path), by, null, seconds, music = kindOf(name) == FileKind.Music)
}

/** A video straight from its address, without the core: what a page in the browser plays itself. */
fun addressTrack(url: String, title: String? = null, headers: Map<String, String> = emptyMap(), page: Route? = null): Track {
    val uri = android.net.Uri.parse(url)
    val name = title?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment?.takeIf { it.isNotBlank() } ?: uri.host.orEmpty()
    val list = uri.path.orEmpty().endsWith(".m3u8", ignoreCase = true)
    return Track(url, name, Source.Online { _, _ ->
        Playback(
            id = url, title = name, live = false, duration = null,
            qualities = if (list) emptyList() else listOf(PlayQuality(0u, null, null, null, false, "", PlayStream(url, "", "", null, null, null), true)),
            preferred = 0u, sounds = emptyList(), hls = url.takeIf { list }, headers = headers, proxy = null, captions = emptyList(), caption = null, expiresAt = null, start = null,
        )
    }, by = uri.host, page = page)
}

internal enum class Wish { Play, Jump, GoOn, Wait, Leave }

/**
 * What the page of a file wants from the player that has [now] in its [queue]. A page that was just
 * opened plays its own file, also when another one of the same queue stands in the small player.
 * One that comes back ([opened]) leaves what plays: the user went on in the queue; after the
 * system ended the app it waits where it was, without a sound.
 */
internal fun wish(now: String?, queue: List<String>, path: String, opened: Boolean): Wish = when {
    opened -> if (now == null) Wish.Wait else Wish.Leave
    now == path -> Wish.GoOn
    path in queue -> Wish.Jump
    else -> Wish.Play
}

/**
 * The page of the player: the picture (or the cover) with what comes next under or beside it.
 * What to play: `path`, `id` of a finished download, or `url`; without them it shows what is
 * playing. `full` = only the full screen over another page.
 */
@Composable
fun PlayerScreen(route: Route) {
    val player = LocalPlayer
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state by player.state.collectAsStateWithLifecycle()
    var opened by rememberSaveable { mutableStateOf(false) }
    var asking by rememberSaveable { mutableStateOf(false) }
    var missing by rememberSaveable { mutableStateOf(false) }
    val id = route["id"]
    val url = route["url"]
    // Renamed or moved from this very page: it stays with the file.
    var file by rememberSaveable { mutableStateOf(route["path"]) }
    val changes by LocalLibrary.changed.collectAsStateWithLifecycle()
    val library = LocalLibrary
    LaunchedEffect(changes) { file?.let { library.now(it, changes) }?.let { file = it } }
    LaunchedEffect(route) {
        val path = file?.let { library.now(it) ?: it } ?: id?.let { app.store.items.value[it]?.path }
        // A video opened from the list is called there by its title, not by its file.
        val title = path?.let { p -> app.store.items.value.all.firstOrNull { it.path == p }?.media?.title }
        when {
            path != null && !app.canShow(path) -> missing = true
            path != null -> player.state.value.let { now ->
                val queue = now?.queue.orEmpty()
                when (wish(now?.track?.id, queue.map { it.id }, path, opened)) {
                    Wish.Play -> player.play(listOf(fileTrack(path, title)))
                    Wish.Jump -> player.jump(queue.indexOfFirst { it.id == path })
                    Wish.GoOn -> player.resume()
                    Wish.Wait -> player.play(listOf(fileTrack(path, title)), start = false)
                    Wish.Leave -> Unit
                }
            }
            id != null -> missing = true
            // Other apps can open this page with any address: nothing is loaded before a yes.
            url != null -> if (player.state.value?.track?.id != url) asking = url.startsWith("https://", true) || url.startsWith("http://", true)
        }
        opened = true
    }
    if (asking && url != null) return Ask(url, { nav.close(entry) }) {
        asking = false
        player.play(listOf(addressTrack(url)))
    }
    val s = state
    // What played was deleted here: back to where Undo and the other files are.
    var last by remember { mutableStateOf<String?>(null) }
    SideEffect { if (s != null) last = s.track.id }
    if (s == null && !missing && last?.let { library.now(it, changes) == null } == true) {
        LaunchedEffect(Unit) { nav.close(entry) }
        return Box(Modifier.fillMaxSize().background(Prism.colors.canvas))
    }
    Neighbours(player, s)
    if (s == null || missing) {
        // The full screen of something that ended has nothing to show.
        if (route["full"] != null) LaunchedEffect(Unit) { nav.close(entry) }
        if (opened) Nothing(missing) { nav.close(entry) }
        return
    }
    // From the notification: a video of Prism Tube has its own page.
    val own = s.track.page
    if (route.args.isEmpty() && own != null && nav.has(own.name)) {
        LaunchedEffect(own) { nav.replace(own) }
        return
    }
    // What can't play has nothing to go on with in the small player.
    DisposableEffect(player) { onDispose { if (entry.id !in nav.alive && player.state.value?.phase == Phase.Failed) player.stop() } }
    Page(player, s, route["full"], close = { nav.close(entry) })
}

/** A file opened from a download or a notification gets the other ones of its kind around it, as in Files. */
@Composable
private fun Neighbours(player: PrismPlayer, s: Playing?) {
    if (s == null || s.track.source !is Source.File || s.queue.size > 1) return
    val library = LocalLibrary
    val files by library.files.collectAsStateWithLifecycle()
    LaunchedEffect(library) { if (library.files.value == null) library.refresh() }
    LaunchedEffect(files, s.track.id) {
        val list = files.orEmpty().filter { !it.isFolder && it.kind == if (s.track.music) FileKind.Music else FileKind.Video }.sortedByDescending { it.changedAt }.take(1000)
        if (list.size > 1) player.around(list.map { fileTrack(it.path, it.title, seconds = it.duration) })
    }
}

@Composable
private fun Page(player: PrismPlayer, s: Playing, over: String?, close: () -> Unit) {
    val window = LocalWindow.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val activity = LocalActivity.current
    val turning = remember(activity) { activity?.let(Turning::of) }
    var full by rememberSaveable { mutableStateOf(over == "button") }
    val picture = s.picture
    val whole = picture && (full || over != null || window.low)
    // Turning the phone also builds this page anew; only when it is really left, the phone is free again.
    DisposableEffect(turning) { onDispose { if (nav.top.id != entry.id) turning?.freeWide() } }
    // Pressed before the first picture came, the button has to wait for its shape.
    var turn by rememberSaveable { mutableStateOf(over == "button") }
    fun leaveFull() {
        full = false
        turn = false
        if (window.low) turning?.tall() else turning?.freeWide()
        if (over != null && !window.low) close()
    }
    fun enterFull() {
        full = true
        turn = true
    }
    LaunchedEffect(turn, s.ratio) {
        val ratio = s.ratio
        if (!turn || ratio == null) return@LaunchedEffect
        turn = false
        if (ratio > 1.05f) turning?.wide()
    }
    if (over != null) {
        // Turned back upright, the page under it shows again.
        var wide by rememberSaveable { mutableStateOf(window.low) }
        LaunchedEffect(window.low) { if (window.low) wide = true else if (wide) close() }
    }
    // Only the full screen can be locked, and it can also end by turning the phone.
    LaunchedEffect(whole) { if (!whole) player.locked = false }
    if (whole) {
        WholeWindow()
        BackHandler(!player.locked) { leaveFull() }
        HideBars()
        PlayerView(Modifier.fillMaxSize(), full = true, onFull = { leaveFull() }, alone = true)
        return
    }
    DisposableEffect(player) { onDispose { player.locked = false } }
    val hinge = window.hinge
    when {
        window.tabletop && hinge != null -> Table(player, s, picture, hinge, close, { enterFull() })
        window.width != Width.Compact -> Beside(player, s, picture, close, { enterFull() })
        else -> Under(player, s, picture, close, { enterFull() })
    }
}

/** A phone: the picture at the top, the rest scrolls under it. */
@Composable
private fun Under(player: PrismPlayer, s: Playing, picture: Boolean, close: () -> Unit, full: () -> Unit) {
    val c = Prism.colors
    val safe = LocalSpace.current
    BoxWithConstraints(Modifier.fillMaxSize().ambient(c.canvas, c.ambient1, c.ambient2)) {
        val most = maxHeight * 0.6f
        Column(Modifier.fillMaxSize()) {
            if (picture || !s.track.music && s.phase == Phase.Loading || s.phase == Phase.Failed && !s.track.music) {
                WhiteSigns()
                Box(Modifier.fillMaxWidth().background(Color.Black).windowInsetsPadding(WindowInsets.statusBars)) {
                    PlayerView(Modifier.fillMaxWidth().heightIn(max = most).aspectRatio((s.ratio ?: (16 / 9f)).coerceAtLeast(this@BoxWithConstraints.maxWidth / most), matchHeightConstraintsFirst = false), onLeave = close, onFull = full, alone = true)
                }
                LazyColumn(Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(top = 18.dp, bottom = safe.calculateBottomPadding() + 16.dp)) {
                    item("title") { Title(s, Modifier.padding(horizontal = 20.dp)) }
                    queue(player, s)
                }
            } else LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = safe.calculateTopPadding(), bottom = safe.calculateBottomPadding() + 16.dp)) {
                item("music") { Music(player, s, close, Modifier.fillMaxWidth()) }
                queue(player, s)
            }
        }
    }
}

/** A tablet: the picture with its name on the left, the queue on the right (or on the other half of a book). */
@Composable
private fun Beside(player: PrismPlayer, s: Playing, picture: Boolean, close: () -> Unit, full: () -> Unit) {
    val window = LocalWindow.current
    val density = LocalDensity.current
    val left = if (window.book && window.hinge != null) with(density) { window.hinge.left.toDp() } else null
    val gap = if (window.book && window.hinge != null) with(density) { window.hinge.width().toDp() } else 0.dp
    BoxWithConstraints(Modifier.fillMaxSize().ambientHere().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.End + WindowInsetsSides.Top))) {
        // A tablet held upright has room for the list only under the picture.
        val two = left != null || maxWidth > maxHeight && maxWidth >= 720.dp && s.queue.size > 1
        val end = LocalSpace.current.calculateBottomPadding() + 12.dp
        Row(Modifier.fillMaxSize()) {
            Column(if (left != null) Modifier.width(left) else Modifier.weight(1.7f)) {
                val most = this@BoxWithConstraints.maxHeight * if (two) 0.78f else 0.6f
                if (picture || !s.track.music && (s.phase == Phase.Loading || s.phase == Phase.Failed)) {
                    PlayerView(
                        Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp).fillMaxWidth().heightIn(max = most)
                            .then(if (two) Modifier.aspectRatio((s.ratio ?: (16 / 9f)).coerceAtLeast(1.2f)) else Modifier.height(minOf(most, this@BoxWithConstraints.maxWidth / (s.ratio ?: (16 / 9f)).coerceAtLeast(1f)))),
                        onLeave = close, onFull = full, alone = true,
                    )
                    LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(top = 16.dp, bottom = end)) {
                        item("title") { Title(s, Modifier.padding(horizontal = 20.dp)) }
                        if (!two) queue(player, s)
                    }
                } else LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = end)) {
                    item("music") { Music(player, s, close, Modifier.fillMaxWidth()) }
                    if (!two) queue(player, s)
                }
            }
            if (two) {
                Spacer(Modifier.width(gap))
                LazyColumn(Modifier.weight(1f).fillMaxHeight(), contentPadding = PaddingValues(top = 8.dp, bottom = end)) { queue(player, s) }
            }
        }
    }
}

/** Half folded on a table: the picture stands above the fold, everything to press lies under it. */
@Composable
private fun Table(player: PrismPlayer, s: Playing, picture: Boolean, hinge: android.graphics.Rect, close: () -> Unit, full: () -> Unit) {
    val top = with(LocalDensity.current) { hinge.top.toDp() }
    val gap = with(LocalDensity.current) { hinge.height().toDp() }
    WhiteSigns()
    Column(Modifier.fillMaxSize().background(Prism.colors.canvas)) {
        Box(Modifier.fillMaxWidth().height(top).background(Color.Black).windowInsetsPadding(WindowInsets.statusBars)) {
            PlayerView(Modifier.fillMaxSize(), onLeave = close, onFull = full, alone = true, bare = true)
            if (picture) CaptionLayer(player, s.running, big = true, lift = 0.dp)
        }
        Spacer(Modifier.height(gap))
        LazyColumn(Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(top = 8.dp, bottom = LocalSpace.current.calculateBottomPadding() + 12.dp)) {
            item("panel") { Panel(player, s, close, Modifier.fillMaxWidth(), full = full.takeIf { picture }) }
            queue(player, s)
        }
    }
}

/** The name, where it is from and what can be done with it. */
@Composable
private fun Title(s: Playing, modifier: Modifier = Modifier) {
    val c = Prism.colors
    val nav = LocalNav.current
    val share = rememberShare()
    val file = s.file
    Column(modifier, Arrangement.spacedBy(6.dp)) {
        Text(shown(s.track.title), Modifier.semantics { heading() }, Prism.type.h2, maxLines = 3)
        val second = listOfNotNull(s.track.by?.let(::shown), if (s.length > 0 && !s.live) clock(s.length) else null, s.shown.takeIf { s.hasPicture }).joinToString(" · ")
        if (second.isNotEmpty()) Text(second, style = Prism.type.small, color = c.text2, maxLines = 2)
        if (file != null) Row(Modifier.padding(top = 8.dp), Arrangement.spacedBy(8.dp)) {
            PrismButton(t("Share"), { share(listOf(file)) }, kind = ButtonKind.Secondary, small = true, icon = "upload")
            PrismButton(t("File…"), { nav.open("file", "path" to file) }, kind = ButtonKind.Secondary, small = true, icon = "more")
        }
        s.chapters.takeIf { it.size > 1 }?.let { chapters ->
            val player = LocalPlayer
            val at by rememberPosition(player, s.running, 1000)
            val now = chapters.lastOrNull { it.start * 1000L <= at }
            if (now != null) Text(t("Chapter: {name}", "name" to shown(now.title)), style = Prism.type.small, color = c.text2, maxLines = 1)
        }
    }
}

private fun LazyListScope.queue(player: PrismPlayer, s: Playing) {
    if (s.queue.size < 2) return
    val files = s.track.source is Source.File && !s.track.music
    item("queue") {
        Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 22.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(if (files) t("More on this device") else t("Queue"), Modifier.weight(1f).semantics { heading() }, Prism.type.h3)
            Text("${s.at + 1} / ${s.queue.size}", style = Prism.type.small, color = Prism.colors.text2)
        }
    }
    itemsIndexed(s.queue, key = { i, x -> "$i:${x.id}" }, contentType = { _, x -> x.music }) { i, track -> QueueRow(track, i == s.at, { player.jump(i) }) }
}

@Composable
internal fun QueueRow(track: Track, now: Boolean, onClick: () -> Unit, trailing: @Composable (() -> Unit)? = null) {
    val c = Prism.colors
    val playing = t("Now playing")
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 10.dp).press(Radii.row, shrink = false) { if (!now) onClick() }.background(if (now) c.accentSoft else Color.Transparent).padding(horizontal = 10.dp, vertical = 7.dp).semantics { if (now) stateDescription = playing },
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Cover(track, if (track.music) 48.dp else 112.dp, if (track.music) 48.dp else 63.dp)
        Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
            Text(shown(track.called), style = Prism.type.bodyStrong, color = if (now) c.accent else c.text, maxLines = 2)
            val second = listOfNotNull(track.by?.let(::shown), track.seconds?.takeIf { it > 0 && track.music }?.let { clock((it * 1000).toLong()) }).joinToString(" · ")
            if (second.isNotEmpty()) Text(second, style = Prism.type.small, color = c.text2, maxLines = 1)
        }
        trailing?.invoke()
    }
}

@Composable
internal fun Cover(track: Track, width: androidx.compose.ui.unit.Dp, height: androidx.compose.ui.unit.Dp, modifier: Modifier = Modifier) {
    val file = (track.source as? Source.File)?.path
    val shape = RoundedCornerShape(13.dp)
    val badge = track.seconds?.takeIf { it > 0 && !track.music }?.let { clock((it * 1000).toLong()) }
    if (track.picture == null && file != null) FileThumbnail(file, 0, badge, modifier.size(width, height), shape)
    else Thumbnail(track.picture, if (track.music) "music" else "video", if (track.music) "type-audio" else "type-video", modifier, width, height, shape, badge)
}

/** Music has its cover instead of a picture, and its controls stand still. */
@Composable
private fun Music(player: PrismPlayer, s: Playing, close: () -> Unit, modifier: Modifier) = Column(modifier, horizontalAlignment = Alignment.CenterHorizontally) {
    DisposableEffect(player) {
        player.views++
        onDispose { player.views-- }
    }
    Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 14.dp, top = 12.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton("arrow-left", t("Back"), close, Modifier.testTag("player.leave"), filled = true, size = 44.dp)
        Spacer(Modifier.weight(1f))
        IconButton("options", t("Player options"), LocalNav.current.let { nav -> { nav.open("player.options") } }, Modifier.testTag("player.options"), filled = true, size = 44.dp)
    }
    BoxWithConstraints(Modifier.padding(horizontal = 32.dp, vertical = 8.dp)) {
        val side = minOf(maxWidth, 320.dp)
        val file = s.file
        if (s.track.picture == null && file != null) FileThumbnail(file, 0, null, Modifier.size(side), RoundedCornerShape(28.dp))
        else Thumbnail(s.track.picture, "music", "type-audio", width = side, height = side, shape = RoundedCornerShape(28.dp))
    }
    Panel(player, s, null, Modifier.fillMaxWidth().testTag("player"), names = true)
}

/** The controls outside of the picture: for music, and under the fold. */
@Composable
private fun Panel(player: PrismPlayer, s: Playing, close: (() -> Unit)?, modifier: Modifier, names: Boolean = true, full: (() -> Unit)? = null) = Column(modifier.padding(horizontal = 24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
    val c = Prism.colors
    if (names) Column(Modifier.fillMaxWidth().padding(vertical = 10.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Text(shown(s.track.title), Modifier.semantics { heading() }, Prism.type.h2, maxLines = 2, align = TextAlign.Center)
        val problem = s.problem?.takeIf { s.phase == Phase.Failed }
        if (problem != null) {
            Text(problem.text.tr(), style = Prism.type.body, color = c.danger, align = TextAlign.Center)
            Ways(player, s, Modifier.padding(top = 6.dp))
        } else s.track.by?.let { Text(shown(it), style = Prism.type.body, color = c.text2, maxLines = 1) }
    }
    if (!s.live) {
        SeekBar(player, s, Modifier.fillMaxWidth().widthIn(max = 560.dp), over = false)
        Row(Modifier.fillMaxWidth().widthIn(max = 560.dp), verticalAlignment = Alignment.CenterVertically) {
            Clock(player, s, c.text2, end = false)
            Spacer(Modifier.weight(1f))
            Clock(player, s, c.text2, end = true)
        }
    }
    Row(Modifier.padding(vertical = 8.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        if (s.track.music && s.queue.size > 1) IconButton("shuffle", t("Shuffle"), { player.shuffle(!s.shuffled) }, selected = s.shuffled, tint = if (s.shuffled) c.accent else c.text2)
        else IconButton("skip-back", t("{count} seconds back", "count" to player.skipSeconds), { player.skip(-player.skipSeconds) }, enabled = !s.live)
        IconButton("track-previous", t("Previous"), player::previous, size = 52.dp, iconSize = 28.dp)
        PlayButton(player, s, 68.dp, color = c.accentSolid, ink = c.onAccent)
        IconButton("track-next", t("Next"), player::next, size = 52.dp, iconSize = 28.dp, enabled = s.hasNext)
        if (s.track.music && s.queue.size > 1) IconButton(
            if (s.repeat == Repeat.One) "repeat-one" else "repeat", repeatName(s.repeat), { player.repeat(Repeat.entries[(s.repeat.ordinal + 1) % 3]) }, selected = s.repeat != Repeat.Off, tint = if (s.repeat != Repeat.Off) c.accent else c.text2,
        )
        else IconButton("skip-forward", t("{count} seconds forward", "count" to player.skipSeconds), { player.skip(player.skipSeconds) }, enabled = !s.live)
    }
    if (close != null || full != null) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        val nav = LocalNav.current
        if (close != null) IconButton("arrow-left", t("Back"), close)
        IconButton("options", t("Player options"), { nav.open("player.options") })
        if (full != null) IconButton("full-screen", t("Full screen"), full)
    }
}

@Composable
internal fun repeatName(r: Repeat): String = when (r) {
    Repeat.Off -> t("Repeat: off")
    Repeat.All -> t("Repeat: all")
    Repeat.One -> t("Repeat: this one")
}

@Composable
private fun Nothing(missing: Boolean, close: () -> Unit) {
    val nav = LocalNav.current
    Column(Modifier.fillMaxSize().background(Prism.colors.canvas).windowInsetsPadding(WindowInsets.safeDrawing).testTag("player")) {
        IconButton("arrow-left", t("Back"), close, Modifier.padding(6.dp))
        if (missing) EmptyState("video", t("The file isn’t there any more."), action = t("Files"), onAction = { nav.open(Tab.Files) })
        else EmptyState("video", t("Nothing is playing"), detail = t("Choose a video or a song in Files."), action = t("Files"), onAction = { nav.open(Tab.Files) })
    }
}

@Composable
private fun Ask(url: String, close: () -> Unit, play: () -> Unit) = Column(Modifier.fillMaxSize().background(Prism.colors.canvas).windowInsetsPadding(WindowInsets.safeDrawing).testTag("player")) {
    IconButton("arrow-left", t("Back"), close, Modifier.padding(6.dp))
    EmptyState("video", t("Play a video from {site}?", "site" to shown(android.net.Uri.parse(url).host.orEmpty())), detail = shown(url).take(300), action = t("Play"), onAction = play)
}
