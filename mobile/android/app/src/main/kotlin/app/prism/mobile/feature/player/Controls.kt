package app.prism.mobile.feature.player

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/** On a picture everything is white with a soft shadow behind it, in both themes. */
internal val INK = Color.White
internal val SHADE = Color.Black.copy(alpha = 0.55f)

/** The place in the track, for a clock and a bar: it changes a few times a second, so read it low in the tree. */
@Composable
fun rememberPosition(player: PrismPlayer = LocalPlayer, running: Boolean = true, every: Long = 250): State<Long> {
    val at = remember(player) { mutableLongStateOf(player.position) }
    val life = LocalLifecycleOwner.current
    LaunchedEffect(player, running, every, life) {
        life.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                at.longValue = player.position
                delay(if (running) every else 400)
            }
        }
    }
    return at
}

/** A round button over the picture. */
@Composable
internal fun OverButton(icon: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, size: Dp = 48.dp, iconSize: Dp = 22.dp, filled: Boolean = false, on: Boolean = false, enabled: Boolean = true, repeatable: Boolean = false, badge: String? = null) {
    Box(
        modifier.size(size).press(CircleShape, enabled = enabled, repeatable = repeatable, onClick = onClick)
            .background(if (on) INK else if (filled) SHADE else Color.Transparent, CircleShape).semantics { contentDescription = label },
        Alignment.Center,
    ) {
        Icon(icon, null, size = iconSize, tint = if (on) Color.Black else INK.copy(alpha = if (enabled) 1f else 0.4f))
        if (badge != null) Text(badge, Modifier, Prism.type.caption, INK, maxLines = 1)
    }
}

/** A text button over the picture: the speed, "Live". */
@Composable
internal fun OverPill(text: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier) = Box(
    modifier.defaultMinSize(48.dp, 48.dp).press(CircleShape, onClick = onClick).semantics { contentDescription = label }, Alignment.Center,
) { Text(text, Modifier.background(SHADE, Radii.pill).padding(horizontal = 10.dp, vertical = 5.dp), Prism.type.smallStrong, INK, maxLines = 1) }

/** Back, play, on: in the middle of the picture. On a narrow one the neighbours in the queue give way. */
@Composable
internal fun MainButtons(player: PrismPlayer, s: Playing, big: Boolean, modifier: Modifier = Modifier, onTouch: () -> Unit) {
    val far = player.skipSeconds
    val side = if (big) 60.dp else 52.dp
    Row(modifier, Arrangement.spacedBy(if (big) 28.dp else 14.dp), Alignment.CenterVertically) {
        if (s.queue.size > 1) OverButton("track-previous", t("Previous"), { onTouch(); player.previous() }, filled = true, size = 46.dp)
        if (!s.live) OverButton("skip-back", t("{count} seconds back", "count" to far), { onTouch(); player.skip(-far) }, size = side, iconSize = 28.dp, filled = true, repeatable = true)
        PlayButton(player, s, if (big) 76.dp else 64.dp, onTouch = onTouch)
        if (!s.live) OverButton("skip-forward", t("{count} seconds forward", "count" to far), { onTouch(); player.skip(far) }, size = side, iconSize = 28.dp, filled = true, repeatable = true)
        if (s.queue.size > 1) OverButton("track-next", t("Next"), { onTouch(); player.next() }, filled = true, size = 46.dp, enabled = s.hasNext)
    }
}

/** Play and pause. While it waits for data, a ring turns in its place, and a tap still pauses. */
@Composable
internal fun PlayButton(player: PrismPlayer, s: Playing, size: Dp, modifier: Modifier = Modifier, color: Color = SHADE, ink: Color = INK, onTouch: () -> Unit = {}) {
    val waits = s.phase == Phase.Loading || s.phase == Phase.Offline || s.phase == Phase.Buffering
    // A jump inside what is loaded takes a moment: no blinking for that.
    var late by remember { mutableStateOf(false) }
    LaunchedEffect(waits) {
        late = false
        if (waits) {
            delay(350)
            late = true
        }
    }
    val runs = s.running || s.wants && waits
    val label = if (s.phase == Phase.Ended) t("Play again") else if (runs) t("Pause") else t("Play")
    Box(
        modifier.size(size).testTag("player.play").press(CircleShape, repeatable = true) { onTouch(); player.toggle() }.background(color, CircleShape)
            .semantics { contentDescription = label; if (waits) stateDescription = t("Loading") },
        Alignment.Center,
    ) {
        if (late && waits && s.wants) Spinner(size * 0.5f, ink)
        else Icon(if (runs) "pause" else "resume", null, size = size * 0.46f, tint = ink)
    }
}

/**
 * The bar with the place in the track. It reads the position by itself, so nothing around is drawn
 * again. Under a finger it shows where it would jump, with the name of the chapter.
 */
@Composable
internal fun SeekBar(
    player: PrismPlayer,
    s: Playing,
    modifier: Modifier = Modifier,
    /** Over a picture white, else in the colours of the app. */
    over: Boolean = true,
    onTouch: (Boolean) -> Unit = {},
) {
    val c = Prism.colors
    val length = s.length
    val at by rememberPosition(player, s.running)
    var held by remember { mutableStateOf<Float?>(null) }
    var width by remember { mutableFloatStateOf(1f) }
    val touch by rememberUpdatedState(onTouch)
    val rest = if (over) Color.White.copy(alpha = 0.3f) else c.track
    val loaded = if (over) Color.White.copy(alpha = 0.34f) else c.line2
    val done = if (over) INK else c.accentSolid
    val skipped = if (over) c.warning.copy(alpha = 0.85f) else c.warning
    fun share() = held ?: if (length <= 0) 0f else (at.toFloat() / length).coerceIn(0f, 1f)
    val label = t("Position")
    Box(
        modifier.height(48.dp).onSizeChanged { width = it.width.toFloat().coerceAtLeast(1f) }.testTag("player.position")
            .semantics {
                contentDescription = label
                val now = if (length <= 0) 0f else (at.toFloat() / length).coerceIn(0f, 1f)
                stateDescription = "${clock(at)} / ${clock(length)}"
                progressBarRangeInfo = ProgressBarRangeInfo(now, 0f..1f)
                setProgress { v ->
                    player.seek((v.coerceIn(0f, 1f) * length).toLong())
                    true
                }
            }
            .pointerInput(player, length > 0) {
                if (length <= 0) return@pointerInput
                awaitEachGesture {
                    val down = awaitFirstDown()
                    down.consume()
                    touch(true)
                    fun to(x: Float) {
                        held = (x / width).coerceIn(0f, 1f)
                        // A file follows the finger; an online video would load for every move.
                        if (s.track.source is Source.File) player.seek((held!! * (player.state.value?.length ?: 0)).toLong())
                    }
                    // The bar can go from under the finger (the phone turns): nothing may stay held then.
                    try {
                        player.scrubbing(true)
                        to(down.position.x)
                        horizontalDrag(down.id) {
                            it.consume()
                            to(it.position.x)
                        }
                    } finally {
                        player.scrubbing(false)
                        held?.let { player.seek((it * (player.state.value?.length ?: 0)).toLong()) }
                        held = null
                        touch(false)
                    }
                }
            },
    ) {
        Canvas(Modifier.fillMaxSize()) {
            val y = size.height / 2
            val thick = (if (held != null) 6.dp else 4.dp).toPx()
            val round = CornerRadius(thick / 2)
            fun line(from: Float, to: Float, color: Color) {
                if (to > from) drawRoundRect(color, Offset(from * size.width, y - thick / 2), Size((to - from) * size.width, thick), round)
            }
            val now = share()
            val ready = if (length <= 0) 0f else (player.buffered.toFloat() / length).coerceIn(0f, 1f)
            // Chapters are separate pieces of the line.
            val gap = 2.dp.toPx() / size.width
            val starts = if (length <= 0) listOf(0f) else (listOf(0f) + s.chapters.map { (it.start * 1000f / length) }.filter { it > gap * 2 && it < 1f }).distinct()
            starts.forEachIndexed { i, from ->
                val a = if (i == 0) 0f else from + gap / 2
                val b = (starts.getOrNull(i + 1) ?: (1f + gap / 2)) - gap / 2
                line(a, b, rest)
                line(a, minOf(b, ready), loaded)
                line(a, minOf(b, now), done)
            }
            if (length > 0) for (p in s.skips) line((p.start * 1000 / length).toFloat().coerceIn(0f, 1f), (p.end * 1000 / length).toFloat().coerceIn(0f, 1f), skipped)
            drawCircle(done, (if (held != null) 10.dp else 6.5.dp).toPx(), Offset((now * size.width).coerceIn(6.5.dp.toPx(), maxOf(6.5.dp.toPx(), size.width - 6.5.dp.toPx())), y))
        }
        held?.let { h ->
            val ms = (h * length).toLong()
            val chapter = s.chapters.lastOrNull { it.start * 1000L <= ms }?.title
            Text(
                listOfNotNull(clock(ms), chapter).joinToString("  "),
                Modifier.layout { m, k ->
                    val p = m.measure(Constraints(maxWidth = k.maxWidth))
                    layout(0, 0) { p.place((h * k.maxWidth - p.width / 2f).roundToInt().coerceIn(0, maxOf(0, k.maxWidth - p.width)), -p.height + 4) }
                }.widthIn(max = 280.dp).background(Color.Black.copy(alpha = 0.78f), Radii.small).padding(horizontal = 10.dp, vertical = 5.dp),
                Prism.type.smallStrong, INK, maxLines = 1,
            )
        }
    }
}

/** The time played, or what is left after a tap on it. */
@Composable
internal fun Clock(player: PrismPlayer, s: Playing, color: Color, end: Boolean, modifier: Modifier = Modifier) {
    val at by rememberPosition(player, s.running)
    var left by remember { mutableStateOf(false) }
    if (!end) return Text(clock(at), modifier, Prism.type.smallStrong, color, maxLines = 1)
    val what = if (left) t("Time left") else t("Length")
    Text(
        if (left) "-" + clock(s.length - at) else clock(s.length),
        modifier.press(Radii.small, label = what) { left = !left }.padding(vertical = 8.dp), Prism.type.smallStrong, color, maxLines = 1,
    )
}

/** Dark under the controls, so they can be read on any picture: the whole of it a little, its edges more. */
@Composable
internal fun Shades(modifier: Modifier = Modifier) = Box(
    modifier.fillMaxSize().drawWithCache {
        val edge = (72.dp.toPx() / size.height).coerceIn(0f, 0.5f)
        val shade = Brush.verticalGradient(0f to Color.Black.copy(alpha = 0.66f), edge to Color.Black.copy(alpha = 0.42f), 1f - edge to Color.Black.copy(alpha = 0.42f), 1f to Color.Black.copy(alpha = 0.66f))
        onDrawBehind { drawRect(shade) }
    },
)

/** A live stream has no length; after a pause a tap goes back to the present. */
@Composable
internal fun LiveMark(player: PrismPlayer, modifier: Modifier = Modifier) {
    val name = t("Go to the live picture")
    Row(
        modifier.defaultMinSize(minHeight = 48.dp).press(Radii.pill, label = name) { player.live() }.padding(horizontal = 8.dp),
        Arrangement.spacedBy(7.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.size(8.dp).background(Prism.colors.danger, CircleShape))
        Text(t("Live"), style = Prism.type.smallStrong, color = INK, maxLines = 1)
    }
}
