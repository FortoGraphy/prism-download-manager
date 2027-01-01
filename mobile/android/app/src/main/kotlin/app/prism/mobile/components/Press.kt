package app.prism.mobile.components

import android.os.SystemClock
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import app.prism.mobile.core.Problem
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** A second tap sooner than this is the same tap: it never does the thing twice. */
private const val SAME_TAP = 320L

/** Everything that can be pressed goes through here: one feel, one shape, no double tap. */
fun Modifier.press(
    shape: Shape,
    enabled: Boolean = true,
    role: Role? = Role.Button,
    label: String? = null,
    /** Shrinks a little under the finger; off for wide rows, which only light up. */
    shrink: Boolean = true,
    /** For steppers and switches, where quick taps all count. */
    repeatable: Boolean = false,
    onLongClick: (() -> Unit)? = null,
    longLabel: String? = null,
    onClick: () -> Unit,
): Modifier = composed {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val moves = Prism.motion.moves
    val scale by animateFloatAsState(if (pressed && shrink && enabled && moves) 0.97f else 1f, Prism.motion.move(), label = "press")
    val action by rememberUpdatedState(onClick)
    val last = remember { longArrayOf(0) }
    val once = {
        val now = SystemClock.uptimeMillis()
        if (repeatable || now - last[0] >= SAME_TAP) {
            last[0] = now
            action()
        }
    }
    val haptics = Prism.haptics
    val base = graphicsLayer {
        scaleX = scale
        scaleY = scale
    }.clip(shape)
    if (onLongClick == null) {
        base.clickable(source, LocalIndication.current, enabled, label, role, once)
    } else {
        base.combinedClickable(
            source, LocalIndication.current, enabled, label, role, longLabel,
            onLongClick = {
                haptics.held()
                onLongClick()
            },
            onClick = once,
        )
    }
}

/**
 * Runs a slow action of a button and says that it is [busy] meanwhile; pressing again does
 * nothing until it ends. When it breaks, [problem] says why: show it with `ErrorLine`. It is
 * stopped when the screen goes away, so work that must finish belongs to the app's scope.
 */
@Stable
class Doing internal constructor(private val scope: CoroutineScope) {
    var busy by mutableStateOf(false)
        private set

    var problem by mutableStateOf<Problem?>(null)

    fun run(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        problem = null
        scope.launch {
            try {
                block()
            } catch (e: Exception) {
                problem = Problem.of(e)
            } finally {
                busy = false
            }
        }
    }
}

@Composable
fun rememberDoing(): Doing {
    val scope = rememberCoroutineScope()
    val haptics = Prism.haptics
    val doing = remember(scope) { Doing(scope) }
    LaunchedEffect(doing.problem) { if (doing.problem != null) haptics.refused() }
    return doing
}
