package app.prism.mobile.components

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * On or off. Inside a [ListRow] with `onToggle` leave [onChange] out: the whole row is the
 * switch then and the screen reader meets it once.
 */
@Composable
fun Switch(on: Boolean, onChange: ((Boolean) -> Unit)?, modifier: Modifier = Modifier, enabled: Boolean = true, label: String? = null) {
    val c = Prism.colors
    val at by animateFloatAsState(if (on) 1f else 0f, Prism.motion.move(), label = "switch")
    val touch = if (onChange == null) Modifier else Modifier
        .toggleable(on, remember { MutableInteractionSource() }, null, enabled, Role.Switch, onChange)
        .semantics { if (label != null) contentDescription = label }
        .defaultMinSize(48.dp, 48.dp)
    Box(modifier.then(touch), Alignment.Center) {
        Box(
            Modifier.size(50.dp, 30.dp).graphicsLayer { alpha = if (enabled) 1f else 0.45f }
                .background(androidx.compose.ui.graphics.lerp(c.switchOff, c.accentSolid, at), CircleShape),
        ) {
            Box(
                Modifier.padding(3.dp).size(24.dp).graphicsLayer { translationX = 20.dp.toPx() * at }
                    .shadow(2.dp, CircleShape).background(if (on && c.accentSolid.isLight()) c.onAccent else Color.White, CircleShape),
            )
        }
    }
}

private fun Color.isLight() = red * 0.3f + green * 0.59f + blue * 0.11f > 0.75f

/** A choice of two to four short things, all visible. */
@Composable
fun <T> SegmentedControl(options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val c = Prism.colors
    // Large letters: when a word doesn't fit into its part, the choices stand under each other.
    if (LocalDensity.current.fontScale > 1.3f) return BoxWithConstraints(modifier.fillMaxWidth()) {
        val measurer = rememberTextMeasurer()
        val style = Prism.type.smallStrong
        val part = constraints.maxWidth / options.size - with(LocalDensity.current) { 24.dp.toPx() }
        val fits = remember(options.map { it.second }, part, style) { options.all { (_, text) -> text.split(' ').all { measurer.measure(it, style, maxLines = 1).size.width <= part } } }
        if (fits) Segments(options, selected, onSelect, Modifier, enabled) else Column(Modifier.selectableGroup()) {
            for ((value, text) in options) Row(
                Modifier.fillMaxWidth().selectable(value == selected, enabled = enabled, role = Role.RadioButton) { onSelect(value) }.defaultMinSize(minHeight = 48.dp).padding(vertical = 6.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
            ) {
                Text(text, Modifier.weight(1f), Prism.type.bodyMedium, if (enabled) c.text else c.disabled)
                Icon("check", null, Modifier.alpha(if (value == selected) 1f else 0f), 20.dp, c.accent)
            }
        }
    }
    Segments(options, selected, onSelect, modifier, enabled)
}

@Composable
private fun <T> Segments(options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit, modifier: Modifier, enabled: Boolean) {
    val c = Prism.colors
    val index = options.indexOfFirst { it.first == selected }
    val at by animateFloatAsState(index.coerceAtLeast(0).toFloat(), Prism.motion.move(), label = "segment")
    Row(
        modifier.fillMaxWidth().background(c.control, Radii.button).border(1.dp, c.line, Radii.button).padding(4.dp)
            .drawBehind {
                if (index < 0) return@drawBehind
                val each = size.width / options.size
                val r = androidx.compose.ui.geometry.CornerRadius(13.dp.toPx())
                val from = androidx.compose.ui.geometry.Offset(each * at, 0f)
                val area = androidx.compose.ui.geometry.Size(each, size.height)
                drawRoundRect(if (c.dark) c.line2 else c.raised, from, area, r)
                drawRoundRect(c.line2, from, area, r, androidx.compose.ui.graphics.drawscope.Stroke(1.dp.toPx()))
            }
            .selectableGroup(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for ((value, text) in options) {
            val on = value == selected
            Box(
                Modifier.weight(1f).selectable(on, remember { MutableInteractionSource() }, null, enabled, Role.RadioButton) { onSelect(value) }
                    .defaultMinSize(minHeight = 48.dp).padding(6.dp),
                Alignment.Center,
            ) {
                Text(text, style = Prism.type.smallStrong, color = if (!enabled) c.disabled else if (on) c.text else c.text2, maxLines = 2, align = TextAlign.Center)
            }
        }
    }
}

/**
 * A number on a line. [onChange] comes while the finger moves (show it), [onDone] when it's let
 * go (save it). [say] is the value in words for the screen reader.
 */
@Composable
fun Slider(
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    onChange: (Float) -> Unit,
    label: String,
    say: (Float) -> String,
    modifier: Modifier = Modifier,
    step: Float = 0f,
    enabled: Boolean = true,
    onDone: (Float) -> Unit = {},
) {
    val c = Prism.colors
    val span = range.endInclusive - range.start
    fun snap(v: Float): Float {
        val s = if (step > 0) range.start + ((v - range.start) / step).roundToInt() * step else v
        return s.coerceIn(range.start, range.endInclusive)
    }
    val change by rememberUpdatedState(onChange)
    val done by rememberUpdatedState(onDone)
    var width by remember { mutableFloatStateOf(1f) }
    var latest by remember { mutableFloatStateOf(value) }
    val density = LocalDensity.current
    val knob = with(density) { 26.dp.toPx() }
    fun at(x: Float) = snap(range.start + ((x - knob / 2) / (width - knob)).coerceIn(0f, 1f) * span)
    val share = if (span <= 0) 0f else ((value - range.start) / span).coerceIn(0f, 1f)
    Box(
        modifier.fillMaxWidth().height(48.dp)
            .semantics(mergeDescendants = true) {
                contentDescription = label
                stateDescription = say(value)
                progressBarRangeInfo = ProgressBarRangeInfo(value.coerceIn(range), range, if (step > 0) ((span / step).roundToInt() - 1).coerceAtLeast(0) else 0)
                setProgress { v ->
                    val s = snap(v)
                    if (s == value) false else {
                        change(s)
                        done(s)
                        true
                    }
                }
            }
            .then(
                if (!enabled) Modifier else Modifier
                    .pointerInput(range, step) {
                        detectTapGestures { p ->
                            width = size.width.toFloat()
                            at(p.x).let {
                                change(it)
                                done(it)
                            }
                        }
                    }
                    .pointerInput(range, step) {
                        detectHorizontalDragGestures(
                            onDragStart = { width = size.width.toFloat() },
                            onDragEnd = { done(latest) },
                            onDragCancel = { done(latest) },
                        ) { p, _ ->
                            p.consume()
                            at(p.position.x).let {
                                if (it != latest) {
                                    latest = it
                                    change(it)
                                }
                            }
                        }
                    },
            )
            .drawSlider(share, if (enabled) c.accentSolid else c.disabled, c.track, if (c.dark) Color.White else c.raised, c.line2),
    )
}

/** For the only field of a sheet or a dialog: the keyboard comes by itself once the sheet stands. */
@Composable
fun Modifier.ready(on: Boolean = true): Modifier {
    val focus = remember { FocusRequester() }
    LaunchedEffect(on) {
        if (!on) return@LaunchedEffect
        delay(240)
        runCatching { focus.requestFocus() }
    }
    return focusRequester(focus)
}

/** The only thing that came is a new line, wherever the cursor stood. Pasted lines are more than that. */
internal fun ended(old: String, new: String): Boolean {
    if (new.length != old.length + 1) return false
    val same = old.commonPrefixWith(new).length
    return new[same] == '\n' && new.substring(same + 1) == old.substring(same)
}

/**
 * A line of text to fill in. [error] stands below it and is read out; [hint] is an example.
 * [chosen]: what is in it is selected at first, so typing replaces it and a tap goes on in it.
 */
@Composable
fun TextField(
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    label: String? = null,
    hint: String = "",
    help: String? = null,
    error: String? = null,
    icon: String? = null,
    enabled: Boolean = true,
    lines: Int = 1,
    password: Boolean = false,
    mono: Boolean = false,
    keyboard: KeyboardType = KeyboardType.Text,
    action: ImeAction = ImeAction.Done,
    onAction: (() -> Unit)? = null,
    chosen: Boolean = false,
    trailing: @Composable (() -> Unit)? = null,
) {
    val c = Prism.colors
    var marked by remember { mutableStateOf(TextFieldValue(value, if (chosen) TextRange(0, value.length) else TextRange(value.length))) }
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    var shown by rememberSaveable { mutableStateOf(false) }
    val style = (if (mono) Prism.type.mono else Prism.type.body).copy(color = if (enabled) c.text else c.disabled)
    Column(modifier) {
        if (label != null) Text(label, Modifier.padding(bottom = 7.dp), style = Prism.type.smallStrong, color = c.text2)
        BasicTextField(
            if (marked.text == value) marked else marked.copy(value, TextRange(value.length)),
            {
                // Some keyboards write a new line instead of saying that Enter was pressed.
                if (lines == 1 && onAction != null && ended(value, it.text)) onAction() else {
                    marked = it
                    if (it.text != value) onChange(it.text)
                }
            },
            Modifier.fillMaxWidth().semantics {
                if (label != null) contentDescription = label
                if (error != null) error(error)
            },
            enabled, textStyle = style, singleLine = lines == 1, minLines = lines, maxLines = if (lines == 1) 1 else maxOf(lines, 8),
            visualTransformation = if (password && !shown) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = if (password || keyboard == KeyboardType.Uri) false else null, keyboardType = if (password) KeyboardType.Password else keyboard, imeAction = if (lines == 1) action else ImeAction.Default),
            keyboardActions = if (onAction == null) KeyboardActions.Default else KeyboardActions { onAction() },
            interactionSource = source, cursorBrush = SolidColor(c.accent),
        ) { inner ->
            Row(
                Modifier.background(c.quiet, Radii.button)
                    .border(if (focused) 1.5.dp else 1.dp, if (error != null) c.danger else if (focused) c.accent else c.line2, Radii.button)
                    .defaultMinSize(minHeight = 52.dp).padding(start = 16.dp, end = if (trailing != null || password) 4.dp else 16.dp),
                Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
            ) {
                if (icon != null) Icon(icon, null, size = 20.dp, tint = c.text3)
                Box(Modifier.weight(1f).padding(vertical = 14.dp)) {
                    if (value.isEmpty() && hint.isNotEmpty()) Text(hint, style = style, color = c.text3, maxLines = maxOf(lines, 1))
                    inner()
                }
                if (password) IconButton(if (shown) "eye-off" else "eye", if (shown) t("Hide password") else t("Show password"), { shown = !shown })
                trailing?.invoke()
            }
        }
        val note = error ?: help
        if (note != null) Text(note, Modifier.padding(start = 4.dp, top = 7.dp), style = Prism.type.small, color = if (error != null) c.danger else c.text3)
    }
}

@Composable
fun SearchField(value: String, onChange: (String) -> Unit, hint: String, modifier: Modifier = Modifier, onSearch: (() -> Unit)? = null) {
    TextField(
        value, onChange, modifier, hint = hint, icon = "search", action = ImeAction.Search, onAction = onSearch,
        trailing = if (value.isEmpty()) null else {
            { IconButton("close", t("Clear search"), { onChange("") }, iconSize = 18.dp) }
        },
    )
}
