package app.prism.mobile.feature.player

import android.app.Activity
import android.content.pm.ActivityInfo
import android.view.OrientationEventListener
import android.view.WindowManager
import java.lang.ref.WeakReference
import java.util.WeakHashMap
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/** Over the black picture the signs of the status bar are white, also in the light theme. */
@Composable
internal fun WhiteSigns() {
    val activity = LocalActivity.current ?: return
    DisposableEffect(activity) {
        val bars = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
        val before = bars.isAppearanceLightStatusBars
        bars.isAppearanceLightStatusBars = false
        onDispose { bars.isAppearanceLightStatusBars = before }
    }
}

/** While it is drawn, the system's bars are away; a swipe from the edge shows them for a moment. */
@Composable
internal fun HideBars() {
    val activity = LocalActivity.current ?: return
    DisposableEffect(activity) {
        val window = activity.window
        val bars = WindowCompat.getInsetsController(window, window.decorView)
        val before = bars.systemBarsBehavior
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        // Also beside the camera: a picture with a black stripe on one side only looks broken.
        val cutout = window.attributes.layoutInDisplayCutoutMode
        window.attributes = window.attributes.apply { layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES }
        onDispose {
            bars.show(WindowInsetsCompat.Type.systemBars())
            bars.systemBarsBehavior = before
            window.attributes = window.attributes.apply { layoutInDisplayCutoutMode = cutout }
        }
    }
}

/**
 * Turns a phone for the full screen. After the button the phone stays turned until the user holds
 * it that way himself; from then on the system decides again. Large displays never turn: there the
 * picture only fills the window. One for a window, because leaving the full screen has to hold the
 * phone upright longer than the player is on the screen.
 */
internal class Turning private constructor(activity: Activity) {
    private val activity = WeakReference(activity)
    private var asked: Boolean? = null
    private val sensor = object : OrientationEventListener(activity.applicationContext) {
        override fun onOrientationChanged(degrees: Int) {
            if (this@Turning.activity.get()?.isDestroyed != false) disable()
            else if (held(degrees) == asked) free()
        }
    }

    fun wide() = ask(true)

    fun tall() = ask(false)

    private fun ask(wide: Boolean) {
        val a = activity.get() ?: return
        if (a.resources.configuration.smallestScreenWidthDp >= 600 || a.isInMultiWindowMode) return
        asked = wide
        a.requestedOrientation = if (wide) ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE else ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        // Without the sensor nobody would let go of it; the user turns it back with the button.
        if (sensor.canDetectOrientation()) sensor.enable()
    }

    /** The full screen ended by itself or its page is gone. */
    fun freeWide() {
        if (asked == true) free()
    }

    private fun free() {
        asked = null
        sensor.disable()
        activity.get()?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }

    companion object {
        private val all = WeakHashMap<Activity, Turning>()

        fun of(activity: Activity): Turning = all.getOrPut(activity) { Turning(activity) }

        /** Whether the phone is held sideways at these degrees of its sensor; `null` = between, or lying flat. */
        fun held(degrees: Int): Boolean? = when (degrees) {
            in 60..120, in 240..300 -> true
            in 0..25, in 335..359, in 155..205 -> false
            else -> null
        }
    }
}

/** The brightness the user drags on the picture; it belongs to the player and ends with it. */
@Stable
internal class Brightness(private val activity: Activity?) {
    /** 0–1, `null` = as the system has it. */
    var level by mutableStateOf<Float?>(null)
        private set

    fun start(): Float = level ?: activity?.let {
        val now = it.window.attributes.screenBrightness
        if (now >= 0) now else android.provider.Settings.System.getInt(it.contentResolver, android.provider.Settings.System.SCREEN_BRIGHTNESS, 128) / 255f
    } ?: 0.5f

    fun set(to: Float) {
        val v = to.coerceIn(0.01f, 1f)
        level = v
        apply(v)
    }

    fun reset() {
        level = null
        apply(WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE)
    }

    private fun apply(v: Float) {
        val window = activity?.window ?: return
        window.attributes = window.attributes.apply { screenBrightness = v }
    }
}

@Composable
internal fun rememberBrightness(on: Boolean): Brightness {
    val activity = LocalActivity.current
    val b = remember(activity) { Brightness(activity) }
    LaunchedEffect(on) { if (!on && b.level != null) b.reset() }
    DisposableEffect(b) { onDispose { if (b.level != null) b.reset() } }
    return b
}
