package app.prism.mobile.components

import android.content.Context
import android.view.accessibility.AccessibilityManager
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.format.Tone
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay

/** One short message over the bottom of the screen. */
@Stable
class Message internal constructor(
    val id: Long,
    val text: String,
    val icon: String,
    val tone: Tone,
    val action: String?,
    val onAction: (() -> Unit)?,
    internal val tag: String,
    internal val millis: Long,
    /** The user has put it away; for Undo that means no. */
    internal val refused: (() -> Unit)? = null,
) {
    private val since = System.nanoTime()

    /** Nothing but the user puts it away. */
    internal val stands get() = millis == FOR_GOOD

    /** Its time runs also while no screen shows it: a minute later "Undo" would be about something forgotten. */
    internal fun left(millis: Long): Long = millis - (System.nanoTime() - since) / 1_000_000
}

/**
 * Toasts and the undo bar. One shows at a time and a new one replaces the old: what it said has
 * happened already, so nothing is lost with it.
 */
@Stable
class Messages {
    var current by mutableStateOf<Message?>(null)
        private set
    private var next = 0L

    /** "Address copied". For things the user can see happen, no message is needed. */
    fun toast(text: String, icon: String = "check", tone: Tone = Tone.Success, action: String? = null, onAction: (() -> Unit)? = null) {
        say(text, icon, tone, action, onAction, if (action == null) 2500 else 6000)
    }

    private fun say(text: String, icon: String, tone: Tone, action: String?, onAction: (() -> Unit)?, millis: Long) {
        current = Message(next++, text, icon, tone, action, onAction, "toast", millis)
    }

    /** An error that has no better place on the screen. */
    fun problem(problem: Problem, onFix: ((Fix) -> Unit)? = null) {
        val label = if (onFix == null) null else problem.fix.label()
        say(problem.text.tr(), "status-error", Tone.Danger, label, if (label == null) null else ({ onFix?.invoke(problem.fix) }), 5000)
    }

    /** Something was deleted or changed and can be taken back for 6 s (20 s with a screen reader). */
    fun undo(text: String, onUndo: () -> Unit) {
        offer(text, null, onUndo)
    }

    /** The same for what only happens when nobody wants it back; [refused] says that right away. */
    fun offer(text: String, refused: (() -> Unit)?, onUndo: () -> Unit): Message =
        Message(next++, text, "trash", Tone.Neutral, null, onUndo, "undo", UNDO, refused).also { current = it }

    /** What must not go before it was read: it has no time, only its cross and its button. [onAway] is the cross. */
    fun stand(text: String, icon: String, action: String, onAction: () -> Unit, onAway: () -> Unit) {
        current = Message(next++, text, icon, Tone.Neutral, action, onAction, "note", FOR_GOOD, onAway)
    }

    fun dismiss(m: Message? = current) {
        if (current === m) current = null
    }

    /** The user doesn't want to see it any more. */
    fun putAway(m: Message) {
        if (current !== m) return
        current = null
        m.refused?.invoke()
    }

    companion object {
        /** How long there is a way back. */
        const val UNDO = 6000L
    }
}

private const val FOR_GOOD = Long.MAX_VALUE

/** Who listens to the screen needs longer to get to the button. */
fun Context.readingTime(millis: Long): Long =
    if ((getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true) maxOf(millis, 20_000) else millis

@Composable
fun MessageHost(messages: Messages, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val m = messages.current?.takeIf { remember(it) { it.left(context.readingTime(it.millis)) > 0 } }
    // Keeps the last message while it leaves.
    var last by remember { mutableStateOf(m) }
    if (m != null) last = m
    val haptics = Prism.haptics
    LaunchedEffect(m) {
        if (m == null) return@LaunchedEffect
        if (m.tone == Tone.Danger) haptics.refused()
        delay(m.left(context.readingTime(m.millis)))
        messages.dismiss(m)
    }
    val motion = Prism.motion
    AnimatedVisibility(
        m != null, modifier,
        enter = fadeIn(motion.fade()) + if (motion.moves) slideInVertically(motion.enter()) { it / 2 } else fadeIn(motion.fade()),
        exit = fadeOut(motion.fade()) + if (motion.moves) slideOutVertically(motion.exit()) { it / 2 } else fadeOut(motion.fade()),
    ) {
        val shown = last ?: return@AnimatedVisibility
        key(shown.id) {
            MessageBar(shown, { messages.putAway(shown) }) {
                messages.dismiss(shown)
                shown.onAction?.invoke()
            }
        }
    }
}

@Composable
private fun MessageBar(m: Message, onAway: () -> Unit, onAction: () -> Unit) {
    val c = Prism.colors
    val hide = t("Close")
    val word = if (m.onAction == null) null else m.action ?: t("Undo")
    // Beside a long word nothing would be left for the text.
    val under = word != null && word.length * LocalDensity.current.fontScale > 13
    val button: @Composable (Modifier) -> Unit = { PrismButton(word.orEmpty(), onAction, it, ButtonKind.Ghost, small = true) }
    Column(
        // A tap beside "Undo" must not be the one that loses it.
        Modifier.putAway(m, onAway).padding(horizontal = 16.dp).widthIn(max = 520.dp).fillMaxWidth().floats(Radii.card).stays(m)
            .semantics {
                liveRegion = LiveRegionMode.Polite
                dismiss(hide) { onAway(); true }
            }.testTag(m.tag),
    ) {
        Row(Modifier.defaultMinSize(minHeight = 56.dp).padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Icon(m.icon, null, size = 20.dp, tint = c.tone(m.tone))
            Text(m.text, Modifier.weight(1f).padding(vertical = 14.dp), style = Prism.type.bodyMedium, maxLines = 9)
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (word != null && !under) button(Modifier)
                FloatClose(onAway)
            }
        }
        if (under) button(Modifier.align(Alignment.End).padding(end = 4.dp, bottom = 6.dp))
    }
}

/** A thin line that gets shorter until the message goes by itself. */
@Composable
private fun Modifier.stays(m: Message): Modifier {
    if (!Prism.motion.moves || m.stands) return this
    val context = LocalContext.current
    val ink = Prism.colors.accent
    val share = remember(m) { mutableFloatStateOf(1f) }
    LaunchedEffect(m) {
        val all = context.readingTime(m.millis)
        while (share.floatValue > 0f) withFrameNanos { share.floatValue = (m.left(all).toFloat() / all).coerceIn(0f, 1f) }
    }
    return drawWithContent {
        drawContent()
        val high = 3.dp.toPx()
        val from = 16.dp.toPx()
        val y = size.height - high / 2 - 1.dp.toPx()
        if (share.floatValue > 0f) drawLine(ink, Offset(from, y), Offset(from + (size.width - 2 * from) * share.floatValue, y), high, StrokeCap.Round)
    }
}
