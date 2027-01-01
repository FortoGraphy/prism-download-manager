package app.prism.mobile.feature.browser

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.MutableContextWrapper
import android.os.SystemClock
import android.view.ContextThemeWrapper
import android.view.MotionEvent
import android.webkit.WebView
import app.prism.mobile.R
import kotlin.math.abs

/**
 * The web view of one tab. It outlives activities, so its context can be changed under it, and
 * it tells how the page scrolls and when it's pulled down at its very top.
 */
@SuppressLint("ViewConstructor")
internal class PageView(private val base: MutableContextWrapper) : WebView(base) {
    /** By how many pixels the page moved, and where it is. */
    var onMoved: ((by: Int, at: Int) -> Unit)? = null

    /** A finger pushed the page up by more than [far] pixels: somebody reads on. Once for each touch. */
    var onPushed: (() -> Unit)? = null
    var far = Float.MAX_VALUE
    private var pushed = false

    /** How far the page is pulled down, in pixels; `null` when the finger is up, with the last value before. */
    var onPull: ((Float) -> Unit)? = null
    var onPullEnd: ((Float, cancelled: Boolean) -> Unit)? = null

    /** A link was tapped; only for old web views, others hear it from the page's script. */
    var onTapped: (() -> Unit)? = null

    /** When a finger was last put on the page. */
    var touchedAt = 0L
        private set

    private var armedAt = Float.NaN
    private var downX = 0f
    private var downY = 0f
    private var x = 0f
    private var y = 0f
    private var fingers = false
    private var pulled = 0f

    /** Windows a page needs (lists to choose from, dates) belong to the activity it's shown in. */
    fun host(activity: Activity?, dark: Boolean) {
        base.baseContext = themed(activity ?: base.applicationContext, dark)
    }

    override fun onScrollChanged(l: Int, t: Int, oldl: Int, oldt: Int) {
        super.onScrollChanged(l, t, oldl, oldt)
        if (t != oldt) onMoved?.invoke(t - oldt, t)
    }

    // The web view calls it only with what the page itself, or a box in it, didn't use.
    override fun onOverScrolled(scrollX: Int, scrollY: Int, clampedX: Boolean, clampedY: Boolean) {
        super.onOverScrolled(scrollX, scrollY, clampedX, clampedY)
        if (fingers && clampedY && scrollY <= 0 && this.scrollY <= 0 && armedAt.isNaN() && y - downY > abs(x - downX) * 1.5f && y > downY) armedAt = y
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        x = e.x
        y = e.y
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                touchedAt = SystemClock.uptimeMillis()
                downX = x
                downY = y
                fingers = true
                armedAt = Float.NaN
                pulled = 0f
                pushed = false
            }
            // Two fingers zoom.
            MotionEvent.ACTION_POINTER_DOWN -> {
                fingers = false
                end(true)
            }
            MotionEvent.ACTION_MOVE -> if (!armedAt.isNaN()) {
                pulled = (y - armedAt).coerceAtLeast(0f)
                if (scrollY > 0) end(true) else onPull?.invoke(pulled)
            } else if (fingers && !pushed && downY - y > maxOf(far, abs(x - downX) * 1.5f)) {
                pushed = true
                onPushed?.invoke()
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                fingers = false
                if (e.actionMasked == MotionEvent.ACTION_UP && hitTestResult.type != HitTestResult.UNKNOWN_TYPE) onTapped?.invoke()
                end(e.actionMasked == MotionEvent.ACTION_CANCEL)
            }
        }
        return super.onTouchEvent(e)
    }

    private fun end(cancelled: Boolean) {
        if (armedAt.isNaN()) return
        armedAt = Float.NaN
        onPullEnd?.invoke(pulled, cancelled)
        pulled = 0f
    }

    companion object {
        /** Pages ask whether the look is dark; the web view reads it from the theme of its context. */
        fun themed(context: Context, dark: Boolean): Context =
            ContextThemeWrapper(context, if (dark) R.style.Prism_Page_Dark else R.style.Prism_Page_Light)
    }
}
