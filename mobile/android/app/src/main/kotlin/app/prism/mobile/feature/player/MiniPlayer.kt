package app.prism.mobile.feature.player

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.floats
import app.prism.mobile.components.press
import app.prism.mobile.core.tr
import app.prism.mobile.feature.files.FileThumbnail
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlin.math.abs
import kotlinx.coroutines.launch

/** The small player's shape; its height is 62 dp and grows with the text. */
private val SHAPE = RoundedCornerShape(20.dp)

/** Where a tap on the small player leads: the page of the video, or the player. */
internal fun Playing.page(): Route = track.page ?: Route("player")

/**
 * The small player over the bottom bar while something plays and no screen shows the whole one.
 * The shell gives it its place. A swipe to the side ends playing.
 */
@Composable
fun MiniPlayer() {
    val player = LocalPlayer
    val nav = LocalNav.current
    val state by player.state.collectAsStateWithLifecycle()
    val motion = Prism.motion
    // Stays drawn while it leaves.
    var last by remember { mutableStateOf(state) }
    if (state != null) last = state
    AnimatedVisibility(
        state != null && player.views == 0,
        enter = fadeIn(motion.fade()) + expandVertically(motion.enter()), exit = fadeOut(motion.fade()) + shrinkVertically(motion.exit()),
    ) { last?.let { Bar(player, it) { nav.visit(it.page()) } } }
}

@Composable
private fun Bar(player: PrismPlayer, s: Playing, open: () -> Unit) {
    val c = Prism.colors
    val at by rememberPosition(player, s.running, 500)
    val aside = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val done = c.accentSolid
    val rest = c.track
    Box(
        Modifier.widthIn(max = 520.dp).fillMaxWidth().testTag("mini")
            .draggable(
                rememberDraggableState { scope.launch { aside.snapTo(aside.value + it) } }, Orientation.Horizontal,
                onDragStopped = { v -> if (abs(aside.value) > 300 || abs(v) > 2200) player.stop() else aside.animateTo(0f) },
            )
            .graphicsLayer {
                translationX = aside.value
                alpha = 1f - (abs(aside.value) / size.width).coerceIn(0f, 0.8f)
            }
            .floats(SHAPE)
            .drawWithContent {
                drawContent()
                if (s.length > 0 && !s.live) {
                    val h = 3.dp.toPx()
                    drawRect(rest, Offset(0f, size.height - h), Size(size.width, h))
                    drawRect(done, Offset(0f, size.height - h), Size(size.width * (at.toFloat() / s.length).coerceIn(0f, 1f), h))
                }
            },
    ) {
        Row(Modifier.defaultMinSize(minHeight = 62.dp).padding(start = 10.dp, end = 4.dp), Arrangement.spacedBy(2.dp), Alignment.CenterVertically) {
            val label = t("Open the player")
            Row(Modifier.weight(1f).press(Radii.control, label = label, shrink = false, onClick = open).padding(vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                val file = s.file
                val shape = RoundedCornerShape(11.dp)
                if (s.track.picture == null && file != null) FileThumbnail(file, 0, null, Modifier.size(if (s.track.music) 42.dp else 66.dp, 42.dp), shape)
                else Thumbnail(s.track.picture, if (s.track.music) "music" else "video", if (s.track.music) "type-audio" else "type-video", width = 66.dp, height = 42.dp, shape = shape)
                Column(Modifier.weight(1f)) {
                    Text(shown(s.track.called), style = Prism.type.bodyStrong, maxLines = 1)
                    val second = when (s.phase) {
                        Phase.Failed -> s.problem?.text?.tr() ?: t("Failed")
                        Phase.Offline -> t("No connection")
                        else -> s.track.by?.let(::shown)
                    }
                    if (!second.isNullOrEmpty()) Text(second, Modifier.semantics { if (s.phase == Phase.Failed) liveRegion = LiveRegionMode.Polite }, Prism.type.small, if (s.phase == Phase.Failed) c.danger else c.text2, maxLines = 1)
                }
            }
            PlayButton(player, s, 48.dp, color = androidx.compose.ui.graphics.Color.Transparent, ink = c.text)
            IconButton("close", t("Stop playing"), player::stop, Modifier.testTag("mini.close"), iconSize = 20.dp, size = 44.dp)
        }
    }
}

/** For screens that need to know how much of their end the small player covers. */
@Composable
fun miniPlayerShown(): Boolean {
    val player = LocalPlayer
    val state by player.state.collectAsStateWithLifecycle()
    return state != null && player.views == 0
}

val MINI_HEIGHT = 62.dp
