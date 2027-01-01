package app.prism.mobile.feature.tube

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.press
import app.prism.mobile.components.ready
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.TubeGenre
import app.prism.mobile.core.ffi.TubeOwnKind
import app.prism.mobile.core.ffi.TubeOwnPlaylist
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.core.ffi.TubeTarget
import app.prism.mobile.core.ffi.TubeWatched
import app.prism.mobile.core.ffi.tubeTarget
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.formatAgo
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatDuration
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** Music by mood and genre, each with the stripe of its colour. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun Genres(all: List<TubeGenre>, open: (TubeGenre) -> Unit) {
    val c = Prism.colors
    Column {
        ShelfTitle(t("Moods and genres"))
        FlowRow(Modifier.padding(horizontal = 20.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
            for (g in all) {
                val stripe = g.color?.let { Color(0xFF000000.toInt() or it.toInt()) } ?: c.tint("type-audio")
                Row(Modifier.press(Radii.control) { open(g) }.background(c.raised, Radii.control).heightIn(min = 48.dp).padding(end = 14.dp), Arrangement.spacedBy(11.dp), Alignment.CenterVertically) {
                    Box(Modifier.width(5.dp).heightIn(min = 48.dp).background(stripe))
                    Text(g.title.clean(), style = Prism.type.smallStrong, maxLines = 1)
                }
            }
        }
    }
}

/** The name of a playlist: the built-in ones are named by the app. */
@Composable
internal fun TubeOwnPlaylist.label(): String = when (kind) {
    TubeOwnKind.WATCH_LATER -> t("Watch later")
    TubeOwnKind.LIKED -> t("Liked")
    TubeOwnKind.OWN -> name.clean()
}

internal val TubeOwnKind.icon get() = when (this) {
    TubeOwnKind.WATCH_LATER -> "clock"
    TubeOwnKind.LIKED -> "star"
    TubeOwnKind.OWN -> "playlist"
}

@Composable
internal fun PlaylistsPart(state: LazyGridState, head: LazyGridScope.() -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    var naming by rememberSaveable { mutableStateOf(false) }
    val all = app.tube.playlists
    TubeGrid(state) {
        head()
        full("make") { SectionHeader(t("On this device"), action = { PrismButton(t("New playlist"), { naming = true }, kind = ButtonKind.Ghost, icon = "plus", small = true) }) }
        itemsIndexed(all, key = { _, p -> p.id }, contentType = { _, _ -> "own" }) { _, p -> OwnRow(p) { nav.open(OWN, "id" to p.id) } }
        if (all.none { it.kind == TubeOwnKind.OWN }) full("hint") {
            Text(t("Put videos and songs into your own playlists: open More at any of them and choose Save to playlist."), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), style = Prism.type.small, color = Prism.colors.text3)
        }
    }
    if (naming) NameDialog(t("New playlist"), "", t("Create"), { naming = false }) { name -> app.actions.run { it.tubeCreatePlaylist(name) } }
}

@Composable
private fun OwnRow(p: TubeOwnPlaylist, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        Modifier.fillMaxWidth().press(Radii.small, shrink = false, onClick = onClick).padding(horizontal = 20.dp, vertical = 8.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        if (p.thumbnails.isEmpty()) Box(Modifier.width(112.dp).heightIn(min = 63.dp).background(c.accentSoft, Radii.control), Alignment.Center) { Icon(p.kind.icon, null, size = 26.dp, tint = c.accent) }
        else StackPicture(p.thumbnails.first(), null, Modifier.width(112.dp))
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(p.label(), style = Prism.type.bodyStrong, maxLines = 2)
            Text(listOfNotNull(t("{count} videos", "count" to p.count.toInt(), count = p.count.toLong()), p.duration.toLong().takeIf { it > 0 }?.let { formatDuration(it) }).joinToString(" · "), style = Prism.type.small, color = c.text2)
        }
        Icon("chevron-right", null, size = 18.dp, tint = c.text3)
    }
}

/** A name for a playlist, new or changed. */
@Composable
internal fun NameDialog(title: String, start: String, confirm: String, onDismiss: () -> Unit, onName: (String) -> Unit) {
    var name by rememberSaveable { mutableStateOf(start) }
    ConfirmDialog(title, confirm, { name.trim().take(150).takeIf { it.isNotEmpty() }?.let(onName) }, onDismiss) {
        TextField(name, { name = it }, Modifier.ready(), label = t("Name"), hint = t("My playlist"))
    }
}

@Composable
internal fun HistoryPart(state: LazyGridState, go: Going, wide: Boolean, head: LazyGridScope.() -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    var search by rememberSaveable { mutableStateOf("") }
    val lib = app.tube
    // The last ones are known; a search looks through all of them.
    val found by produceState<List<TubeWatched>?>(null, search, lib.version) {
        if (search.isBlank()) {
            value = null
            return@produceState
        }
        delay(250)
        app.core.told { core -> value = core.tubeHistory(search.trim(), 0u, 300u) }
    }
    val list = if (app.later.pending == WATCHED) emptyList() else if (search.isBlank()) lib.history else found ?: lib.history?.filter { it.video.title.contains(search.trim(), true) }
    LaunchedEffect(list) { list?.let { l -> lib.knowIds(l.map { it.video.id }) } }
    val saves = app.store.settings.collectAsStateWithLifecycle().value?.mobile?.tube?.history != false
    TubeGrid(state) {
        head()
        if (list == null) {
            full("wait") { ClipSkeletons(5) }
            return@TubeGrid
        }
        if (list.isEmpty() && search.isBlank()) {
            full("none") {
                if (saves) EmptyState("history", t("Nothing watched yet"), detail = t("Videos you play show here. The history stays on this device."))
                else EmptyState("history", t("The history is off"), detail = t("Prism doesn't remember what you watch."), action = t("Settings")) { nav.open("settings", "at" to "mobile.tube.history") }
            }
            return@TubeGrid
        }
        full("search") {
            Row(Modifier.padding(start = 20.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
                SearchField(search, { search = it }, t("Search history"), Modifier.weight(1f))
                IconButton("trash", t("Clear the watch history"), { app.clearWatched() })
            }
        }
        if (list.isEmpty()) full("nothing") { EmptyState("search", t("Nothing found")) }
        itemsIndexed(list, key = { _, w -> w.video.id }, contentType = { _, _ -> "clip" }) { _, w ->
            val clip = remember(w) { Clip(w.video, formatAgo(w.watchedAt)) }
            if (wide) ClipCard(clip, { go.play(clip.video) }, { go.more(clip.video, from = "history") }, Modifier.padding(10.dp))
            else ClipRow(clip, { go.play(clip.video) }, { go.more(clip.video, from = "history") })
        }
    }
}

private const val WATCHED = "tube.history"

/** The watch history goes from the screens now, and for good when Undo isn't offered any more; what is kept of the videos goes with it. */
internal fun PrismApp.clearWatched() = later.run(WATCHED, t("The watch history is empty now")) {
    core.told { it.tubeClearHistory() }
    player.forgetWatched()
}

/** What was downloaded from YouTube. It works without a connection. */
@Composable
internal fun SavedPart(state: LazyGridState, go: Going, wide: Boolean, head: LazyGridScope.() -> Unit) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val items by app.store.items.collectAsStateWithLifecycle()
    val seen = app.tube.history
    val list by produceState<List<Pair<Item, TubeStored>>?>(null, items, seen) {
        val known = seen.orEmpty().associate { it.video.id to it.video }
        value = withContext(Dispatchers.Default) {
            items.all.filter { it.kind == ItemKind.VIDEO && it.status == Status.COMPLETED && !it.trashed }.sortedByDescending { it.finishedAt ?: it.addedAt }.mapNotNull { i ->
                val page = i.media?.pageUrl ?: i.url
                val at = tubeTarget(page) as? TubeTarget.Video ?: return@mapNotNull null
                i to (known[at.id] ?: TubeStored(at.id, i.title, null, null, i.media?.duration?.toLong()?.toUInt(), i.media?.thumbnail.orEmpty(), false))
            }
        }
        value?.let { l -> app.tube.knowIds(l.map { it.second.id }) }
    }
    val all = list
    TubeGrid(state) {
        head()
        when {
            all == null -> full("wait") { SkeletonRows(4) }
            all.isEmpty() -> full("none") { EmptyState("download", t("Nothing downloaded yet"), detail = t("What you download from Prism Tube plays here also without a connection.")) }
            else -> itemsIndexed(all, key = { _, (i, _) -> i.id }, contentType = { _, _ -> "clip" }) { _, (item, video) ->
                val clip = Clip(video, listOfNotNull(item.media?.quality, item.size?.let { formatBytes(it) }).joinToString(" · "))
                if (wide) ClipCard(clip, { go.play(clip.video) }, { nav.open("item", "id" to item.id) }, Modifier.padding(10.dp))
                else ClipRow(clip, { go.play(clip.video) }, { nav.open("item", "id" to item.id) })
            }
        }
    }
}
