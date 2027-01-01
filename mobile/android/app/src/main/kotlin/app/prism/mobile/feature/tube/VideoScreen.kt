package app.prism.mobile.feature.tube

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.ItemKind
import app.prism.mobile.core.ffi.TubeComment
import app.prism.mobile.core.ffi.TubeComments
import app.prism.mobile.core.ffi.TubeItem
import app.prism.mobile.core.ffi.TubeKind
import app.prism.mobile.core.ffi.TubeOwnKind
import app.prism.mobile.core.ffi.TubePlayability
import app.prism.mobile.core.ffi.TubeSortChoice
import app.prism.mobile.core.ffi.TubeStored
import app.prism.mobile.core.ffi.TubeVideoPage
import app.prism.mobile.core.ffi.tubeAddress
import app.prism.mobile.feature.downloads.BeginButton
import app.prism.mobile.feature.player.Chapter
import app.prism.mobile.feature.player.LocalPlayer
import app.prism.mobile.feature.player.PlayerView
import app.prism.mobile.feature.player.Track
import app.prism.mobile.feature.player.WhiteSigns
import app.prism.mobile.feature.player.player
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.formatDate
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout

/** Comments of a video: one list, answers open under the one they belong to. */
internal class Talk(private val app: PrismApp, private val scope: kotlinx.coroutines.CoroutineScope, token: String) {
    var list by mutableStateOf<List<TubeComment>>(emptyList())
        private set
    var next by mutableStateOf<String?>(null)
        private set
    var count by mutableStateOf<ULong?>(null)
        private set
    var sorts by mutableStateOf<List<TubeSortChoice>>(emptyList())
        private set
    var busy by mutableStateOf(false)
        private set
    var problem by mutableStateOf<Problem?>(null)
        private set

    /** Answers by the comment, with the token of more of them. */
    val replies = mutableStateMapOf<String, Pair<List<TubeComment>, String?>>()
    val opening = mutableStateMapOf<String, Boolean>()
    private var last = token

    init {
        load(token, true)
    }

    private fun load(token: String, anew: Boolean) {
        if (busy) return
        busy = true
        problem = null
        last = token
        scope.launch {
            try {
                val page: TubeComments = withTimeout(30_000) { app.core.call { it.tubeComments(token) } }
                list = if (anew) page.comments.distinctBy { it.id } else (list + page.comments).distinctBy { it.id }
                next = page.next
                page.count?.let { count = it }
                if (page.sorts.isNotEmpty()) sorts = page.sorts
            } catch (e: TimeoutCancellationException) {
                problem = Problem.of(e)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                problem = Problem.of(e)
            } finally {
                busy = false
            }
        }
    }

    fun more() = next?.let { load(it, false) } ?: Unit
    fun again() = load(last, list.isEmpty())
    fun sort(by: TubeSortChoice) {
        sorts = sorts.map { it.copy(selected = it.token == by.token) }
        load(by.token, true)
    }

    fun toggle(c: TubeComment) {
        if (c.id in replies) {
            replies.remove(c.id)
            return
        }
        moreReplies(c.id, c.replies ?: return)
    }

    fun moreReplies(id: String, token: String) {
        if (opening[id] == true) return
        opening[id] = true
        scope.launch {
            try {
                val page = withTimeout(30_000) { app.core.call { it.tubeComments(token) } }
                val before = replies[id]?.first.orEmpty()
                replies[id] = (before + page.comments).distinctBy { it.id } to page.next
            } catch (e: TimeoutCancellationException) {
                app.messages.problem(Problem.of(e))
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                app.messages.problem(Problem.of(e))
            } finally {
                opening.remove(id)
            }
        }
    }
}

internal class VideoModel(private val app: PrismApp, first: TubeStored) : ViewModel() {
    var video by mutableStateOf(first)
        private set

    /** The player showed the video of this page: when it goes on to another one, so does the page. */
    var follows = false
    var talk by mutableStateOf<Talk?>(null)
        private set
    var ask by mutableStateOf(page(first.id))
        private set

    private fun page(id: String) = Ask(viewModelScope) { VideoPages.of(app, id).also { app.tube.know(it.related) } }.also { a ->
        val known = VideoPages.get(id)
        if (known != null) a.value = known else a.start()
    }

    init {
        app.tube.knowIds(listOf(first.id))
    }

    fun show(v: TubeStored) {
        if (v.id == video.id) return
        video = v
        talk = null
        ask = page(v.id)
        app.tube.knowIds(listOf(v.id))
    }

    fun talk() {
        val token = ask.value?.comments ?: return
        if (talk == null) talk = Talk(app, viewModelScope, token)
    }
}

/** What is known of the video: from the list it was opened from, then from its page. */
private fun VideoModel.known(): TubeStored = ask.value?.let { p ->
    TubeStored(p.id, p.title.ifBlank { video.title }, p.channel?.id ?: video.channelId, p.channel?.name ?: video.channelName, p.duration ?: video.duration, video.thumbnail.ifBlank { p.thumbnail.small }, video.music)
} ?: video

internal val EMPTY_LINES = Regex("""\s*\n\s*""")

private enum class Below { Next, Queue, Comments }

/**
 * A video: it starts to play at once, under it what it is, what can be done with it, and what
 * goes on: next videos, the queue, comments. Leaving the page only makes the player small.
 */
@Composable
internal fun VideoScreen(route: Route) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val player = LocalPlayer
    val model = viewModel { VideoModel(app, route.video()) }
    val playing by player.state.collectAsStateWithLifecycle()
    val v = model.video
    var begun by rememberSaveable { mutableStateOf(false) }
    var alive by remember { mutableStateOf(false) }

    fun play(from: Int? = null, start: Boolean = true) = player.play(listOf(app.clipTrack(model.known())), from = from, start = start)

    LaunchedEffect(Unit) {
        val from = route["start"]?.toIntOrNull()
        // Opened again after the system ended the app: it waits, without a sound.
        if (player.state.value?.track?.id != v.id && (!begun || player.state.value == null)) play(from.takeIf { !begun }, start = !begun)
        begun = true
        alive = true
    }
    val now = playing?.track
    LaunchedEffect(now?.id, alive) {
        if (!alive || now == null) return@LaunchedEffect
        if (now.id == v.id) model.follows = true
        else if (model.follows) now.page?.takeIf { it.name == VIDEO }?.let { model.show(it.video()) }
    }
    // Another page covers this one: it stays with its video. The full screen of the player doesn't count.
    DisposableEffect(Unit) { onDispose { if (nav.top.route.name != "player") model.follows = false } }

    val page = model.ask.value
    val here = now?.id == model.video.id
    LaunchedEffect(page?.id, here) {
        if (page != null && here) player.named(app.clipTrack(model.known()))
        if (page != null && here) player.chapters(page.id, page.chapters.map { Chapter(it.start.toInt(), it.title.clean()) })
    }
    val picture: @Composable (Modifier) -> Unit = { m ->
        if (here) PlayerView(m, onLeave = { nav.close(entry) })
        else Poster(model.known(), page, m, onBack = { nav.close(entry) }) { play() }
    }
    val window = LocalWindow.current
    if (window.width == Width.Expanded || window.low && window.width != Width.Compact) Wide(model, page, here, picture) { play(it) }
    else Tall(model, page, here, picture) { play(it) }
}

/** A phone: the picture stays at the top, the rest goes under it. */
@Composable
private fun Tall(model: VideoModel, page: TubeVideoPage?, here: Boolean, picture: @Composable (Modifier) -> Unit, seek: (Int) -> Unit) {
    val c = Prism.colors
    val safe = LocalSpace.current
    var below by rememberSaveable { mutableStateOf(Below.Next) }
    val compact = LocalWindow.current.width == Width.Compact
    WhiteSigns()
    Column(Modifier.fillMaxSize().background(c.canvas)) {
        Box(Modifier.fillMaxWidth().background(Color.Black).then(if (compact) Modifier.windowInsetsPadding(WindowInsets.statusBars) else Modifier.padding(top = safe.calculateTopPadding()))) {
            picture(Modifier.fillMaxWidth().aspectRatio(16 / 9f))
        }
        val state = rememberLazyListState()
        val end by remember { derivedStateOf { state.layoutInfo.let { i -> i.totalItemsCount > 3 && (i.visibleItemsInfo.lastOrNull()?.index ?: 0) >= i.totalItemsCount - 4 } } }
        LaunchedEffect(end, below) { if (end && below == Below.Comments) model.talk?.more() }
        val go = rememberGoing()
        Box(Modifier.weight(1f).fillMaxWidth()) {
            LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(bottom = safe.calculateBottomPadding() + 16.dp)) {
                about(model, page, here, seek)
                item("switch") { Switch(model, below) { below = it } }
                under(model, page, below, go, here, seek)
            }
        }
    }
}

/** A wide window: the video with its description on the left, what comes next on the right. */
@Composable
private fun Wide(model: VideoModel, page: TubeVideoPage?, here: Boolean, picture: @Composable (Modifier) -> Unit, seek: (Int) -> Unit) {
    var below by rememberSaveable { mutableStateOf(Below.Next) }
    val go = rememberGoing()
    val space = LocalSpace.current
    val under = PaddingValues(bottom = space.calculateBottomPadding() + 12.dp)
    Row(Modifier.fillMaxSize().background(Prism.colors.canvas).padding(top = space.calculateTopPadding(), end = space.calculateEndPadding(LocalLayoutDirection.current)).padding(start = 12.dp, end = 12.dp, top = 12.dp), Arrangement.spacedBy(8.dp)) {
        LazyColumn(Modifier.weight(1.7f).fillMaxHeight(), contentPadding = under) {
            item("picture") {
                Box(Modifier.fillMaxWidth().background(Color.Black, Radii.card).border(1.dp, Prism.colors.line, Radii.card)) {
                    picture(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(Radii.card))
                }
            }
            about(model, page, here, seek)
        }
        val state = rememberLazyListState()
        val end by remember { derivedStateOf { state.layoutInfo.let { i -> i.totalItemsCount > 3 && (i.visibleItemsInfo.lastOrNull()?.index ?: 0) >= i.totalItemsCount - 4 } } }
        LaunchedEffect(end, below) { if (end && below == Below.Comments) model.talk?.more() }
        LazyColumn(Modifier.weight(1f).fillMaxHeight(), state, contentPadding = under) {
            item("switch") { Switch(model, below) { below = it } }
            under(model, page, below, go, here, seek)
        }
    }
}

/** What stands in place of the player while something else plays, or nothing does. */
@Composable
private fun Poster(v: TubeStored, page: TubeVideoPage?, modifier: Modifier, onBack: () -> Unit, onPlay: () -> Unit) {
    val can = page?.playability ?: TubePlayability.PLAYABLE
    Box(modifier.background(Color.Black).testTag("tube.poster"), Alignment.Center) {
        Cover(page?.thumbnail?.large ?: pictureOf(v), "play", Modifier.fillMaxSize(), androidx.compose.ui.graphics.RectangleShape)
        Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.35f)))
        if (can == TubePlayability.PLAYABLE || can == TubePlayability.UNKNOWN) {
            val label = t("Play")
            Box(Modifier.size(68.dp).testTag("tube.play").press(CircleShape, onClick = onPlay).background(Color.Black.copy(alpha = 0.55f), CircleShape).border(1.dp, Color.White.copy(alpha = 0.2f), CircleShape).semantics { contentDescription = label }, Alignment.Center) {
                Icon("play", null, size = 30.dp, tint = Color.White)
            }
        } else Text(reason(page!!), Modifier.padding(horizontal = 40.dp), style = Prism.type.bodyMedium, color = Color.White, align = TextAlign.Center)
        IconButton("arrow-left", t("Back"), onBack, Modifier.align(Alignment.TopStart).padding(4.dp), tint = Color.White)
    }
}

@Composable
private fun reason(p: TubeVideoPage): String = when (p.playability) {
    TubePlayability.NOT_STARTED -> p.startsAt?.let { t("Starts {when}", "when" to formatDate(it)) } ?: t("It hasn't started yet")
    TubePlayability.AGE_RESTRICTED -> t("The video is only for signed-in adults, so Prism can't get it.")
    TubePlayability.PRIVATE -> t("The video is private.")
    else -> p.playabilityReason?.clean()?.ifEmpty { null } ?: t("This video can't be played here.")
}

private fun LazyListScope.about(model: VideoModel, page: TubeVideoPage?, here: Boolean, seek: (Int) -> Unit) {
    item("title") {
        val c = Prism.colors
        val v = model.known()
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 16.dp), Arrangement.spacedBy(6.dp)) {
            if (v.title.isBlank()) Skeleton(Modifier.fillMaxWidth(0.8f).height(24.dp)) else Text(v.title.clean(), style = Prism.type.h2, maxLines = 4)
            val line = page?.let { p -> listOfNotNull(p.viewsText, p.publishedText, p.likesText?.let { t("{count} likes", "count" to it, count = p.likes?.toLong() ?: 5) }) }
            if (line != null) Text(line.joinToString(" · "), style = Prism.type.small, color = c.text2, maxLines = 2)
            else if (model.ask.busy) Skeleton(Modifier.size(180.dp, 14.dp))
        }
    }
    val problem = model.ask.problem
    if (problem != null) item("failed") {
        val via by LocalApp.current.monitors.via.collectAsStateWithLifecycle()
        LaunchedEffect(via) { if (via != Via.None && model.ask.problem != null) model.ask.again() }
        if (via == Via.None) OfflineLine(Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
        else {
            val page = tubeAddress(model.known().id)
            ErrorLine(problem.online(page), Modifier.padding(horizontal = 20.dp, vertical = 12.dp), rememberFix(url = page) { model.ask.again() })
        }
    }
    item("actions") { Actions(model, page) }
    if (problem == null || model.known().channelName != null) item("channel") { Channel(model, page) }
    val words = page?.description?.trim().orEmpty()
    if (page != null && (words.isNotEmpty() || page.chapters.isNotEmpty())) item("words") { Words(page, words, here, seek) }
}

@Composable
private fun Channel(model: VideoModel, page: TubeVideoPage?) {
    val v = model.known()
    val go = rememberGoing()
    val id = v.channelId
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 20.dp, top = 6.dp, bottom = 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).press(Radii.control, enabled = id != null, shrink = false) { go.channel(id!!, v.channelName) }.padding(8.dp),
            Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
        ) {
            Avatar(page?.channel?.avatar?.small, v.channelName.orEmpty(), 44.dp)
            Column(Modifier.weight(1f)) {
                Text(v.channelName.clean().ifEmpty { t("Channel") }, style = Prism.type.bodyStrong, maxLines = 1)
                page?.channel?.subscribersText?.let { Text(it, style = Prism.type.small, color = Prism.colors.text2, maxLines = 1) }
            }
        }
        if (id != null) SubscribeButton(id, v.channelName.orEmpty(), page?.channel?.avatar?.small)
    }
}

/** Download first, then the quiet ones beside it. */
@Composable
private fun Actions(model: VideoModel, page: TubeVideoPage?) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val context = LocalContext.current
    val go = rememberGoing()
    val v = model.known()
    val mark = app.tube.marks[v.id]
    val items by app.store.items.collectAsStateWithLifecycle()
    // The mark comes a moment later than the download itself.
    val item = mark?.itemId?.let { items[it] }?.takeIf { !it.trashed } ?: remember(items, v.id) { items.all.lastOrNull { it.kind == ItemKind.VIDEO && !it.trashed && it.url.contains(v.id) } }
    val live = page?.kind == TubeKind.LIVE || page?.kind == TubeKind.UPCOMING
    val lib = app.tube
    val liked = remember(lib.version, v.id) { mutableStateOf<Boolean?>(null) }
    LaunchedEffect(lib.version, v.id) { app.core.told { core -> liked.value = core.tubePlaylistsWith(v.id).any { p -> lib.playlists.any { it.id == p && it.kind == TubeOwnKind.LIKED } } } }
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 14.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        // A live stream can't be saved here, so nothing pretends it can.
        if (!live) BeginButton(item, false, { go.download(v) }, Modifier.testTag("tube.download"))
        Quiet(if (liked.value == true) "star-filled" else "star", if (liked.value == true) t("Liked") else t("Like"), on = liked.value == true) {
            val to = liked.value != true
            liked.value = to
            app.actions.run { it.tubeSetLiked(v, to) }
        }
        Quiet("playlist", t("Save to playlist")) { nav.open(v.route(SAVE)) }
        Quiet("share", t("Share")) {
            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, tubeAddress(v.id)).putExtra(Intent.EXTRA_SUBJECT, v.title)
            runCatching { context.startActivity(Intent.createChooser(send, null)) }
        }
        Quiet("more", t("More")) { go.more(v, live) }
    }
}

@Composable
private fun Quiet(icon: String, label: String, on: Boolean = false, onClick: () -> Unit) = IconButton(icon, label, onClick, selected = on, filled = true, size = 48.dp, iconSize = 21.dp)

/** The description, a few lines until it is tapped, and the chapters. */
@Composable
private fun Words(page: TubeVideoPage, words: String, here: Boolean, seek: (Int) -> Unit) {
    val c = Prism.colors
    val player = LocalPlayer
    var open by rememberSaveable(page.id) { mutableStateOf(false) }
    val jump = { s: Int -> if (here) player.seek(s * 1000L) else seek(s) }
    Column(Modifier.padding(horizontal = 20.dp, vertical = 6.dp).fillMaxWidth().background(c.raised, Radii.card).border(1.dp, c.line, Radii.card)) {
        if (page.chapters.isNotEmpty()) Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(start = 14.dp, end = 14.dp, top = 14.dp), Arrangement.spacedBy(8.dp)) {
            for (ch in page.chapters) Row(
                Modifier.press(Radii.control) { jump(ch.start.toInt()) }.background(c.control, Radii.control).defaultMinSize(minHeight = 44.dp).padding(horizontal = 12.dp),
                Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
            ) {
                Text(formatClock(ch.start.toDouble()).ifEmpty { "0:00" }, style = Prism.type.smallStrong, color = c.accent, maxLines = 1)
                Text(ch.title.clean(), style = Prism.type.small, maxLines = 1)
            }
        }
        if (words.isNotEmpty()) {
            // Closed, it shows words and not the empty lines between them.
            Rich(if (open) words else words.replace(EMPTY_LINES, "\n"), Modifier.fillMaxWidth().padding(16.dp), maxLines = if (open) Int.MAX_VALUE else 3, onSeek = jump, onClick = { open = !open })
            if (words.length > 160 || words.count { it == '\n' } > 2) PrismButton(if (open) t("Show less") else t("Show more"), { open = !open }, Modifier.padding(start = 2.dp, bottom = 4.dp), ButtonKind.Ghost, small = true)
        } else Spacer(Modifier.height(14.dp))
    }
}

@Composable
private fun Switch(model: VideoModel, now: Below, pick: (Below) -> Unit) {
    val s by LocalPlayer.state.collectAsStateWithLifecycle()
    val queue = (s?.queue?.size ?: 0) > 1
    LaunchedEffect(queue) { if (!queue && now == Below.Queue) pick(Below.Next) }
    LaunchedEffect(now, model.ask.value) { if (now == Below.Comments) model.talk() }
    if (model.ask.problem != null && !queue) return
    val list = buildList {
        add(Below.Next to t("Next (videos)"))
        if (queue) add(Below.Queue to t("Queue"))
        add(Below.Comments to t("Comments"))
    }
    SegmentedControl(list, now, pick, Modifier.padding(horizontal = 20.dp, vertical = 12.dp))
}

private fun LazyListScope.under(model: VideoModel, page: TubeVideoPage?, below: Below, go: Going, here: Boolean, seek: (Int) -> Unit) = when (below) {
    Below.Next -> {
        val related = page?.related.orEmpty().distinctBy { it.key }
        if (page == null) item("next:wait") { if (model.ask.problem == null) ClipSkeletons(4) }
        else if (related.isEmpty()) item("next:none") { EmptyState("play", t("Nothing here yet")) }
        else itemsIndexed(related, key = { _, i -> "n:" + i.key }, contentType = { _, i -> i::class }) { _, i -> ItemRow(i, go) }
    }
    Below.Queue -> item("queue") { QueueList() }
    Below.Comments -> comments(model, page, here, seek)
}

@Composable
private fun QueueList() {
    val player = LocalPlayer
    val s by player.state.collectAsStateWithLifecycle()
    Column {
        // What is far away waits: only the near ones are drawn.
        val from = ((s?.at ?: 0) - 2).coerceAtLeast(0)
        s?.queue.orEmpty().drop(from).take(40).forEachIndexed { i, track: Track ->
            val v = track.page?.video() ?: TubeStored(track.id, track.title, null, track.by, track.seconds?.toLong()?.toUInt(), track.picture as? String ?: "", track.music)
            ClipRow(Clip(v), { player.jump(from + i) }, null, trailing = { IconButton("close", t("Remove {name}", "name" to v.title.clean()), { player.remove(from + i) }, iconSize = 18.dp, size = 40.dp) })
        }
    }
}

private fun LazyListScope.comments(model: VideoModel, page: TubeVideoPage?, here: Boolean, seek: (Int) -> Unit) {
    val talk = model.talk
    when {
        page != null && page.comments == null -> item("talk:off") { EmptyState("message", t("Comments are turned off")) }
        talk == null || talk.busy && talk.list.isEmpty() -> item("talk:wait") { if (page == null && model.ask.problem != null) Unit else TalkSkeleton() }
        talk.list.isEmpty() && talk.problem != null -> item("talk:failed") { Failed(talk.problem!!) { talk.again() } }
        talk.list.isEmpty() -> item("talk:none") { EmptyState("message", t("No comments yet")) }
        else -> {
            item("talk:sort") {
                Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                    Text(talk.count?.let { t("{count} comments", "count" to it.toLong(), count = it.toLong()) } ?: "", Modifier.weight(1f), style = Prism.type.small, color = Prism.colors.text2)
                    for (s in talk.sorts) PrismButton(s.label.clean(), { if (!s.selected) talk.sort(s) }, kind = if (s.selected) ButtonKind.Secondary else ButtonKind.Ghost, small = true)
                }
            }
            for (c in talk.list) {
                item("t:${c.id}", "comment") { Comment(c, talk, here, seek) }
                val (answers, more) = talk.replies[c.id] ?: continue
                itemsIndexed(answers, key = { _, r -> "r:${c.id}:${r.id}" }, contentType = { _, _ -> "comment" }) { _, r -> Box(Modifier.padding(start = 44.dp)) { Comment(r, null, here, seek) } }
                if (more != null) item("m:${c.id}") { PrismButton(t("More replies"), { talk.moreReplies(c.id, more) }, Modifier.padding(start = 84.dp), ButtonKind.Ghost, busy = talk.opening[c.id] == true, small = true) }
            }
            if (talk.busy) item("talk:busy") { Box(Modifier.fillMaxWidth().padding(16.dp), Alignment.Center) { Spinner() } }
            else talk.problem?.let { p -> item("talk:trouble") { ErrorLine(p.online(), Modifier.padding(20.dp), rememberFix { talk.again() }) } }
        }
    }
}

@Composable
private fun Comment(m: TubeComment, talk: Talk?, here: Boolean, seek: (Int) -> Unit) {
    val c = Prism.colors
    val go = rememberGoing()
    val player = LocalPlayer
    var open by rememberSaveable(m.id) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(12.dp)) {
        Avatar(m.authorAvatar?.small, m.author.removePrefix("@"), if (talk == null) 30.dp else 36.dp, Modifier.press(CircleShape, enabled = m.authorId != null) { go.channel(m.authorId!!, m.author) })
        Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(m.author.clean(), Modifier.weight(1f, fill = false), style = Prism.type.smallStrong, color = if (m.byOwner) c.accent else c.text, maxLines = 1)
                m.publishedText?.let { Text(it, style = Prism.type.caption, color = c.text3, maxLines = 1) }
                if (m.pinned) Icon("pin", t("Pinned"), size = 13.dp, tint = c.text3)
            }
            Rich(m.text, maxLines = if (open) Int.MAX_VALUE else 6, style = Prism.type.small.copy(color = c.text), onSeek = { s -> if (here) player.seek(s * 1000L) else seek(s) }, onClick = { open = !open })
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                m.likesText?.takeIf { it.isNotBlank() && it != "0" }?.let { n ->
                    val likes = t("{count} likes", "count" to n, count = m.likes?.toLong() ?: 5)
                    Row(Modifier.semantics(mergeDescendants = true) { contentDescription = likes }, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                        Icon("star", null, size = 14.dp, tint = c.text3)
                        Text(n, style = Prism.type.caption, color = c.text3)
                    }
                }
                if (talk != null && m.replies != null) PrismButton(
                    if (m.id in talk.replies) t("Hide replies") else t("{count} replies", "count" to m.replyCount.toInt(), count = m.replyCount.toLong()), { talk.toggle(m) },
                    Modifier, ButtonKind.Ghost, busy = talk.opening[m.id] == true && m.id !in talk.replies, small = true,
                )
            }
        }
    }
}

@Composable
private fun TalkSkeleton() = Column(Modifier.padding(horizontal = 20.dp)) {
    repeat(4) {
        Row(Modifier.padding(vertical = 10.dp), Arrangement.spacedBy(12.dp)) {
            Skeleton(Modifier.size(36.dp), CircleShape)
            Column(Modifier.weight(1f), Arrangement.spacedBy(7.dp)) {
                Skeleton(Modifier.size(120.dp, 12.dp))
                Skeleton(Modifier.fillMaxWidth().height(13.dp))
                Skeleton(Modifier.fillMaxWidth(0.6f).height(13.dp))
            }
        }
    }
}
