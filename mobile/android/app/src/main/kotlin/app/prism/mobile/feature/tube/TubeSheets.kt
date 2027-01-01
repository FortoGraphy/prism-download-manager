package app.prism.mobile.feature.tube

import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.core.ffi.TubeOwnKind
import app.prism.mobile.core.ffi.tubeAddress
import app.prism.mobile.feature.player.LocalPlayer
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism

/** Everything a video or a song in a list can do. */
@Composable
internal fun ActionsSheet(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val player = LocalPlayer
    val context = LocalContext.current
    val go = rememberGoing()
    val v = remember(route) { route.video() }
    val live = route["live"] != null
    val lib = app.tube
    val mark = lib.marks[v.id]
    val playing by player.state.collectAsStateWithLifecycle()
    LaunchedEffect(v.id) { lib.knowIds(listOf(v.id)) }
    fun close() = nav.close(entry)
    SheetBody(t("Video").takeIf { !v.music } ?: t("Song"), { close() }) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp), Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Cover(pictureOf(v), if (v.music) "music" else "play", if (v.music) Modifier.width(60.dp).aspectRatio(1f) else Modifier.width(112.dp).aspectRatio(16 / 9f), tint = if (v.music) "type-audio" else "type-video")
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(v.title.clean(), style = Prism.type.bodyStrong, maxLines = 3)
                v.channelName?.let { Text(it.clean(), style = Prism.type.small, color = Prism.colors.text2, maxLines = 1) }
            }
        }
        Divider(20.dp)
        if (playing != null && playing?.track?.id != v.id) {
            ListRow(t("Play next"), icon = "track-next", onClick = {
                player.addNext(app.clipTrack(v, alone = false))
                close()
                app.messages.toast(t("Plays next"))
            })
            ListRow(t("Add to queue"), icon = "list", onClick = {
                player.add(app.clipTrack(v, alone = false))
                close()
                app.messages.toast(t("Added to the queue"))
            })
        }
        if (!live) {
            // Somebody with the sound may still want the picture, or a better one.
            val here = mark?.downloaded == true && mark.itemId != null
            if (here) ListRow(t("Show the download"), icon = "status-completed", onClick = { nav.replace(Route("item", "id" to mark?.itemId)) })
            ListRow(if (here) t("Download in another quality") else t("Download"), icon = "download", onClick = { nav.replace(Route("add", "url" to tubeAddress(v.id))) })
        }
        ListRow(t("Save to playlist"), icon = "playlist", onClick = { nav.replace(v.route(SAVE)) })
        lib.playlists.firstOrNull { it.kind == TubeOwnKind.WATCH_LATER }?.let { later ->
            ListRow(t("Watch later"), icon = "clock", onClick = {
                close()
                app.actions.run { core ->
                    core.tubeAddToPlaylist(later.id, listOf(v), null)
                    app.scope.launchMain { app.messages.toast(t("Saved to Watch later")) }
                }
            })
        }
        if (!v.music && !live) ListRow(if (mark?.watched == true) t("Mark as not watched") else t("Mark as watched"), icon = "eye", onClick = {
            close()
            app.actions.run { it.tubeSetWatched(v, mark?.watched != true) }
        })
        if (v.channelId != null) ListRow(if (v.music) t("Go to the artist") else t("Go to the channel"), icon = "user", onClick = {
            close()
            if (v.music) nav.open(ARTIST, "id" to v.channelId, "name" to v.channelName) else go.channel(v.channelId!!, v.channelName)
        })
        ListRow(t("Share"), icon = "share", onClick = {
            close()
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, tubeAddress(v.id)).putExtra(Intent.EXTRA_SUBJECT, v.title)
            runCatching { context.startActivity(Intent.createChooser(send, null)) }
        })
        if (route["list"] == "history") ListRow(t("Remove from the history"), icon = "trash", danger = true, onClick = {
            close()
            app.actions.run { it.tubeForgetVideo(v.id) }
        })
    }
}

/** Own playlists with a tick at those the video is in. */
@Composable
internal fun SaveSheet(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val v = remember(route) { route.video() }
    val lib = app.tube
    var inside by remember { mutableStateOf<Set<String>>(emptySet()) }
    var naming by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(lib.version) { app.core.told { core -> inside = core.tubePlaylistsWith(v.id).toSet() } }
    SheetBody(t("Save to playlist"), { nav.close(entry) }, footer = { PrismButton(t("Done"), { nav.close(entry) }, Modifier.fillMaxWidth()) }) {
        for (p in lib.playlists) {
            val on = p.id in inside
            ListRow(p.label(), icon = p.kind.icon, detail = t("{count} videos", "count" to p.count.toInt(), count = p.count.toLong()), onToggle = { to ->
                inside = if (to) inside + p.id else inside - p.id
                app.actions.run { core ->
                    when {
                        p.kind == TubeOwnKind.LIKED -> core.tubeSetLiked(v, to)
                        to -> core.tubeAddToPlaylist(p.id, listOf(v), null)
                        else -> core.tubeRemoveFromPlaylist(p.id, listOf(v.id))
                    }
                }
            }, on = on)
        }
        Row(Modifier.padding(horizontal = 12.dp, vertical = 4.dp)) { PrismButton(t("New playlist"), { naming = true }, kind = ButtonKind.Ghost, icon = "plus") }
    }
    if (naming) NameDialog(t("New playlist"), "", t("Create"), { naming = false }) { name ->
        app.actions.run { core ->
            val made = core.tubeCreatePlaylist(name)
            core.tubeAddToPlaylist(made.id, listOf(v), null)
        }
    }
}
