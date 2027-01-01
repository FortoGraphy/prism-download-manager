package app.prism.mobile.components

import android.os.SystemClock
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import app.prism.mobile.i18n.t
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * The frame of a sheet: from the bottom on a phone, in the middle of a wide window. It closes by
 * a drag down, a tap beside it, the system's back (which it follows) and [onClose]. The shell
 * draws it for screens registered as `Kind.Sheet` or `Kind.Detail`; they only fill it, best with
 * [SheetBody].
 */
@Composable
internal fun SheetFrame(
    visible: MutableTransitionState<Boolean>,
    dialog: Boolean,
    onClose: () -> Unit,
    /** Held like a book, a dialog stays right of the hinge. */
    from: Dp = 0.dp,
    /**
     * What is asked, when it comes by itself: the finger may be on its way to what stood there
     * before, so for a moment nothing here can be pressed.
     */
    sudden: Any? = null,
    /** Only its own buttons and Back close it: a finger that lands beside it was on its way elsewhere. */
    firm: Boolean = false,
    content: @Composable () -> Unit,
) {
    val c = Prism.colors
    val motion = Prism.motion
    val close by rememberUpdatedState(onClose)
    val scope = rememberCoroutineScope()
    val drag = remember { Animatable(0f) }
    var height by remember { mutableFloatStateOf(1f) }
    var pull by remember { mutableFloatStateOf(0f) }
    // What is typed on a keyboard belongs to the sheet, not to the button that opened it.
    val focuses = LocalFocusManager.current
    DisposableEffect(focuses) {
        focuses.clearFocus()
        onDispose { }
    }

    fun settle(velocity: Float): Boolean {
        val away = drag.value > height * 0.3f || (velocity > 1400f && drag.value > 0f)
        if (away) close() else scope.launch { drag.animateTo(0f, spring(dampingRatio = 1f, stiffness = 520f), velocity) }
        return away
    }

    val nested = remember {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                if (drag.value <= 0f || available.y >= 0f) return Offset.Zero
                val used = available.y.coerceAtLeast(-drag.value)
                scope.launch { drag.snapTo(drag.value + used) }
                return Offset(0f, used)
            }

            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
                if (source != NestedScrollSource.UserInput || available.y <= 0f) return Offset.Zero
                scope.launch { drag.snapTo(drag.value + available.y) }
                return Offset(0f, available.y)
            }

            override suspend fun onPreFling(available: Velocity): Velocity {
                if (drag.value <= 0f) return Velocity.Zero
                settle(available.y)
                return available
            }
        }
    }

    Box(Modifier.fillMaxSize().then(if (sudden != null) Modifier.sudden(sudden) else Modifier)) {
        AnimatedVisibility(visible, Modifier.fillMaxSize(), fadeIn(motion.fade()), fadeOut(motion.fade())) {
            Box(Modifier.fillMaxSize().background(c.scrim).pointerInput(firm) { detectTapGestures { if (!firm) close() } })
        }
        if (visible.targetState) {
            PredictiveBackHandler { events ->
                try {
                    events.collect { pull = if (motion.moves) it.progress else 0f }
                    close()
                } catch (e: CancellationException) {
                    pull = 0f
                    throw e
                }
            }
        }
        AnimatedVisibility(
            visible,
            Modifier.align(if (dialog) Alignment.Center else Alignment.BottomCenter).padding(start = from),
            enter = if (!motion.moves) fadeIn(motion.fade()) else if (dialog) fadeIn(motion.fade()) + scaleIn(motion.enter(), 0.96f) else slideInVertically(motion.enter()) { it },
            exit = if (!motion.moves) fadeOut(motion.fade()) else if (dialog) fadeOut(motion.fade()) + scaleOut(motion.exit(), 0.97f) else slideOutVertically(motion.exit()) { it },
        ) {
            val shape = if (dialog) Radii.dialog else Radii.sheet
            Box(
                Modifier
                    .then(if (dialog) Modifier.windowInsetsPadding(WindowInsets.safeDrawing).padding(horizontal = 24.dp, vertical = if (lowWindow()) 8.dp else 24.dp) else Modifier.statusBarsPadding().padding(top = 10.dp).imePadding())
                    .widthIn(max = 560.dp).fillMaxWidth()
                    .graphicsLayer {
                        height = size.height
                        val s = 1f - pull * 0.06f
                        scaleX = s
                        scaleY = s
                        transformOrigin = TransformOrigin(0.5f, if (dialog) 0.5f else 1f)
                        translationY = if (dialog) 0f else drag.value.coerceAtLeast(0f)
                    }
                    .then(if (motion.shadows) Modifier.shadow(28.dp, shape, clip = false) else Modifier)
                    .clip(shape).background(c.overlay).border(1.dp, c.line, shape)
                    // Taps inside must not reach the scrim.
                    .pointerInput(Unit) { detectTapGestures { } }
                    .then(if (dialog || firm) Modifier else Modifier.nestedScroll(nested)),
            ) {
                content()
                if (!dialog && !firm) {
                    // The handle; the whole top edge can be dragged.
                    Box(
                        Modifier.align(Alignment.TopCenter).fillMaxWidth().height(24.dp).draggable(
                            rememberDraggableState { scope.launch { drag.snapTo((drag.value + it).coerceAtLeast(0f)) } },
                            Orientation.Vertical, onDragStopped = { settle(it) },
                        ),
                        Alignment.Center,
                    ) { Box(Modifier.size(38.dp, 4.dp).background(c.line2, Radii.pill)) }
                }
            }
        }
    }
}

/** Takes no taps in the first moment of [what]. */
@Composable
internal fun Modifier.sudden(what: Any): Modifier {
    // Since it is on the screen: what stands in `pointerInput` only begins with the first tap, which
    // would always be lost then.
    val from = remember(what) { SystemClock.uptimeMillis() }
    return pointerInput(what) {
        awaitPointerEventScope {
            while (true) {
                val e = awaitPointerEvent(PointerEventPass.Initial)
                if (SystemClock.uptimeMillis() - from >= SUDDEN) break
                e.changes.forEach { it.consume() }
            }
        }
    }
}

private const val SUDDEN = 900L

/** For a panel that stands in the place of another one: the way back to it. */
val LocalSheetBack = compositionLocalOf<(() -> Unit)?> { null }

/** Whether the whole window is low; the keyboard changes nothing about it. */
@Composable
private fun lowWindow() = LocalConfiguration.current.screenHeightDp < 480

/**
 * The inside of a sheet: a title with Close, the content (it scrolls) and the [footer] with the
 * main button, which stays above the keyboard. Used for `Kind.Detail` too, where it fills the
 * second column of a wide window.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SheetBody(
    title: String,
    /** `null` when there is nothing to close: it stands beside a list by itself. */
    onClose: (() -> Unit)?,
    modifier: Modifier = Modifier,
    actions: @Composable (() -> Unit)? = null,
    footer: @Composable (ColumnScope.() -> Unit)? = null,
    /** Off when the content scrolls itself (a long list). */
    scroll: Boolean = true,
    /** A step back inside the sheet. */
    onBack: (() -> Unit)? = LocalSheetBack.current,
    /** What stands in the place of the title; [title] is still read out. */
    head: @Composable (() -> Unit)? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = Prism.colors
    // A phone on its side: over the keyboard there is hardly room for one field, so there the
    // title and the buttons scroll with the rest.
    val low = lowWindow() && scroll && WindowInsets.isImeVisible
    Column(modifier.fillMaxWidth().semantics { paneTitle = title }.then(if (low) Modifier.verticalScroll(rememberScrollState()) else Modifier)) {
        Row(Modifier.fillMaxWidth().padding(start = if (onBack == null) 20.dp else 14.dp, end = 14.dp, top = if (low) 10.dp else 18.dp, bottom = 4.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
            if (onBack != null) IconButton("arrow-left", t("Back"), onBack, Modifier.testTag("sheet.back"), filled = true, size = 36.dp, iconSize = 18.dp)
            if (head != null) Box(Modifier.weight(1f)) { head() }
            else Box(Modifier.weight(1f)) { UpTo(1.5f) { Text(title, Modifier.semantics { heading() }, style = Prism.type.h2, maxLines = 2) } }
            actions?.invoke()
            if (onClose != null) IconButton("close", t("Close"), onClose, filled = true, size = 36.dp, iconSize = 18.dp)
        }
        Column(
            Modifier.fillMaxWidth().then(if (low) Modifier else Modifier.weight(1f, fill = false)).then(if (scroll && !low) rememberScrollState().let { at -> Modifier.fadeTop { at.value }.verticalScroll(at) } else Modifier)
                // In a column that ends over the system's bar already, nothing is added again.
                .then(if (footer == null) Modifier.navigationBarsPadding().padding(bottom = 16.dp) else Modifier.padding(bottom = 8.dp)),
            content = content,
        )
        if (footer != null) {
            Divider(0.dp)
            Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp, vertical = 14.dp), Arrangement.spacedBy(10.dp), content = footer)
        }
    }
}
