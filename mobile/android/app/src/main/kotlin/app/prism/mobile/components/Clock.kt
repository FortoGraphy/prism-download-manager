package app.prism.mobile.components

import android.os.SystemClock
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.FloatState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.roundToInt

/** Whether somebody is with the screen. What only pleases the eye stands still a while after the last touch. */
object Presence {
    private const val STAYS = 10_000L
    @Volatile private var at = SystemClock.uptimeMillis()

    /** Nobody touched the screen for ten seconds. */
    var calm by mutableStateOf(false)
        private set

    fun touched() {
        at = SystemClock.uptimeMillis()
        if (calm) calm = false
    }

    internal fun look() {
        if (SystemClock.uptimeMillis() - at > STAYS) calm = true
    }
}

/**
 * Seconds for an endless movement, read while drawing only. It asks for a picture just every
 * [gap] ms, so the phone rests in between, and stands while [runs] is off or nobody is there.
 */
@Composable
internal fun rememberClock(runs: Boolean, gap: Long): FloatState {
    val clock = remember { mutableFloatStateOf(0f) }
    val moving = runs && !Presence.calm
    LaunchedEffect(moving, gap) {
        if (!moving) return@LaunchedEffect
        var last = 0L
        while (true) {
            withFrameNanos { now ->
                if (last != 0L) clock.floatValue = (clock.floatValue + min(now - last, 200_000_000L) / 1e9f) % 10_000f
                last = now
            }
            Presence.look()
            delay(gap)
        }
    }
    return clock
}

/**
 * How far something is, for drawing. The small steps of a running download are only drawn, each
 * once; a big one moves. An animation of every step would never end.
 */
@Composable
internal fun rememberShare(fraction: Float?): State<Float> {
    val moves = Prism.motion.moves
    // Less than what can be seen isn't worth a new picture.
    val to = ((fraction ?: 0f) * 1000).roundToInt() / 1000f
    val share = remember { Animatable(to) }
    LaunchedEffect(to) { if (moves && abs(to - share.value) > 0.03f) share.animateTo(to, tween(240, easing = LinearEasing)) else share.snapTo(to) }
    return share.asState()
}
