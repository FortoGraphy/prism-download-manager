package app.prism.mobile.feature.settings

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.MenuLine
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.Slider
import app.prism.mobile.components.Text
import app.prism.mobile.components.ValueMenu
import app.prism.mobile.components.press
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Choice
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Row as SettingRow
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.feature.downloads.rememberFolderPicker
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.percentSign
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.ACCENTS
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import app.prism.mobile.theme.accentDot
import app.prism.mobile.theme.inkOn
import app.prism.mobile.theme.parseHex
import kotlinx.coroutines.delay

/** One row of the schema, drawn by its kind. [found] came from a search or a link: it lights up. */
@Composable
internal fun SettingRow(row: SettingRow, values: Values, found: Boolean, actions: SettingsActions) {
    val into = remember { BringIntoViewRequester() }
    val light = remember { Animatable(0f) }
    LaunchedEffect(found) {
        if (!found) return@LaunchedEffect
        // After the page has come.
        delay(280)
        into.bringIntoView()
        light.snapTo(1f)
        light.animateTo(0f, tween(2200))
    }
    val soft = Prism.colors.accent.copy(alpha = 0.22f)
    // What does nothing now is weaker; it can be set for later all the same.
    val idle = row.path == "downloads.speedLimit" && !values.flag("downloads.speedLimiterEnabled") || row.path.startsWith("mobile.notify.") && noticesRefused()
    val base = Modifier.bringIntoViewRequester(into).alpha(if (idle) 0.45f else 1f).drawBehind { if (light.value > 0f) drawRect(soft.copy(alpha = soft.alpha * light.value)) }
        .testTag("setting." + row.path.ifEmpty { idOf(row.kind) })
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val title = t(row.title)
    val hint = row.hint?.let { t(it) }
    fun edit(name: String) = nav.open(Route(name, "path" to row.path))
    when (val k = row.kind) {
        is RowKind.Switch -> ListRow(
            title, base, under = hint?.let { { Hint(it) } }, titleLines = 4, on = values.flag(row.path) != k.inverted,
            onToggle = { state.set(row.path, it != k.inverted) },
        )
        is RowKind.Segments -> Segments(base, title, hint, k.choices, k.choices.firstOrNull { values.isAt(row.path, it.value) }?.value) { state.set(row.path, valueOf(it)) }
        is RowKind.Choices -> ValueRow(base, title, hint, k.choices.firstOrNull { values.isAt(row.path, it.value) }?.let { nameOf(it) } ?: values.text(row.path)) { edit(CHOOSE) }
        is RowKind.Number -> NumberRow(base, row, k, title, hint, values.number(row.path).toLong(), { state.set(row.path, it) }) { edit(EDIT) }
        RowKind.Rate -> ValueRow(base, title, hint, rateName(values.number(row.path).toLong())) { edit(EDIT) }
        RowKind.Rates -> ValueRow(base, title, hint, values.list(row.path).joinToString(" · ") { rateName((it as? Number)?.toLong() ?: 0) }, below = true) { edit(EDIT) }
        is RowKind.Slider -> SliderRow(base, title, hint, k, values.number(row.path)) { state.set(row.path, it) }
        is RowKind.Text -> {
            val now = values.text(row.path)
            // The hint already says what an empty one means.
            val empty = if (row.path == "send.alias") deviceName(LocalContext.current) else if (hint == null) t("Not set") else ""
            ValueRow(base, title, hint, if (now.isEmpty()) null else if (k.secret) DOTS else now, below = true, empty = empty) { edit(EDIT) }
        }
        is RowKind.Tags -> {
            val now = values.texts(row.path)
            ValueRow(base, title, hint, if (now.isEmpty()) null else if (k.secret) t("{count} saved", "count" to now.size) else listOfFew(now), below = true, empty = if (hint == null) t("Nothing yet") else "") { edit(EDIT) }
        }
        RowKind.Folder -> FolderSetting(base, row, title, hint, values.text(row.path), usualFolder(row.path, values)) { state.set(row.path, it) }
        RowKind.Accent -> AccentRow(base, title, values, state)
        is RowKind.Sound -> SoundRow(base, title, hint, k.kind, values) { edit(SOUND) }
        is RowKind.Action -> ActionRow(base, title, hint, k.action, actions)
        is RowKind.Screen -> ListRow(title, base, under = hint?.let { { Hint(it, more = false, lines = Int.MAX_VALUE) } }, trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open(k.screen) }
        is RowKind.Link -> LinkRow(base, title, hint, k.url)
        is RowKind.Info -> InfoRow(base, title, hint, k.id)
    }
}

private const val DOTS = "••••••••"

/** The name of a row without a value, for the tests. */
internal fun idOf(kind: RowKind): String = when (kind) {
    is RowKind.Action -> kind.action
    is RowKind.Screen -> kind.screen
    is RowKind.Link -> kind.url
    is RowKind.Info -> kind.id
    else -> ""
}

/** The value a choice stands for, as `set` takes it. */
internal fun valueOf(json: String): Any? = org.json.JSONTokener(json).nextValue()

internal fun nameOf(c: Choice): String = if (c.verbatim) c.title else t(c.title)

internal fun rateName(perSecond: Long): String = if (perSecond <= 0) t("No limit") else formatSpeed(perSecond)

/** "zip, rar, 7z, tar" and how many more there are. */
internal fun listOfFew(all: List<String>, most: Int = 6): String =
    all.take(most).joinToString(", ") { shown(it) } + if (all.size > most) " " + t("and {count} more", "count" to all.size - most) else ""

/**
 * What a row is about, on a line or two. A longer one opens with a tap on it; [more] is off where the
 * row itself opens something that says it whole. A row that leads to a screen gives it the [lines] it needs.
 */
@Composable
internal fun Hint(text: String, modifier: Modifier = Modifier, more: Boolean = true, lines: Int = 2) {
    val c = Prism.colors
    var open by rememberSaveable(text) { mutableStateOf(false) }
    var cut by remember(text) { mutableStateOf(false) }
    val opens = more && (cut || open)
    Row(
        modifier.then(if (opens) Modifier.press(Radii.small, shrink = false, label = if (open) t("Shorten") else t("Whole text")) { open = !open } else Modifier).semantics(mergeDescendants = true) { contentDescription = text },
        Arrangement.spacedBy(4.dp), Alignment.CenterVertically,
    ) {
        androidx.compose.material3.Text(
            text, Modifier.weight(1f, fill = false).clearAndSetSemantics { }, c.text3, style = Prism.type.small, maxLines = if (open) Int.MAX_VALUE else lines, overflow = TextOverflow.Ellipsis,
            onTextLayout = { if (!open) cut = it.hasVisualOverflow },
        )
        if (opens) Icon(if (open) "chevron-up" else "chevron-down", null, size = 14.dp, tint = c.text3)
    }
}

/** A title with its value on the right; long values, and all with large text, stand under it. */
@Composable
internal fun ValueRow(modifier: Modifier, title: String, hint: String?, value: String?, below: Boolean = false, empty: String = "", enabled: Boolean = true, icon: String = if (below) "chevron-right" else "chevrons-up-down", onClick: () -> Unit) {
    val c = Prism.colors
    val under = below || LocalDensity.current.fontScale > 1.3f
    val text = value ?: empty
    Row(
        modifier.fillMaxWidth().press(Radii.small, enabled, shrink = false, onClick = onClick).defaultMinSize(minHeight = 60.dp)
            .padding(horizontal = 16.dp, vertical = 10.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            // Beside the title when both fit on one line, else whole under it: never two columns of broken lines.
            if (under || text.isEmpty()) Text(title, style = Prism.type.bodyMedium)
            else FlowRow(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Arrangement.spacedBy(2.dp), itemVerticalAlignment = Alignment.CenterVertically) {
                Text(title, Modifier.padding(end = 12.dp), style = Prism.type.bodyMedium)
                Text(shown(text), style = Prism.type.small, color = c.text2, maxLines = 1)
            }
            if (under && text.isNotEmpty()) Text(shown(text), style = Prism.type.small, color = if (value == null) c.text3 else c.text2, maxLines = 3)
            // All of it stands in the sheet that opens.
            if (hint != null) Hint(hint, more = false)
        }
        Icon(icon, null, size = if (icon == "chevron-right") 18.dp else 16.dp, tint = c.text3)
    }
}

/** The head of a row whose control needs the whole width under it. */
@Composable
private fun Stacked(modifier: Modifier, title: String, hint: String?, side: String? = null, control: @Composable () -> Unit) {
    val c = Prism.colors
    Column(modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
            Text(title, Modifier.weight(1f), style = Prism.type.bodyMedium)
            if (side != null) Text(side, style = Prism.type.small, color = c.text2)
        }
        if (hint != null) Hint(hint, Modifier.padding(top = 2.dp))
        Box(Modifier.padding(top = 8.dp)) { control() }
    }
}

@Composable
private fun Segments(modifier: Modifier, title: String, hint: String?, choices: List<Choice>, now: String?, onPick: (String) -> Unit) = Stacked(modifier, title, hint) {
    SegmentedControl(choices.map { it.value to nameOf(it) }, now, { v -> if (v != null && v != now) onPick(v) })
}

/** One of a list of which one is picked. */
@Composable
internal fun PickRow(text: String, on: Boolean, modifier: Modifier = Modifier, detail: String? = null, trailing: @Composable (() -> Unit)? = null, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        modifier.fillMaxWidth().press(Radii.control, role = Role.RadioButton, shrink = false, onClick = onClick).background(if (on) c.accentSoft else Color.Transparent, Radii.control)
            .semantics(mergeDescendants = true) { selected = on }.defaultMinSize(minHeight = 52.dp).padding(horizontal = 14.dp, vertical = 8.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(text, style = Prism.type.bodyMedium, color = if (on) c.accent else c.text)
            if (detail != null) Text(detail, style = Prism.type.small, color = c.text3)
        }
        trailing?.invoke()
        if (on) Icon("check", null, size = 20.dp, tint = c.accent) else Box(Modifier.size(20.dp))
    }
}

@Composable
private fun NumberRow(modifier: Modifier, row: SettingRow, kind: RowKind.Number, title: String, hint: String?, value: Long, onChange: (Long) -> Unit, onEdit: () -> Unit) {
    val under = LocalDensity.current.fontScale > 1.3f
    val say = numberName(value, kind.unit)
    val stepper = @Composable { Stepper(say, title, value > kind.min, value < kind.max, { by -> onChange(step(value, by, kind.min, kind.max, kind.step)) }, onEdit) }
    if (under) Stacked(modifier, title, hint) { stepper() }
    else Row(modifier.fillMaxWidth().defaultMinSize(minHeight = 60.dp).padding(horizontal = 16.dp, vertical = 10.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(title, style = Prism.type.bodyMedium)
            if (hint != null) Hint(hint)
        }
        stepper()
    }
}

/** The next whole step: from 17 by tens to 20, not to 27. */
internal fun step(value: Long, by: Int, min: Long, max: Long, step: Long): Long {
    val off = Math.floorMod(value - min, step)
    val next = if (by > 0) value - off + step else if (off > 0) value - off else value - step
    return next.coerceIn(min, max)
}

internal fun numberName(value: Long, unit: String?): String = when (unit) {
    null -> "$value"
    "%" -> percentSign(value.toInt())
    else -> "$value $unit"
}

/** − value +. The value itself opens a field, for numbers far away. */
@Composable
internal fun Stepper(say: String, name: String, less: Boolean, more: Boolean, onStep: (Int) -> Unit, onEdit: (() -> Unit)?) {
    val c = Prism.colors
    Row(Modifier.background(if (c.dark) c.control else Color.White.copy(alpha = 0.82f), Radii.control).border(1.dp, c.line2, Radii.control), verticalAlignment = Alignment.CenterVertically) {
        StepButton("minus", t("Decrease {label}", "label" to name), less) { onStep(-1) }
        Box(
            Modifier.defaultMinSize(minWidth = 44.dp, minHeight = 48.dp).then(if (onEdit == null) Modifier else Modifier.press(Radii.small, label = t("Change"), onClick = onEdit)).padding(horizontal = 4.dp),
            Alignment.Center,
        ) { Text(say, style = Prism.type.smallStrong, maxLines = 1) }
        StepButton("plus", t("Increase {label}", "label" to name), more) { onStep(1) }
    }
}

/** Held, it goes on by itself, faster and faster. */
@Composable
private fun StepButton(icon: String, label: String, enabled: Boolean, onStep: () -> Unit) {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val act by rememberUpdatedState(onStep)
    val live by rememberUpdatedState(enabled)
    // The tap that ends holding must not add one more.
    val held = remember { booleanArrayOf(false) }
    LaunchedEffect(pressed) {
        if (!pressed) return@LaunchedEffect
        held[0] = false
        delay(450)
        var wait = 130L
        while (live) {
            held[0] = true
            act()
            delay(wait)
            if (wait > 30) wait -= 6
        }
    }
    Box(
        Modifier.size(44.dp, 48.dp).clip(Radii.control)
            .clickable(source, androidx.compose.foundation.LocalIndication.current, enabled, role = Role.Button) { if (!held[0]) act() }
            .semantics { contentDescription = label },
        Alignment.Center,
    ) { Icon(icon, null, size = 18.dp, tint = if (enabled) Prism.colors.text2 else Prism.colors.disabled) }
}

@Composable
private fun SliderRow(modifier: Modifier, title: String, hint: String?, kind: RowKind.Slider, value: Double, onDone: (Double) -> Unit) {
    var moving by remember { mutableStateOf(false) }
    var at by remember { mutableFloatStateOf(value.toFloat()) }
    if (!moving && at != value.toFloat()) at = value.toFloat()
    fun say(v: Float) = formatPercent(Math.round(v / kind.max * 100).toDouble())
    Stacked(modifier, title, hint, side = say(at)) {
        Slider(at, kind.min.toFloat()..kind.max.toFloat(), { moving = true; at = it }, title, { say(it) }, step = kind.step.toFloat()) {
            moving = false
            at = it
            // 0.35 and not 0.3499999940395355.
            onDone(Math.round(it * 1000) / 1000.0)
        }
    }
}

/** Where the core puts files while a folder isn't chosen (`send_dir` and the like in the core). */
private fun usualFolder(path: String, values: Values): String? {
    val base = values.text("downloads.defaultDir")
    return when (path) {
        "send.folder" -> "$base/Prism Send"
        "huggingFace.folder" -> "$base/Models"
        // Torrents go where their category says.
        "connection.torrentFolder" -> null
        else -> base
    }
}

/** Where files go: the usual place or a folder picked in the system. */
@Composable
private fun FolderSetting(modifier: Modifier, row: SettingRow, title: String, hint: String?, value: String, usual: String?, onPick: (String) -> Unit) {
    val context = LocalContext.current
    val app = LocalApp.current
    var open by remember { mutableStateOf(false) }
    val pick = rememberFolderPicker(onPick)
    val allow = rememberPublicFolder()
    val main = row.path == "downloads.defaultDir"
    val none = usual?.let(Folders::shown) ?: t("Not set")
    val lost = main && Folders.goesWithApp(app, value)
    val note = if (lost) t("Without access, files go to Prism's own folder. Uninstalling Prism deletes them.") else hint
    Box(modifier) {
        ValueRow(Modifier, title, note, if (lost) t("Prism's own folder") else value.ifEmpty { null }?.let(Folders::shown), below = true, empty = if (usual == null && hint != null) "" else none, icon = "chevrons-up-down") { open = true }
        ValueMenu(open, { open = false }) {
            val public = Folders.public.path
            if (main) {
                MenuItem(Folders.shown(public), { open = false; if (Folders.needsPermission(app)) allow() else onPick(public) }, "folder", value == public)
                val own = Folders.private(context).path
                if (value == own) MenuItem(t("Prism's own folder"), { open = false }, "folder", true)
            } else MenuItem(none, { open = false; onPick("") }, "folder", value.isEmpty())
            if (value.isNotEmpty() && value != public && !(main && value == Folders.private(context).path)) MenuItem(shown(Folders.shown(value)), { open = false }, "folder", true)
            MenuLine()
            MenuItem(t("Choose another folder"), { open = false; pick() }, "folder-open")
        }
    }
}

private val ACCENT_NAMES = mapOf(
    "prism" to "Prism", "cyan" to tk("Cyan"), "emerald" to tk("Emerald"), "amber" to tk("Amber"), "rose" to tk("Rose"), "graphite" to tk("Graphite"),
)

/** The six colours, the saved ones, and one's own. */
@Composable
private fun AccentRow(modifier: Modifier, title: String, values: Values, state: SettingsState) {
    val nav = LocalNav.current
    val now = values.text("appearance.accent").ifEmpty { "prism" }
    val custom = values.text("appearance.customAccent")
    val saved = values.texts("appearance.savedColors").filter { parseHex(it) != null }
    val dark = Prism.colors.dark
    AccentDots(modifier.padding(horizontal = 16.dp, vertical = 12.dp), title) {
        for (name in ACCENTS) Dot(accentDot(name, "", dark), t(ACCENT_NAMES.getValue(name)), now == name) { state.set("appearance.accent", name) }
        for (hex in saved) Dot(parseHex(hex)!!, hex.uppercase(), now == "custom" && custom.equals(hex, true)) {
            state.set("appearance.customAccent", hex)
            state.set("appearance.accent", "custom")
        }
        val own = now == "custom" && saved.none { it.equals(custom, true) }
        Dot(if (own) parseHex(custom) else null, t("Custom"), own) { nav.open(COLOUR) }
    }
}

@Composable
internal fun AccentDots(modifier: Modifier, title: String, dots: @Composable () -> Unit) {
    Column(modifier.fillMaxWidth()) {
        Text(title, Modifier.padding(bottom = 6.dp), style = Prism.type.bodyMedium)
        FlowRow(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) { dots() }
    }
}

private const val SLICES = 60

/** The colour at [part] of the way around, from the last one back to the first. */
private fun around(all: List<Color>, part: Float): Color = (part * all.size).let { at -> lerp(all[at.toInt() % all.size], all[(at.toInt() + 1) % all.size], at % 1f) }

/** One colour; without one a wheel of all of them. */
@Composable
internal fun Dot(colour: Color?, name: String, on: Boolean, onClick: () -> Unit) {
    val c = Prism.colors
    // A sweep gradient has a seam where it closes; thin slices have none.
    val fill = if (colour != null) Modifier.background(colour, CircleShape) else Modifier.clip(CircleShape).drawBehind { for (k in 0 until SLICES) drawArc(around(c.spectrum, k / SLICES.toFloat()), k * 360f / SLICES, 360f / SLICES + 1f, true) }
    Box(
        Modifier.size(48.dp).press(CircleShape, role = Role.RadioButton, onClick = onClick).semantics { contentDescription = name; selected = on },
        Alignment.Center,
    ) {
        Box(Modifier.size(46.dp).border(2.dp, if (on) (if (colour == null) c.accent else colour) else Color.Transparent, CircleShape))
        Box(Modifier.size(36.dp).then(fill).border(1.dp, c.line2, CircleShape), Alignment.Center) {
            if (on) Icon("check", null, size = 18.dp, tint = inkOn(colour ?: c.accentSolid))
            else if (colour == null) Icon("pipette", null, size = 17.dp, tint = Color.White)
        }
    }
}

@Composable
private fun SoundRow(modifier: Modifier, title: String, hint: String?, kind: String, values: Values, onClick: () -> Unit) {
    val app = LocalApp.current
    val choice = SoundChoice.of(kind, values)
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        ValueRow(Modifier.weight(1f), title, hint, choice.name(), below = true, icon = "chevrons-up-down", onClick = onClick)
        IconButton("play", t("Play {name}", "name" to choice.name()), { Sounds.of(app).preview(choice) }, Modifier.padding(end = 6.dp))
    }
}

@Composable
private fun LinkRow(modifier: Modifier, title: String, hint: String?, url: String) {
    val context = LocalContext.current
    val nav = LocalNav.current
    ListRow(title, modifier, detail = hint ?: url.removePrefix("https://"), trailing = { Icon("external", null, size = 18.dp, tint = Prism.colors.text3) }) {
        context.openOutside(url, nav)
    }
}

@Composable
private fun InfoRow(modifier: Modifier, title: String, hint: String?, id: String) {
    val info = rememberDiagnostics()
    val value = when (id) {
        "version" -> app.prism.mobile.BuildConfig.VERSION_NAME
        "ytdlp" -> info.value?.let { toolSays(it.ytdlp, it.toolsKnown) }
        "ffmpeg" -> info.value?.let { toolSays(it.ffmpeg, it.toolsKnown) }
        else -> error("nothing is known about $id")
    }
    val wait = t("Loading…")
    Row(
        modifier.fillMaxWidth().defaultMinSize(minHeight = 60.dp).padding(horizontal = 16.dp, vertical = 10.dp).semantics(mergeDescendants = true) { if (value == null) stateDescription = wait },
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(title, style = Prism.type.bodyMedium)
            if (hint != null) Hint(hint)
        }
        Text(value ?: "…", Modifier.widthIn(max = 180.dp), style = Prism.type.smallStrong, color = Prism.colors.text2, align = androidx.compose.ui.text.style.TextAlign.End)
    }
}

/** What the core advises when a setting can't be saved is only ever "again" here. */
internal fun Problem.plainAgain(): Problem = if (fix == Fix.NONE) this else copy(fix = Fix.RETRY)

/** What others see while Prism Send has no name of its own; `PrismCore` tells the core the same. */
private fun deviceName(context: android.content.Context): String =
    runCatching { android.provider.Settings.Global.getString(context.contentResolver, android.provider.Settings.Global.DEVICE_NAME) }.getOrNull()?.takeIf { it.isNotBlank() } ?: android.os.Build.MODEL
