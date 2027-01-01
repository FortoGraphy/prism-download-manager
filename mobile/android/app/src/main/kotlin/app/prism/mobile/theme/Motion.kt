package app.prism.mobile.theme

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * Movement of the app: short, without overshoot, and always interruptible (springs keep their
 * speed when a new tap changes the target). With [moves] off things only fade, in 120 ms at most.
 */
@Immutable
data class Motion(val moves: Boolean = true, val shadows: Boolean = true) {
    /** Something changes its place or size. */
    fun <T> move(): FiniteAnimationSpec<T> = if (moves) spring(Spring.DampingRatioNoBouncy, 520f) else tween(0)

    /** A sheet or a page comes. */
    fun <T> enter(): FiniteAnimationSpec<T> = if (moves) tween(300, easing = OUT) else tween(0)

    /** A sheet or a page goes. */
    fun <T> exit(): FiniteAnimationSpec<T> = if (moves) tween(200, easing = STANDARD) else tween(0)

    /** Colours and opacity; allowed also without movement. */
    fun <T> fade(): FiniteAnimationSpec<T> = tween(if (moves) 160 else 100)

    companion object {
        val STANDARD = CubicBezierEasing(0.2f, 0f, 0f, 1f)
        val OUT = CubicBezierEasing(0.16f, 1f, 0.3f, 1f)
    }
}

internal val LocalMotion = staticCompositionLocalOf { Motion() }

/** The four moments the phone answers with a tap: nothing else vibrates. */
@Immutable
class Haptics(private val view: View?, private val on: Boolean) {
    /** A download was added. */
    fun added() = play(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.GESTURE_END else HapticFeedbackConstants.VIRTUAL_KEY)

    /** A download finished while the app is open. */
    fun done() = play(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.VIRTUAL_KEY)

    /** Something was held. */
    fun held() = play(HapticFeedbackConstants.LONG_PRESS)

    /** It can't be done. */
    fun refused() = play(if (Build.VERSION.SDK_INT >= 30) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS)

    private fun play(kind: Int) {
        if (on) view?.performHapticFeedback(kind)
    }
}

internal val LocalHaptics = staticCompositionLocalOf { Haptics(null, false) }
