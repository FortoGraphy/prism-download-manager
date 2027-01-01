package app.prism.mobile.feature.player

import android.app.Activity
import android.app.PictureInPictureParams
import android.content.pm.PackageManager
import android.graphics.Rect
import android.os.Build
import android.util.Log
import android.util.Rational
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.ComposeView
import androidx.core.app.PictureInPictureModeChangedInfo
import androidx.core.util.Consumer
import androidx.lifecycle.Lifecycle

/** Whether this phone has picture in picture and the user didn't forbid it to the app. */
internal fun Activity.canPip(): Boolean = packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)

/** The system takes shapes between these two only. */
internal fun pipShape(ratio: Float): Rational = Rational((ratio.coerceIn(0.42f, 2.38f) * 1000).toInt(), 1000)

private fun params(ratio: Float, from: Rect?, auto: Boolean): PictureInPictureParams = PictureInPictureParams.Builder().setAspectRatio(pipShape(ratio)).apply {
    if (from != null && !from.isEmpty) setSourceRectHint(from)
    if (Build.VERSION.SDK_INT >= 31) {
        setAutoEnterEnabled(auto)
        setSeamlessResizeEnabled(true)
    }
}.build()

/** The small window over other apps, by the button. `false` when the system refused it. */
internal fun Activity.enterPip(ratio: Float, from: Rect?): Boolean = try {
    canPip() && enterPictureInPictureMode(params(ratio, from, false))
} catch (e: RuntimeException) {
    // Switched off by the owner of the phone, or a phone that only says it can do it.
    Log.i("Prism", "no picture in picture", e)
    false
}

/**
 * Leaving the app while a video plays keeps it in a small window ([auto]). Says whether the app is
 * in it now. [alone] = the screen draws nothing but the video then; otherwise the video is drawn
 * over everything, whatever screen it was on.
 */
@Composable
internal fun rememberPip(player: PrismPlayer, ratio: Float, auto: Boolean, bounds: () -> Rect?, alone: Boolean): State<Boolean> {
    val activity = LocalActivity.current as? ComponentActivity
    val inside = remember { mutableStateOf(activity?.isInPictureInPictureMode == true) }
    if (activity == null) return inside
    val wants by rememberUpdatedState(auto)
    val shape by rememberUpdatedState(ratio)
    val covers by rememberUpdatedState(!alone)
    LaunchedEffect(activity, auto, ratio) {
        if (!activity.canPip()) return@LaunchedEffect
        try {
            activity.setPictureInPictureParams(params(ratio, bounds(), auto))
        } catch (e: RuntimeException) {
            Log.i("Prism", "no picture in picture", e)
        }
    }
    DisposableEffect(activity) {
        var cover: ComposeView? = null
        val leave = Runnable { if (wants && Build.VERSION.SDK_INT < 31) activity.enterPip(shape, bounds()) }
        val change = Consumer<PictureInPictureModeChangedInfo> { info ->
            inside.value = info.isInPictureInPictureMode
            if (info.isInPictureInPictureMode) {
                if (covers && cover == null) {
                    cover = ComposeView(activity).apply { setContent { Cover(player) } }.also { activity.addContentView(it, ViewGroup.LayoutParams(-1, -1)) }
                }
            } else {
                cover?.let { (it.parent as? ViewGroup)?.removeView(it) }
                cover = null
                // Closed with its cross, not opened again: the user is done with it.
                if (!activity.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) player.pause()
            }
        }
        activity.addOnUserLeaveHintListener(leave)
        activity.addOnPictureInPictureModeChangedListener(change)
        onDispose {
            activity.removeOnUserLeaveHintListener(leave)
            activity.removeOnPictureInPictureModeChangedListener(change)
            cover?.let { (it.parent as? ViewGroup)?.removeView(it) }
            if (Build.VERSION.SDK_INT >= 31 && activity.canPip()) runCatching { activity.setPictureInPictureParams(PictureInPictureParams.Builder().setAutoEnterEnabled(false).build()) }
        }
    }
    return inside
}

@Composable
private fun Cover(player: PrismPlayer) = Box(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) { Picture(player, fill = false) }
