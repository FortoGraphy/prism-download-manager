package app.prism.mobile.feature.files

import android.graphics.ImageDecoder
import android.graphics.drawable.Animatable
import android.graphics.drawable.Drawable
import android.widget.ImageView
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable as Anim
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.zIndex
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.feature.player.HideBars
import app.prism.mobile.feature.player.WhiteSigns
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.size.Precision
import java.io.File
import kotlin.math.abs
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the viewer of pictures goes through. Only as long as the app runs: after that, all pictures of Files. */
internal object Pictures {
    var around: List<String> = emptyList()

    private val HEIC = setOf("heic", "heif", "avif")

    /** Whether this version of the system can draw it; the rest opens in another app. */
    fun can(name: String): Boolean = kindOf(name) == FileKind.Picture && (extension(name) != "avif" || android.os.Build.VERSION.SDK_INT >= 31)

    /** May move: they are drawn by the system, which plays them. */
    fun moves(name: String): Boolean = extension(name) == "gif" || extension(name) == "webp"
}

/** Pictures on the whole screen: swipe to the next one, pinch or double tap to see closer. */
@Composable
fun PictureScreen(path: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val library = LocalLibrary
    val files by library.files.collectAsStateWithLifecycle()
    val changes by library.changed.collectAsStateWithLifecycle()
    // Renamed or moved from this very page: it stays with the file.
    var first by rememberSaveable { mutableStateOf(path) }
    LaunchedEffect(changes) { library.now(first, changes)?.let { first = it } }
    var current by rememberSaveable { mutableStateOf(path) }
    // `null` while it looks, `false` when a link from outside names something that isn't a picture here.
    val ok by produceState<Boolean?>(null) {
        val now = library.now(first) ?: first
        value = app.canShow(now) && Pictures.can(now)
        if (library.files.value == null) library.refresh()
    }
    // Those it was opened among; after the end of the process all pictures of Files.
    val around = remember { Pictures.around.takeIf { l -> l.any { it == first || library.now(it) == first } } }
    val list = remember(files, around, changes, first) {
        val all = around ?: files?.filter { it.kind == FileKind.Picture && Pictures.can(it.name) }?.map { it.path }.orEmpty().let { if (first in it) it else listOf(first) + it }
        all.mapNotNull { library.now(it, changes) }.distinct()
    }
    WhiteSigns()
    val close = { nav.close(entry) }
    // The last one of them was deleted here: back to where Undo and the other files are.
    if (list.isEmpty() && ok != false) {
        LaunchedEffect(Unit) { close() }
        return Box(Modifier.fillMaxSize().background(Color.Black))
    }
    if (ok == false) {
        Column(Modifier.fillMaxSize().background(Prism.colors.canvas).windowInsetsPadding(WindowInsets.safeDrawing)) {
            IconButton("arrow-left", t("Back"), close, Modifier.padding(6.dp))
            EmptyState("image", t("The file isn’t there any more."), action = t("Back"), onAction = close)
        }
        return
    }
    // After the end of the process also until the files are read: the first picture alone would take the place of the one that was seen.
    val problem by library.problem.collectAsStateWithLifecycle()
    if (ok == null || around == null && files == null && problem == null) return Box(Modifier.fillMaxSize().background(Color.Black))
    val pager = rememberPagerState(list.indexOf(current).coerceAtLeast(0)) { list.size }
    // Deleted or added ones move the others; the user stays at the one he looks at.
    LaunchedEffect(list) {
        val at = list.indexOf(library.now(current) ?: current)
        if (at >= 0 && at != pager.currentPage) pager.scrollToPage(at)
    }
    LaunchedEffect(pager, list) { androidx.compose.runtime.snapshotFlow { pager.settledPage }.collect { list.getOrNull(it)?.let { p -> current = p } } }
    var bare by rememberSaveable { mutableStateOf(false) }
    if (bare) HideBars()
    val doer = rememberFileDoer()
    val shareIt = rememberShare()
    Box(Modifier.fillMaxSize().background(Color.Black).testTag("picture")) {
        HorizontalPager(pager, Modifier.fillMaxSize(), pageSpacing = 16.dp, key = { list.getOrNull(it) ?: it }) { i ->
            val file = list.getOrNull(i) ?: return@HorizontalPager
            OnePicture(file, i == pager.settledPage, { bare = !bare }, close)
        }
        val at = pager.currentPage.coerceAtMost(list.lastIndex)
        val file = list[at]
        val motion = Prism.motion
        val white = Color.White
        AnimatedVisibility(!bare, Modifier.align(Alignment.TopCenter).zIndex(1f), enter = fadeIn(motion.fade()), exit = fadeOut(motion.fade())) {
            Row(
                Modifier.fillMaxWidth().background(Brush.verticalGradient(listOf(Color.Black.copy(alpha = 0.7f), Color.Transparent))).windowInsetsPadding(WindowInsets.safeDrawing).padding(start = 6.dp, end = 6.dp, top = 4.dp, bottom = 24.dp),
                Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
            ) {
                IconButton("arrow-left", t("Back"), close, tint = white)
                Column(Modifier.weight(1f)) {
                    Text(shown(File(file).name), style = Prism.type.bodyStrong, color = white, maxLines = 1)
                    if (list.size > 1) Text(t("{n} of {count}", "n" to at + 1, "count" to list.size), style = Prism.type.small, color = white.copy(alpha = 0.75f), maxLines = 1)
                }
                IconButton("share", t("Share"), { shareIt(listOf(file)) }, tint = white)
                IconButton("more-vertical", t("More"), { nav.open("file", "path" to file) }, Modifier.testTag("picture.more"), tint = white)
            }
        }
    }
}

/** How the picture lies on the screen. */
@Stable
private class View {
    val scale = Anim(1f)
    var x by mutableFloatStateOf(0f)
    var y by mutableFloatStateOf(0f)
    val near get() = scale.value > 1.01f

    fun keep(size: IntSize, picture: IntSize) {
        // The size of the picture as it fits, without its empty edges.
        val fit = if (picture.width <= 0 || picture.height <= 0) 1f else minOf(size.width / picture.width.toFloat(), size.height / picture.height.toFloat())
        val w = if (picture.width <= 0) size.width.toFloat() else picture.width * fit
        val h = if (picture.height <= 0) size.height.toFloat() else picture.height * fit
        val mx = ((w * scale.value - size.width) / 2).coerceAtLeast(0f)
        val my = ((h * scale.value - size.height) / 2).coerceAtLeast(0f)
        x = x.coerceIn(-mx, mx)
        y = y.coerceIn(-my, my)
    }

    fun edge(dx: Float, size: IntSize, picture: IntSize): Boolean {
        val before = x
        x += dx
        keep(size, picture)
        val stuck = abs(x - before) < 0.5f
        return stuck
    }
}

private const val CLOSE_UP = 2.5f
private const val MOST = 8f

@Composable
private fun OnePicture(path: String, front: Boolean, onTap: () -> Unit, onLeave: () -> Unit) {
    val context = LocalContext.current
    val view = remember(path) { View() }
    val scope = rememberCoroutineScope()
    var size by remember(path) { mutableStateOf(IntSize.Zero) }
    var failed by remember(path) { mutableStateOf(false) }
    var loaded by remember(path) { mutableStateOf(false) }
    val motion = Prism.motion
    val open = rememberOpenElsewhere()
    // Another picture is in front: this one is whole again when the user comes back.
    LaunchedEffect(front) { if (!front) { view.scale.snapTo(1f); view.x = 0f; view.y = 0f } }
    val tap by rememberUpdatedState(onTap)
    val name = shown(File(path).name)
    val hint = t("Hide or show the bar")
    val changed by produceState(0L, path) { value = withContext(Dispatchers.IO) { File(path).lastModified() } }
    Box(
        Modifier.fillMaxSize().semantics { contentDescription = name; onClick(hint) { tap(); true } }.pointerInput(path) {
            fun zoom(to: Float, around: Offset) = scope.launch {
                val s0 = view.scale.value
                val c = around - Offset(this@pointerInput.size.width / 2f, this@pointerInput.size.height / 2f)
                val x0 = view.x
                val y0 = view.y
                view.scale.animateTo(to, if (motion.moves) motion.move() else androidx.compose.animation.core.snap()) {
                    // What lies under the finger stays there.
                    view.x = c.x - (c.x - x0) * value / s0
                    view.y = c.y - (c.y - y0) * value / s0
                    view.keep(this@pointerInput.size, size)
                }
            }
            touches(
                view, { size },
                onTap = { tap() },
                onDouble = { at -> zoom(if (view.near) 1f else CLOSE_UP, at) },
                onZoom = { by, around, pan ->
                    val s0 = view.scale.value
                    val to = (s0 * by).coerceIn(0.8f, MOST)
                    val c = around - Offset(this.size.width / 2f, this.size.height / 2f)
                    view.x = c.x - (c.x - view.x) * to / s0 + pan.x
                    view.y = c.y - (c.y - view.y) * to / s0 + pan.y
                    scope.launch { view.scale.snapTo(to) }
                    view.keep(this.size, size)
                },
                onEnd = { if (view.scale.value < 1f) zoom(1f, Offset(this.size.width / 2f, this.size.height / 2f)) },
            )
        },
        Alignment.Center,
    ) {
        val layer = Modifier.fillMaxSize().graphicsLayer {
            scaleX = view.scale.value
            scaleY = view.scale.value
            translationX = view.x
            translationY = view.y
        }
        when {
            failed -> Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp), modifier = Modifier.padding(32.dp)) {
                Text(t("This picture can't be shown. It may be damaged."), style = Prism.type.body, color = Color.White)
                PrismButton(t("Open in…"), { open(path) }, kind = ButtonKind.Secondary, small = true, icon = "external")
            }
            Pictures.moves(path) -> Moving(path, front, layer, { size = it; loaded = true }) { failed = true }
            else -> {
                val request = remember(path, changed) {
                    // Sharp when it is seen closer, but never more than the memory of a phone bears.
                    ImageRequest.Builder(context).data(File(path)).memoryCacheKey("whole:$path:$changed").size(3072, 3072).precision(Precision.INEXACT).build()
                }
                if (changed != 0L) AsyncImage(request, null, layer, contentScale = ContentScale.Fit, onSuccess = {
                    size = IntSize(it.result.image.width, it.result.image.height)
                    loaded = true
                }, onError = { failed = true })
            }
        }
        if (!loaded && !failed) Spinner(color = Color.White)
    }
}

/** A GIF or a moving WebP, played by the system. It rests while another picture is in front. */
@Composable
private fun Moving(path: String, front: Boolean, modifier: Modifier, onSize: (IntSize) -> Unit, onFail: () -> Unit) {
    val drawable by produceState<Drawable?>(null, path) {
        val d = withContext(Dispatchers.IO) {
            runCatching {
                ImageDecoder.decodeDrawable(ImageDecoder.createSource(File(path))) { decoder, info, _ ->
                    // The animation of a huge one would eat the memory frame by frame.
                    val most = maxOf(info.size.width, info.size.height)
                    var by = 1
                    while (most / by > 2048) by *= 2
                    decoder.setTargetSampleSize(by)
                }
            }.getOrNull()
        }
        if (d == null) onFail() else onSize(IntSize(d.intrinsicWidth, d.intrinsicHeight))
        value = d
    }
    val d = drawable ?: return
    AndroidView({ ImageView(it).apply { scaleType = ImageView.ScaleType.FIT_CENTER } }, modifier, onRelease = { (d as? Animatable)?.stop(); it.setImageDrawable(null) }) { v ->
        if (v.drawable !== d) v.setImageDrawable(d)
        (d as? Animatable)?.run { if (front) start() else stop() }
    }
}

/**
 * Taps, pinches and moves of one picture. What it doesn't need goes to the pager: a swipe with one
 * finger when the whole picture is seen or its edge is reached.
 */
private suspend fun PointerInputScope.touches(
    view: View, picture: () -> IntSize, onTap: () -> Unit, onDouble: (Offset) -> Unit, onZoom: PointerInputScope.(Float, Offset, Offset) -> Unit, onEnd: PointerInputScope.() -> Unit,
) = awaitEachGesture {
    val down = awaitFirstDown(requireUnconsumed = false)
    val slop = viewConfiguration.touchSlop
    var moved = Offset.Zero
    var two = false
    var mine = false
    var lost = false
    while (true) {
        val e = awaitPointerEvent()
        val fingers = e.changes.count { it.pressed }
        if (fingers == 0) break
        if (e.changes.any { it.isConsumed }) {
            lost = true
            continue
        }
        val pan = e.calculatePan()
        moved += pan
        if (fingers > 1) {
            two = true
            onZoom(e.calculateZoom(), e.calculateCentroid(), pan)
            e.changes.forEach { it.consume() }
        } else if (view.near) {
            if (!mine && moved.getDistance() < slop) continue
            // At its edge the picture lets the finger turn to the next one.
            val stuck = !two && abs(moved.x) > abs(moved.y) && view.edge(pan.x, size, picture())
            view.y += pan.y
            if (two || !view.near) view.x += pan.x
            view.keep(size, picture())
            if (stuck && !mine) {
                lost = true
                continue
            }
            mine = true
            e.changes.forEach { it.consume() }
        }
    }
    if (two) return@awaitEachGesture onEnd()
    if (lost || mine || moved.getDistance() > slop) return@awaitEachGesture
    // One tap, or two?
    val second = try {
        withTimeout(viewConfiguration.doubleTapTimeoutMillis) { awaitFirstDown() }
    } catch (_: PointerEventTimeoutCancellationException) {
        null
    }
    if (second == null) onTap() else {
        second.consume()
        while (awaitPointerEvent().also { e -> e.changes.forEach { it.consume() } }.changes.any { it.pressed }) Unit
        onDouble(down.position)
    }
}
