package app.prism.mobile.feature.files

import android.graphics.Bitmap
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.Text
import app.prism.mobile.components.UpTo
import app.prism.mobile.core.ffi.MediaFile
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.formatEta
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.util.concurrent.Executors
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withContext

/** Pictures out of one video, one at a time and away from the main thread. */
@Stable
private class Frames(private val path: String) {
    private val thread = Executors.newSingleThreadExecutor { Thread(it, "frames").apply { priority = Thread.MIN_PRIORITY + 1 } }
    private val turn = thread.asCoroutineDispatcher()
    private var video: MediaMetadataRetriever? = null
    private var tried = false

    /** Where the pictures end. The sound can go on, and the system gives the last picture for all of that. */
    private var last = Double.MAX_VALUE

    /** The large picture is waited for: the small ones let it go first. */
    val urgent = MutableStateFlow(false)

    /** The system can't read this file (AVI, some codecs). */
    var unreadable by mutableStateOf(false)
        private set

    /**
     * The picture at [seconds], not larger than [wide] × [high]; exactly that one, or the nearest
     * whole one, which is there sooner. `null` when there is none.
     */
    suspend fun at(seconds: Double, exact: Boolean, wide: Int, high: Int): Bitmap? = withContext(turn) {
        val r = open() ?: return@withContext null
        if (seconds > last + 0.5) return@withContext null
        val how = if (exact) MediaMetadataRetriever.OPTION_CLOSEST else MediaMetadataRetriever.OPTION_CLOSEST_SYNC
        runCatching { r.getScaledFrameAtTime((seconds * 1e6).toLong(), how, wide.coerceAtLeast(1), high.coerceAtLeast(1)) }.getOrNull()
    }

    private fun open(): MediaMetadataRetriever? {
        if (tried) return video
        tried = true
        val r = MediaMetadataRetriever()
        video = runCatching { r.setDataSource(path) }.map { r }.getOrNull()
        if (video == null) runCatching { r.release() } else last = runCatching { end() }.getOrDefault(Double.MAX_VALUE)
        return video
    }

    private fun end(): Double {
        val x = MediaExtractor()
        try {
            x.setDataSource(path)
            val track = (0 until x.trackCount).first { x.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("video/") == true }
            val end = x.getTrackFormat(track).getLong(MediaFormat.KEY_DURATION)
            x.selectTrack(track)
            // Not every file is right about itself.
            x.seekTo(end + 500_000, MediaExtractor.SEEK_TO_NEXT_SYNC)
            return if (end <= 0 || x.sampleTime > end) Double.MAX_VALUE else end / 1e6
        } finally {
            x.release()
        }
    }

    fun nothing() {
        unreadable = true
    }

    /** After the picture that is just being made. */
    fun close() {
        thread.execute { runCatching { video?.release() } }
        thread.shutdown()
    }
}

/**
 * Which part of a video: its pictures in a strip with a window over them, the picture of the place
 * that is being moved, and the times. A minus and a plus move by a second what was touched last.
 */
@Composable
internal fun PartPicker(file: MediaFile, rule: PartRule, part: Part, onPart: (Part) -> Unit, modifier: Modifier = Modifier) {
    val frames = remember(file.path) { Frames(file.path) }
    DisposableEffect(frames) { onDispose { frames.close() } }
    var edge by rememberSaveable { mutableStateOf(if (rule.fits) Edge.Start else Edge.Whole) }
    val motion = Prism.motion
    Column(modifier.fillMaxWidth().padding(top = 8.dp, bottom = 2.dp).testTag("gif.part")) {
        AnimatedVisibility(!frames.unreadable, exit = fadeOut(motion.fade()) + shrinkVertically(motion.move())) { Still(file, frames, part, edge) }
        Strip(file, frames, rule, part, onPart, { edge = it })
        Times(rule, part, edge, { edge = it }, onPart)
    }
}

/** The place whose side is being moved; of the whole window where it begins. */
@Composable
private fun Still(file: MediaFile, frames: Frames, part: Part, edge: Edge) {
    // The very end is no picture any more: the GIF ends with the one before it.
    val at = if (edge == Edge.End) (part.end - LAST).coerceAtLeast(part.start) else part.start
    var picture by remember(frames) { mutableStateOf<Bitmap?>(null) }
    var slow by remember(frames) { mutableStateOf(false) }
    var any by remember(frames) { mutableStateOf(false) }
    val shape = file.width?.toFloat()?.let { w -> file.height?.toFloat()?.takeIf { it > 0 }?.let { h -> w / h } }?.takeIf { it > 0 } ?: (16 / 9f)
    val c = Prism.colors
    val shown = remember(frames) { Animatable(0f) }
    BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = 20.dp).padding(bottom = 8.dp), Alignment.Center) {
        // On a phone on its side the strip must stay in sight with it.
        val high = minOf(maxWidth / shape, if (LocalConfiguration.current.screenHeightDp < 480) 72.dp else 216.dp)
        val (w, h) = with(LocalDensity.current) { (high * shape).roundToPx() to high.roundToPx() }
        LaunchedEffect(frames, at, w, h) {
            frames.urgent.value = true
            // Whole pictures far apart: the nearest one at once, the right one when the finger rests.
            if (slow) {
                frames.at(at, false, w, h)?.let { picture = it }
                delay(120)
            }
            val from = System.nanoTime()
            val exact = frames.at(at, true, w, h)
            // That there is none is known at once and says nothing about the others.
            if (exact != null) slow = System.nanoTime() - from > SLOW
            // Without a picture there it is empty: the one before would be of another place.
            picture = exact ?: frames.at(at, false, w, h)
            if (!any) any = picture != null || frames.at(0.0, false, w, h) != null
            if (!any) frames.nothing()
            frames.urgent.value = false
        }
        LaunchedEffect(picture != null) { if (picture != null) shown.animateTo(1f, FADE) }
        Box(Modifier.size(high * shape, high).clip(Radii.control).background(c.sunken).border(1.dp, c.line, Radii.control).testTag("gif.still")) {
            picture?.let { Image(remember(it) { it.asImageBitmap() }, null, Modifier.fillMaxSize().alpha(shown.value), contentScale = ContentScale.Crop) }
        }
    }
}

@Composable
private fun Strip(file: MediaFile, frames: Frames, rule: PartRule, part: Part, onPart: (Part) -> Unit, onEdge: (Edge) -> Unit) {
    val c = Prism.colors
    val motion = Prism.motion
    val now by rememberUpdatedState(part)
    val tell by rememberUpdatedState(onPart)
    val touch by rememberUpdatedState(onEdge)
    var held by remember { mutableStateOf<Held?>(null) }
    val density = LocalDensity.current
    // Up to both edges of the panel: a handle at the beginning needs the room beside it.
    BoxWithConstraints(Modifier.fillMaxWidth().height(HIGH).systemGestureExclusion()) {
        val whole = maxWidth - SIDE * 2
        val strip = remember(rule, whole) { PartStrip(rule, (whole - GRIP * 2).value) }
        val zero = SIDE + GRIP
        Pictures(file, frames, rule, Modifier.padding(horizontal = SIDE).fillMaxSize())
        // Under the finger while it is held; let go, it glides to its place among the pictures.
        val under = held?.let { strip.drawn(it.from, it.edge, it.at) }
        val span = under ?: strip.span(part)
        val glide = if (under != null) snap() else motion.move<Float>()
        val left by animateFloatAsState(span.left, glide, label = "left")
        val right by animateFloatAsState(span.right, glide, label = "right")
        val shade = c.overlay.copy(alpha = 0.66f)
        val frame = c.accentSolid
        val line = c.onAccent
        Canvas(
            Modifier.fillMaxSize().testTag("gif.strip").pointerInput(strip) {
                fun x(px: Float) = px / density.density - zero.value
                awaitEachGesture {
                    val down = awaitFirstDown()
                    val at = x(down.position.x)
                    val hit = strip.at(now, at)
                    val half = (strip.right(now) - strip.left(now)) / 2
                    val first = moved(down) {
                        // Up again without a move: beside the window it brings the window there.
                        touch(hit ?: Edge.Whole)
                        if (hit == null) tell(strip.held(now, Edge.Whole, at - half))
                    } ?: return@awaitEachGesture
                    val edge = hit ?: Edge.Whole
                    touch(edge)
                    val from = now
                    // The side that is held; beside the window its middle comes under the finger.
                    val side = if (hit == null) at - half else if (edge == Edge.End) strip.right(from) else strip.left(from)
                    // What was needed to tell a move from a tap doesn't make what is held jump.
                    val slop = if (hit == null) 0f else if (first.position.x > down.position.x) viewConfiguration.touchSlop else -viewConfiguration.touchSlop
                    fun to(px: Float) {
                        val to = side + (px - down.position.x - slop) / density.density
                        held = Held(from, edge, to)
                        tell(strip.held(from, edge, to))
                    }
                    try {
                        to(first.position.x)
                        horizontalDrag(first.id) {
                            it.consume()
                            to(it.position.x)
                        }
                    } finally {
                        held = null
                    }
                }
            },
        ) {
            val l = (zero.value + (under?.left ?: left)).dp.toPx()
            val r = (zero.value + (under?.right ?: right)).dp.toPx()
            val side = SIDE.toPx()
            val grip = GRIP.toPx()
            val round = CornerRadius(12.dp.toPx())
            // What stays out goes pale, up to the rounded ends of the strip.
            if (l - grip > side) drawRect(shade, Offset(side, 0f), Size(l - grip / 2 - side, size.height))
            if (r + grip < size.width - side) drawRect(shade, Offset(r + grip / 2, 0f), Size(size.width - side - r - grip / 2, size.height))
            val thick = 3.dp.toPx()
            drawRect(frame, Offset(l - 1, 0f), Size(r - l + 2, thick))
            drawRect(frame, Offset(l - 1, size.height - thick), Size(r - l + 2, thick))
            drawPath(Path().apply { addRoundRect(RoundRect(Rect(l - grip, 0f, l, size.height), topLeft = round, bottomLeft = round)) }, frame)
            drawPath(Path().apply { addRoundRect(RoundRect(Rect(r, 0f, r + grip, size.height), topRight = round, bottomRight = round)) }, frame)
            for (x in listOf(l - grip / 2, r + grip / 2)) drawLine(line, Offset(x, size.height / 2 - 8.dp.toPx()), Offset(x, size.height / 2 + 8.dp.toPx()), 2.dp.toPx(), StrokeCap.Round)
        }
        Handle(t("Start of the part"), part.start, rule, Edge.Start, "gif.start", Modifier.offset(x = (zero.value + span.left).dp - GRIP / 2 - 24.dp), { now }, onEdge, onPart)
        Handle(t("End of the part"), part.end, rule, Edge.End, "gif.end", Modifier.offset(x = (zero.value + span.right).dp + GRIP / 2 - 24.dp), { now }, onEdge, onPart)
    }
}

/** The window as it was when a finger took it, what of it, and where that side is held now. */
private class Held(val from: Part, val edge: Edge, val at: Float)

/** Waits until the finger goes sideways; [onTap] when it only touched. Up and down it belongs to the panel. */
private suspend fun AwaitPointerEventScope.moved(down: PointerInputChange, onTap: () -> Unit): PointerInputChange? {
    while (true) {
        val c = awaitPointerEvent().changes.firstOrNull { it.id == down.id }
        if (c == null || c.isConsumed) return null
        val by = c.position - down.position
        val way = sideways(by.x, by.y, viewConfiguration.touchSlop)
        if (way == null && !c.pressed) return null.also { onTap() }
        if (way != null) return c.takeIf { way && it.pressed }?.also { it.consume() }
        // The panel looks at it after this: a drag that is its own is over here.
        awaitPointerEvent(PointerEventPass.Final)
        if (c.isConsumed) return null
    }
}

/** A handle for who listens to the screen: its name, its time, and steps of a second. The finger's are in [Strip]. */
@Composable
private fun Handle(name: String, at: Double, rule: PartRule, edge: Edge, tag: String, modifier: Modifier, part: () -> Part, onEdge: (Edge) -> Unit, onPart: (Part) -> Unit) = Box(
    modifier.width(48.dp).fillMaxHeight().testTag(tag).semantics {
        contentDescription = name
        stateDescription = formatClock(at)
        progressBarRangeInfo = ProgressBarRangeInfo(at.toFloat(), 0f..rule.length.toFloat(), (ceil(rule.length).toInt() - 1).coerceAtLeast(1))
        setProgress { v ->
            val p = part()
            val old = if (edge == Edge.Start) p.start else p.end
            // A step of the system is a second, or a little less or more of it.
            val new = if (abs(v - old) < 1.9) rule.step(p, edge, if (v < old) -1 else 1) else rule.move(p, edge, v.toDouble())
            onEdge(edge)
            onPart(new)
            new != p
        }
    },
)

/** Small pictures from the whole video, each when it is ready; a plain bar when there are none. */
@Composable
private fun Pictures(file: MediaFile, frames: Frames, rule: PartRule, modifier: Modifier) = BoxWithConstraints(modifier.clip(Radii.control).background(Prism.colors.track)) {
    val count = (maxWidth / 40.dp).roundToInt().coerceIn(8, 10)
    val made = remember(frames, count) { mutableStateListOf<Bitmap?>().apply { repeat(count) { add(null) } } }
    val density = LocalDensity.current
    LaunchedEffect(frames, count) {
        val cell = with(density) { (maxWidth / count).toPx() to maxHeight.toPx() }
        val ratio = file.width?.toFloat()?.let { w -> file.height?.toFloat()?.takeIf { it > 0 }?.let { w / it } }?.takeIf { it > 0 } ?: 1f
        // So large that it covers its cell.
        val high = maxOf(cell.second, cell.first / ratio)
        val (w, h) = ceil(high * ratio).toInt().coerceAtMost(900) to ceil(high).toInt().coerceAtMost(900)
        // In a short clip the nearest whole picture is the same for many places, so it gets the exact ones after them.
        for (exact in if (rule.fits) listOf(false, true) else listOf(false)) for (i in 0 until count) {
            frames.urgent.first { !it }
            frames.at((i + 0.5) / count * rule.length, exact, w, h)?.let { made[i] = it }
        }
    }
    Row(Modifier.fillMaxSize()) { for (b in made) Cell(b, Modifier.weight(1f).fillMaxHeight()) }
}

@Composable
private fun Cell(b: Bitmap?, modifier: Modifier) = Box(modifier) {
    val shown = remember { Animatable(0f) }
    LaunchedEffect(b != null) { if (b != null) shown.animateTo(1f, FADE) }
    if (b != null) Image(remember(b) { b.asImageBitmap() }, null, Modifier.fillMaxSize().alpha(shown.value), contentScale = ContentScale.Crop)
}

/** "0:12 – 0:20 · 8 s" between a minus and a plus; what they move is in the accent. */
@Composable
private fun Times(rule: PartRule, part: Part, edge: Edge, onEdge: (Edge) -> Unit, onPart: (Part) -> Unit) {
    val now by rememberUpdatedState(part)
    val what = when (edge) {
        Edge.Start -> t("Start of the part")
        Edge.End -> t("End of the part")
        Edge.Whole -> line(part)
    }
    val large = LocalDensity.current.fontScale > 1.3f
    val step = { by: Int -> onPart(rule.step(now, edge, by)) }
    val minus = @Composable { Round("minus", t("Decrease {label}", "label" to what), "gif.minus", rule.step(part, edge, -1) != part) { step(-1) } }
    val plus = @Composable { Round("plus", t("Increase {label}", "label" to what), "gif.plus", rule.step(part, edge, 1) != part) { step(1) } }
    val note = @Composable {
        // It stands in the room the buttons need anyway, so nothing jumps when it comes.
        val full = rule.full(part)
        val seen by animateFloatAsState(if (full) 1f else 0f, Prism.motion.fade(), label = "note")
        if (!rule.fits) Text(
            t("A GIF is a minute at most"), Modifier.alpha(seen).then(if (full) Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("gif.full") else Modifier.clearAndSetSemantics { }),
            Prism.type.small, Prism.colors.text2, maxLines = 2,
        )
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        // Large letters need the whole width: the buttons go under them.
        if (large) UpTo(1.6f) { Line(part, edge, onEdge) }
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            minus()
            Box(Modifier.weight(1f).padding(horizontal = 8.dp), Alignment.Center) {
                if (large) note() else {
                    Line(part, edge, onEdge)
                    Box(Modifier.align(Alignment.BottomCenter).offset(y = 6.dp)) { note() }
                }
            }
            plus()
        }
    }
}

@Composable
private fun line(p: Part) = t("{from} – {to} · {length}", "from" to formatClock(p.start), "to" to formatClock(p.end), "length" to formatEta(p.shown))

private val PIECE = Regex("\\{(from|to|length)\\}")

@Composable
private fun Line(part: Part, edge: Edge, onEdge: (Edge) -> Unit) {
    val c = Prism.colors
    val says = line(part)
    // The words around the times belong to the language, so they are taken from its text.
    val raw = t("{from} – {to} · {length}", "from" to "{from}", "to" to "{to}", "length" to "{length}")
    Row(Modifier.heightIn(min = 48.dp).clearAndSetSemantics { text = AnnotatedString(says); testTag = "gif.times" }, verticalAlignment = Alignment.CenterVertically) {
        var after = 0
        for (m in PIECE.findAll(raw)) {
            if (m.range.first > after) Text(raw.substring(after, m.range.first).trim(), style = Prism.type.body, color = if (edge == Edge.Whole) c.accent else c.text2, maxLines = 1)
            after = m.range.last + 1
            val which = when (m.groupValues[1]) {
                "from" -> Edge.Start
                "to" -> Edge.End
                else -> Edge.Whole
            }
            val on = edge == which || edge == Edge.Whole
            Box(
                Modifier.clip(Radii.small).clickable { onEdge(which) }.heightIn(min = 48.dp).widthIn(min = 44.dp).padding(horizontal = 6.dp), if (which == Edge.Whole) Alignment.CenterStart else Alignment.Center,
            ) {
                Text(
                    if (which == Edge.Start) formatClock(part.start) else if (which == Edge.End) formatClock(part.end) else formatEta(part.shown),
                    style = (if (which == Edge.Whole) Prism.type.body else Prism.type.bodyStrong).copy(fontFeatureSettings = "tnum"), color = if (on) c.accent else if (which == Edge.Whole) c.text2 else c.text, maxLines = 1,
                )
            }
        }
    }
}

/** Quiet and round. Held, it goes on by itself, faster and faster. */
@Composable
private fun Round(icon: String, label: String, tag: String, enabled: Boolean, onStep: () -> Unit) {
    val c = Prism.colors
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val act by rememberUpdatedState(onStep)
    val live by rememberUpdatedState(enabled)
    // The tap that ends holding must not add one more.
    val held = remember { booleanArrayOf(false) }
    LaunchedEffect(pressed) {
        // Also where the end was reached under the finger: no tap ends that, and the next one counts.
        held[0] = false
        if (!pressed) return@LaunchedEffect
        delay(450)
        var wait = 130L
        while (live) {
            held[0] = true
            act()
            delay(wait)
            if (wait > 30) wait -= 6
        }
    }
    Box(
        Modifier.size(48.dp).clip(CircleShape).clickable(source, LocalIndication.current, enabled, role = Role.Button) { if (held[0]) held[0] = false else act() }
            .semantics { contentDescription = label }.testTag(tag),
        Alignment.Center,
    ) {
        Box(Modifier.size(38.dp).background(c.quiet, CircleShape).border(1.dp, c.line2, CircleShape), Alignment.Center) { Icon(icon, null, size = 18.dp, tint = if (enabled) c.text2 else c.disabled) }
    }
}

private val SIDE = 20.dp
private val GRIP = 14.dp
private val HIGH = 56.dp

/** A GIF has 12 to 15 pictures a second: its last one is so much before the end. */
private const val LAST = 0.08

/** An exact picture that takes longer than this isn't waited for with an empty hand. */
private const val SLOW = 220_000_000L
private val FADE = tween<Float>(150)
