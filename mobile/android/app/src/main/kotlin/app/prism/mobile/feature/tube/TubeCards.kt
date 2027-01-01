package app.prism.mobile.feature.tube

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.core.ffi.TubeChannel
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeMark
import app.prism.mobile.core.ffi.TubeMusicRef
import app.prism.mobile.core.ffi.TubePlaylist
import app.prism.mobile.core.ffi.TubePlaylistKind
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.core.ffi.TubeVideo
import app.prism.mobile.feature.player.LocalPlayer
import app.prism.mobile.format.formatClock
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade

private val PICTURE = RoundedCornerShape(14.dp)

/** A picture from YouTube that fills its place, [other] when it is gone; until one is here an icon. */
@Composable
internal fun Cover(model: String?, icon: String, modifier: Modifier, shape: Shape = PICTURE, tint: String = "type-video", other: String? = null, content: @Composable BoxScope.() -> Unit = {}) {
    val c = Prism.colors
    val colour = c.tint(tint)
    var loaded by remember(model) { mutableStateOf(false) }
    Box(modifier.clip(shape).background(colour.copy(alpha = 0.12f)).border(1.dp, c.line, shape), Alignment.Center) {
        if (!loaded) Icon(icon, null, size = 26.dp, tint = colour.copy(alpha = 0.7f))
        if (!model.isNullOrBlank()) {
            val context = LocalContext.current
            var gone by remember(model) { mutableStateOf(false) }
            val request = remember(model, gone) { ImageRequest.Builder(context).data(if (gone) other else model).crossfade(140).build() }
            AsyncImage(request, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, onSuccess = { loaded = true }, onError = { if (other != null) gone = true })
        }
        content()
    }
}

@Composable
private fun Tag(text: String, modifier: Modifier, color: Color = Color.Black.copy(alpha = 0.74f), icon: String? = null) {
    Row(modifier.background(color, RoundedCornerShape(7.dp)).padding(horizontal = 6.dp, vertical = 2.dp), Arrangement.spacedBy(3.dp), Alignment.CenterVertically) {
        if (icon != null) Icon(icon, null, size = 13.dp, tint = Color.White)
        if (text.isNotEmpty()) Text(text, style = Prism.type.caption, color = Color.White, maxLines = 1)
    }
}

/** What stands over the picture of a video: its length, "Live", what was seen and whether it is here. */
@Composable
private fun BoxScope.Marks(clip: Clip, mark: TubeMark?) {
    val c = Prism.colors
    val length = clip.video.duration?.toInt() ?: mark?.duration?.toInt() ?: 0
    when {
        clip.live -> Tag(t("Live"), Modifier.align(Alignment.BottomEnd).padding(6.dp), Color(0xE6D5304A))
        clip.upcoming -> Tag(t("Soon"), Modifier.align(Alignment.BottomEnd).padding(6.dp))
        length > 0 -> Tag(formatClock(length.toDouble()), Modifier.align(Alignment.BottomEnd).padding(start = 6.dp, end = 6.dp, bottom = if (mark != null && mark.position > 0u) 9.dp else 6.dp))
    }
    if (mark?.downloaded == true) Tag("", Modifier.align(Alignment.TopStart).padding(6.dp).semantics { contentDescription = t("Downloaded") }, icon = "download")
    val at = if (mark == null) 0f else if (mark.watched) 1f else if (length > 0) (mark.position.toFloat() / length).coerceIn(0f, 1f) else 0f
    if (at > 0.01f) Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(4.dp).background(Color.White.copy(alpha = 0.28f))) {
        Box(Modifier.fillMaxWidth(at).height(4.dp).background(c.accentSolid))
    }
}

@Composable
internal fun VideoPicture(clip: Clip, modifier: Modifier, large: Boolean = false, shape: Shape = PICTURE) {
    val mark = LocalApp.current.tube.marks[clip.id]
    Cover(if (large) clip.large ?: pictureOf(clip.video) else pictureOf(clip.video), "play", modifier, shape, other = pictureOf(clip.id)) { Marks(clip, mark) }
}

/** What plays right now: its row says so. */
@Composable
internal fun isPlaying(id: String): Boolean {
    val s by LocalPlayer.state.collectAsStateWithLifecycle()
    return s?.track?.id == id
}

/** A video in a list of a phone: its picture on the left. [by] off: all of them are of one channel. */
@Composable
internal fun ClipRow(clip: Clip, onClick: () -> Unit, onMore: (() -> Unit)?, modifier: Modifier = Modifier, by: Boolean = true, trailing: (@Composable () -> Unit)? = null) {
    if (clip.video.music) return SongRow(clip, onClick, onMore, modifier, trailing)
    val c = Prism.colors
    Row(
        modifier.fillMaxWidth().press(Radii.small, shrink = false, onLongClick = onMore, longLabel = t("More"), onClick = onClick).padding(start = 20.dp, top = 8.dp, bottom = 8.dp, end = 4.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        VideoPicture(clip, Modifier.width(128.dp).aspectRatio(16 / 9f))
        Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
            Text(clip.video.title.clean(), style = Prism.type.bodyStrong, color = if (isPlaying(clip.id)) c.accent else c.text, maxLines = 2)
            listOfNotNull(clip.video.channelName?.clean()?.takeIf { by }, clip.detail).joinToString(" · ").takeIf { it.isNotEmpty() }?.let { Text(it, style = Prism.type.small, color = c.text2, maxLines = 2) }
        }
        if (trailing != null) trailing() else if (onMore != null) IconButton("more-vertical", t("More"), onMore, iconSize = 20.dp, size = 36.dp)
    }
}

/** A video as a card: the first one on a phone, all of them on a wide window. */
@Composable
internal fun ClipCard(clip: Clip, onClick: () -> Unit, onMore: () -> Unit, modifier: Modifier = Modifier, big: Boolean = false) {
    val c = Prism.colors
    Column(modifier.fillMaxWidth().press(Radii.card, shrink = false, onLongClick = onMore, longLabel = t("More"), onClick = onClick).semantics(mergeDescendants = true) {}) {
        VideoPicture(clip, Modifier.fillMaxWidth().aspectRatio(16 / 9f), large = true, shape = Radii.card)
        // Room under the words, or the round corner of the card cuts the first letter.
        Row(Modifier.padding(top = 10.dp, start = 4.dp, bottom = 10.dp), Arrangement.spacedBy(4.dp)) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
                Text(clip.video.title.clean(), style = if (big) Prism.type.h3 else Prism.type.bodyStrong, color = if (isPlaying(clip.id)) c.accent else c.text, maxLines = 2)
                listOfNotNull(clip.video.channelName?.clean(), clip.detail).joinToString(" · ").takeIf { it.isNotEmpty() }?.let { Text(it, style = Prism.type.small, color = c.text2, maxLines = 2) }
            }
            IconButton("more-vertical", t("More"), onMore, iconSize = 20.dp, size = 40.dp)
        }
    }
}

/** A song: a square cover, the artist under the name. */
@Composable
internal fun SongRow(clip: Clip, onClick: () -> Unit, onMore: (() -> Unit)?, modifier: Modifier = Modifier, trailing: (@Composable () -> Unit)? = null, number: Int? = null) {
    val c = Prism.colors
    val on = isPlaying(clip.id)
    val mark = LocalApp.current.tube.marks[clip.id]
    Row(
        modifier.fillMaxWidth().press(Radii.small, shrink = false, onLongClick = onMore, longLabel = t("More"), onClick = onClick).padding(start = 20.dp, top = 6.dp, bottom = 6.dp, end = 4.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        if (number != null) Text("$number", Modifier.width(24.dp), style = Prism.type.small, color = if (on) c.accent else c.text3, align = TextAlign.Center)
        Cover(pictureOf(clip.video), "music", Modifier.size(52.dp), RoundedCornerShape(12.dp), "type-audio") {
            if (on) Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.5f)), Alignment.Center) { Icon("sound", null, size = 22.dp, tint = Color.White) }
        }
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(clip.video.title.clean(), style = Prism.type.bodyStrong, color = if (on) c.accent else c.text, maxLines = 1)
            val length = clip.video.duration?.let { formatClock(it.toDouble()) }?.ifEmpty { null }
            Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                if (mark?.downloaded == true) Icon("status-completed", t("Downloaded"), size = 14.dp, tint = c.success)
                Text(listOfNotNull(clip.video.channelName?.clean(), length).joinToString(" · "), style = Prism.type.small, color = c.text2, maxLines = 1)
            }
        }
        if (trailing != null) trailing() else if (onMore != null) IconButton("more-vertical", t("More"), onMore, iconSize = 20.dp, size = 36.dp)
    }
}

@Composable
internal fun Avatar(model: String?, name: String, size: Dp, modifier: Modifier = Modifier) {
    val c = Prism.colors
    var loaded by remember(model) { mutableStateOf(false) }
    Box(modifier.size(size).clip(CircleShape).background(c.accentSoft).border(1.dp, c.line, CircleShape), Alignment.Center) {
        if (!loaded) Text(name.clean().take(1).uppercase(), style = if (size > 50.dp) Prism.type.h2 else Prism.type.bodyStrong, color = c.accent, maxLines = 1)
        if (!model.isNullOrBlank()) AsyncImage(model, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, onSuccess = { loaded = true })
    }
}

/** Subscribe, or that it is so; a second tap takes it back, with Undo. [main]: the one thing to do on its page. */
@Composable
internal fun SubscribeButton(id: String, name: String, avatar: String?, modifier: Modifier = Modifier, main: Boolean = false) {
    val app = LocalApp.current
    val on = app.tube.isSubscribed(id)
    PrismButton(
        if (on) t("Subscribed") else t("Subscribe"),
        {
            if (on) app.actions.run { core ->
                core.tubeUnsubscribe(id)
                app.scope.launchMain { app.messages.undo(t("Unsubscribed: {name}", "name" to name.clean())) { app.actions.run { it.tubeSubscribe(id, name, avatar) } } }
            } else app.actions.run { it.tubeSubscribe(id, name, avatar) }
        },
        modifier, kind = if (on) ButtonKind.Ghost else if (main) ButtonKind.Primary else ButtonKind.Secondary, icon = if (on) "check" else null, small = true,
    )
}

@Composable
internal fun ChannelRow(ch: TubeChannel, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val c = Prism.colors
    Row(
        modifier.fillMaxWidth().press(Radii.small, shrink = false, onClick = onClick).padding(start = 20.dp, end = 16.dp, top = 8.dp, bottom = 8.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Avatar(ch.avatar?.small, ch.name, 60.dp)
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(ch.name.clean(), style = Prism.type.bodyStrong, maxLines = 2)
            listOfNotNull(ch.subscribersText, ch.handle).firstOrNull()?.let { Text(it.clean(), style = Prism.type.small, color = c.text2, maxLines = 1) }
        }
        SubscribeButton(ch.id, ch.name, ch.avatar?.small)
    }
}

/** Under the picture of a playlist, edges of the videos behind it. */
@Composable
internal fun StackPicture(model: String?, count: String?, modifier: Modifier, music: Boolean = false) {
    val c = Prism.colors
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth(0.84f).height(4.dp).background(c.line2, RoundedCornerShape(topStart = 8.dp, topEnd = 8.dp)))
        Spacer(Modifier.height(2.dp))
        Cover(model, "playlist", Modifier.fillMaxWidth().aspectRatio(16 / 9f), tint = if (music) "type-audio" else "type-video") {
            if (!count.isNullOrBlank()) Tag(count, Modifier.align(Alignment.BottomEnd).padding(6.dp), icon = "playlist")
        }
    }
}

@Composable
internal fun PlaylistRow(p: TubePlaylist, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val c = Prism.colors
    Row(
        modifier.fillMaxWidth().press(Radii.small, shrink = false, onClick = onClick).padding(horizontal = 20.dp, vertical = 8.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        StackPicture(p.thumbnail.small, p.countText ?: p.count?.toString(), Modifier.width(128.dp))
        Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
            Text(p.title.clean(), style = Prism.type.bodyStrong, maxLines = 2)
            Text(listOfNotNull(if (p.kind == TubePlaylistKind.MIX) t("Mix") else t("Playlist"), p.channel?.name?.clean()).joinToString(" · "), style = Prism.type.small, color = c.text2, maxLines = 1)
        }
    }
}

/** A cover with a name under it: albums, artists, playlists of music. */
@Composable
internal fun SquareCard(title: String, detail: String?, picture: String?, onClick: () -> Unit, round: Boolean = false, width: Dp = 148.dp) {
    val c = Prism.colors
    // Room under the words, or the round corner of the card cuts the first letter.
    Column(Modifier.width(width).press(Radii.control, onClick = onClick).semantics(mergeDescendants = true) {}.padding(bottom = 8.dp), horizontalAlignment = if (round) Alignment.CenterHorizontally else Alignment.Start) {
        Cover(picture, if (round) "user" else "music", Modifier.size(width), if (round) CircleShape else RoundedCornerShape(18.dp), "type-audio")
        Text(title.clean(), Modifier.padding(top = 8.dp, start = 2.dp), style = Prism.type.bodyStrong, maxLines = 2, align = if (round) TextAlign.Center else null)
        if (!detail.isNullOrBlank()) Text(detail.clean(), Modifier.padding(start = 2.dp, top = 1.dp), style = Prism.type.small, color = c.text2, maxLines = 1)
    }
}

internal fun List<TubeMusicRef>.names(): String = joinToString(", ") { it.name.clean() }

/** One row of a list, by its kind. [list] are the songs around it: they play after it. */
@Composable
internal fun ItemRow(item: TubeItem, go: Going, modifier: Modifier = Modifier, wide: Boolean = false, by: Boolean = true, list: () -> List<TubeStored> = { emptyList() }) {
    when (item) {
        is TubeItem.Video -> {
            val clip = remember(item) { item.v1.clip() }
            if (wide) ClipCard(clip, { go.play(clip.video, list()) }, { go.more(clip.video, clip.live) }, modifier)
            else ClipRow(clip, { go.play(clip.video, list()) }, { go.more(clip.video, clip.live) }, modifier, by)
        }
        is TubeItem.Song -> {
            val clip = remember(item) { item.v1.clip() }
            SongRow(clip, { go.play(clip.video, list()) }, { go.more(clip.video) }, modifier)
        }
        is TubeItem.Channel -> ChannelRow(item.v1, { go.channel(item.v1.id, item.v1.name) }, modifier)
        is TubeItem.Playlist -> PlaylistRow(item.v1, { go.open(item) }, modifier)
        is TubeItem.Album -> MusicRow(item.v1.title, listOfNotNull(item.v1.typeText, item.v1.artists.names().ifEmpty { null }, item.v1.year).joinToString(" · "), item.v1.thumbnail.small, false, { go.open(item) }, modifier)
        is TubeItem.Artist -> MusicRow(item.v1.name, item.v1.audienceText, item.v1.thumbnail.small, true, { go.open(item) }, modifier)
    }
}

@Composable
private fun MusicRow(title: String, detail: String?, picture: String, round: Boolean, onClick: () -> Unit, modifier: Modifier) {
    Row(
        modifier.fillMaxWidth().press(Radii.small, shrink = false, onClick = onClick).padding(horizontal = 20.dp, vertical = 6.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Cover(picture, if (round) "user" else "music", Modifier.size(60.dp), if (round) CircleShape else RoundedCornerShape(13.dp), "type-audio")
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(title.clean(), style = Prism.type.bodyStrong, maxLines = 2)
            if (!detail.isNullOrBlank()) Text(detail.clean(), style = Prism.type.small, color = Prism.colors.text2, maxLines = 1)
        }
        Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3)
    }
}

/** A row of cards that goes to the side. */
@Composable
internal fun ShelfRow(all: List<TubeItem>, go: Going, modifier: Modifier = Modifier) {
    // YouTube repeats things in a shelf, and two rows with one key end the app.
    val items = remember(all) { all.distinctBy { it.key } }
    val songs = remember(items) { items.mapNotNull { (it as? TubeItem.Song)?.v1?.stored() } }
    // Songs stand in columns of four, as in a chart; the rest are cards.
    if (songs.size > items.size / 2) {
        LazyRow(modifier.toEdges().fillMaxWidth(), contentPadding = PaddingValues(start = sideRoom(), end = 16.dp + sideRoom())) {
            items(items.filterIsInstance<TubeItem.Song>().chunked(4), key = { it.first().v1.id }) { column ->
                Column(Modifier.width(320.dp)) {
                    for (s in column) {
                        val clip = remember(s) { s.v1.clip() }
                        SongRow(clip, { go.play(clip.video, songs) }, { go.more(clip.video) })
                    }
                }
            }
        }
        return
    }
    LazyRow(modifier.toEdges().fillMaxWidth(), contentPadding = PaddingValues(horizontal = 20.dp + sideRoom()), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        items(items, key = { it.key }) { ShelfCard(it, go) }
    }
}

@Composable
private fun ShelfCard(item: TubeItem, go: Going) {
    when (item) {
        is TubeItem.Video -> {
            val clip = remember(item) { item.v1.clip() }
            SideCard(clip, { go.play(clip.video) }, { go.more(clip.video, clip.live) })
        }
        is TubeItem.Song -> SquareCard(item.v1.title, item.v1.artists.names(), item.v1.thumbnail.large, { go.play(item.v1.stored()) })
        is TubeItem.Album -> SquareCard(item.v1.title, item.v1.artists.names().ifEmpty { item.v1.year }, item.v1.thumbnail.large, { go.open(item) })
        is TubeItem.Artist -> SquareCard(item.v1.name, item.v1.audienceText, item.v1.thumbnail.large, { go.open(item) }, round = true)
        is TubeItem.Channel -> SquareCard(item.v1.name, item.v1.subscribersText, item.v1.avatar?.large, { go.channel(item.v1.id, item.v1.name) }, round = true)
        is TubeItem.Playlist -> SquareCard(item.v1.title, item.v1.channel?.name ?: item.v1.countText, item.v1.thumbnail.large, { go.open(item) })
    }
}

/** A video in a shelf. */
@Composable
internal fun SideCard(clip: Clip, onClick: () -> Unit, onMore: () -> Unit) {
    val c = Prism.colors
    Column(Modifier.width(224.dp).press(Radii.control, onLongClick = onMore, longLabel = t("More"), onClick = onClick).semantics(mergeDescendants = true) {}.padding(bottom = 8.dp)) {
        VideoPicture(clip, Modifier.fillMaxWidth().aspectRatio(16 / 9f), large = true, shape = RoundedCornerShape(18.dp))
        Text(clip.video.title.clean(), Modifier.padding(top = 8.dp, start = 2.dp), style = Prism.type.bodyStrong, color = if (isPlaying(clip.id)) c.accent else c.text, maxLines = 2)
        listOfNotNull(clip.video.channelName?.clean(), clip.detail).firstOrNull()?.let { Text(it, Modifier.padding(start = 2.dp, top = 1.dp), style = Prism.type.small, color = c.text2, maxLines = 1) }
    }
}

/** A short video: a tall picture with its name over it. */
@Composable
internal fun ShortCard(clip: Clip, onClick: () -> Unit, onMore: () -> Unit, modifier: Modifier) {
    val dark = Color.Black
    Box(modifier.aspectRatio(9 / 16f).press(Radii.card, onLongClick = onMore, longLabel = t("More"), onClick = onClick).semantics(mergeDescendants = true) {}) {
        Cover(pictureOf(clip.id), "play", Modifier.fillMaxSize(), Radii.card, other = clip.video.thumbnail.ifBlank { null })
        Column(
            Modifier.align(Alignment.BottomStart).fillMaxWidth().clip(Radii.card).background(Brush.verticalGradient(0f to dark.copy(alpha = 0f), 0.55f to dark.copy(alpha = 0.6f), 1f to dark.copy(alpha = 0.8f)))
                .padding(start = 12.dp, end = 12.dp, top = 34.dp, bottom = 12.dp),
            Arrangement.spacedBy(2.dp),
        ) {
            Text(clip.video.title.clean(), style = Prism.type.smallStrong, color = Color.White, maxLines = 2)
            clip.detail?.substringBefore(" · ")?.let { Text(it, style = Prism.type.caption, color = Color.White.copy(alpha = 0.75f), maxLines = 1) }
        }
    }
}

@Composable
internal fun ShortsRow(shorts: List<TubeVideo>, go: Going) {
    LazyRow(Modifier.toEdges().fillMaxWidth().padding(vertical = 8.dp), contentPadding = PaddingValues(horizontal = 20.dp + sideRoom()), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        items(shorts, key = { it.id }) { v ->
            val clip = remember(v) { v.clip() }
            ShortCard(clip, { go.play(clip.video) }, { go.more(clip.video) }, Modifier.width(138.dp))
        }
    }
}

/** The shape of a shelf that is still on its way. */
@Composable
internal fun ShelfSkeleton() {
    Column(Modifier.fillMaxWidth().padding(top = 14.dp), Arrangement.spacedBy(12.dp)) {
        Skeleton(Modifier.padding(horizontal = 20.dp).size(150.dp, 18.dp))
        Row(Modifier.padding(start = 20.dp), Arrangement.spacedBy(14.dp)) {
            repeat(2) {
                Column(Modifier.width(224.dp), Arrangement.spacedBy(8.dp)) {
                    Skeleton(Modifier.fillMaxWidth().aspectRatio(16 / 9f), RoundedCornerShape(18.dp))
                    Skeleton(Modifier.size(170.dp, 14.dp))
                    Skeleton(Modifier.size(110.dp, 12.dp))
                }
            }
        }
    }
}

@Composable
internal fun ClipSkeletons(count: Int) {
    Column {
        repeat(count) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Skeleton(Modifier.width(128.dp).aspectRatio(16 / 9f), PICTURE)
                Column(Modifier.weight(1f), Arrangement.spacedBy(8.dp)) {
                    Skeleton(Modifier.fillMaxWidth(0.95f).height(14.dp))
                    Skeleton(Modifier.fillMaxWidth(0.6f).height(14.dp))
                    Skeleton(Modifier.fillMaxWidth(0.4f).height(12.dp))
                }
            }
        }
    }
}

/** Text in a quiet card, for the notices of Prism Tube. */
@Composable
internal fun QuietCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val c = Prism.colors
    Column(modifier.padding(horizontal = 20.dp).fillMaxWidth().background(c.raised, Radii.card).border(1.dp, c.line, Radii.card).padding(16.dp), Arrangement.spacedBy(10.dp), content = content)
}
