package app.prism.mobile.feature.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Chip
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.ffi.Row as SettingRow
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.parseRate
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal const val CHOOSE = "settings.choose"
internal const val EDIT = "settings.edit"

/** The row a sheet is about; the sheet waits while the core starts (after the app was ended). */
@Composable
private fun WithRow(path: String, content: @Composable (SettingRow, Values) -> Unit) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val row = rememberSettings().run { if (schema.isEmpty()) null else row(path) }
    val values = rememberValues()
    if (row == null || values == null) SheetBody(t("Settings"), { nav.close(entry) }) { SkeletonRows(3) } else content(row, values)
}

@Composable
internal fun Hint(text: String?) {
    if (text != null) Text(text, Modifier.padding(horizontal = 20.dp).padding(bottom = 10.dp), style = Prism.type.small, color = Prism.colors.text3)
}

/** Picks one of several values and closes. */
@Composable
internal fun ChooseSheet(path: String) = WithRow(path) { row, values ->
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val scope = rememberCoroutineScope()
    val choices = when (val k = row.kind) {
        is RowKind.Choices -> k.choices
        is RowKind.Segments -> k.choices
        else -> emptyList()
    }
    SheetBody(t(row.title), { nav.close(entry) }) {
        Hint(row.hint?.let { t(it) })
        Column(Modifier.padding(horizontal = 10.dp).selectableGroup()) {
            for (c in choices) PickRow(nameOf(c), values.isAt(path, c.value), Modifier.testTag("choice." + c.value.trim('"'))) {
                state.set(path, valueOf(c.value))
                // The tick moves to the new line first.
                scope.launch {
                    delay(140)
                    nav.close(entry)
                }
            }
        }
    }
}

/** Text, numbers, speeds and lists: written, checked by the core and saved. */
@Composable
internal fun EditSheet(path: String) = WithRow(path) { row, values ->
    when (val k = row.kind) {
        is RowKind.Tags -> TagsSheet(row, k, values)
        is RowKind.Text -> FieldSheet(row, values.text(path), keyboard = keyboardOf(path), secret = k.secret, hint = k.placeholder.orEmpty()) { it.trim() }
        is RowKind.Number -> {
            val range = "${numberName(k.min, null)}–${numberName(k.max, k.unit)}"
            FieldSheet(row, values.number(path).toLong().toString(), keyboard = KeyboardType.Number, help = range) { typed ->
                typed.trim().toLongOrNull()?.takeIf { it in k.min..k.max } ?: throw Refused(t("Enter a number from {min} to {max}.", "min" to k.min, "max" to k.max))
            }
        }
        RowKind.Rate -> FieldSheet(
            row, values.number(path).toLong().let { if (it > 0) formatSpeed(it) else "" }, hint = t("No limit"), help = t("e.g. 500k, 2M, 1.5 MB/s. Empty = unlimited."),
            quick = QUICK_RATES.map { rateName(it) to if (it > 0) formatSpeed(it) else "" }, parse = ::rateOf,
        )
        RowKind.Rates -> RatesSheet(row, values.list(path).map { (it as? Number)?.toLong() ?: 0 })
        else -> error("${row.path} isn't edited in a sheet")
    }
}

/** The typed value can't be used, in words for the user. */
internal class Refused(val why: String) : Exception(why)

/** "2 MB/s" as bytes; empty is no limit and nonsense is refused. */
internal fun rateOf(typed: String): Long {
    val s = typed.trim()
    if (s.isEmpty() || s == "0" || s == t("No limit")) return 0
    val v = parseRate(s)
    if (v <= 0) throw Refused(t("Write the speed like 500k, 2M or 1.5 MB/s."))
    return v
}

private fun keyboardOf(path: String): KeyboardType = when (path) {
    "proxy.address", "huggingFace.endpoint", "mobile.browser.customSearch", "mobile.browser.home" -> KeyboardType.Uri
    else -> KeyboardType.Text
}

@Composable
private fun FieldSheet(
    row: SettingRow, start: String, keyboard: KeyboardType = KeyboardType.Text, secret: Boolean = false, hint: String = "", help: String? = null,
    quick: List<Pair<String, String>> = emptyList(), parse: (String) -> Any?,
) {
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    var text by rememberSaveable { mutableStateOf(start) }
    var refused by remember { mutableStateOf<String?>(null) }
    fun save() {
        val value = try {
            parse(text)
        } catch (e: Refused) {
            refused = e.why
            return
        }
        doing.run {
            state.write(row.path, value)
            nav.close(entry)
        }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        delay(240)
        runCatching { focus.requestFocus() }
    }
    SheetBody(
        t(row.title), { nav.close(entry) },
        footer = {
            doing.problem?.let { ErrorLine(it.plainAgain()) { save() } }
            PrismButton(t("Save"), { save() }, Modifier.fillMaxWidth().testTag("edit.save"), busy = doing.busy)
        },
    ) {
        Hint(row.hint?.let { t(it) })
        TextField(
            text, { text = it; refused = null }, Modifier.padding(horizontal = 20.dp, vertical = 4.dp).focusRequester(focus).testTag("edit.field"),
            hint = hint, help = help, error = refused, password = secret, keyboard = keyboard, onAction = { save() },
        )
        if (quick.isNotEmpty()) FlowRow(Modifier.padding(horizontal = 20.dp, vertical = 10.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) {
            for ((name, value) in quick) Chip(name, text == value, { text = value; refused = null })
        }
    }
}

/** The three quick limits, one under another. */
@Composable
private fun RatesSheet(row: SettingRow, now: List<Long>) {
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    val count = maxOf(3, now.size)
    var texts by rememberSaveable { mutableStateOf(ArrayList(List(count) { i -> now.getOrElse(i) { 0 }.let { if (it > 0) formatSpeed(it) else "" } })) }
    var wrong by remember { mutableStateOf<Pair<Int, String>?>(null) }
    fun save() {
        val rates = texts.mapIndexed { i, s ->
            try {
                rateOf(s)
            } catch (e: Refused) {
                wrong = i to e.why
                return
            }
        }
        doing.run {
            state.write(row.path, rates)
            nav.close(entry)
        }
    }
    SheetBody(
        t(row.title), { nav.close(entry) },
        footer = {
            doing.problem?.let { ErrorLine(it.plainAgain()) { save() } }
            PrismButton(t("Save"), { save() }, Modifier.fillMaxWidth().testTag("edit.save"), busy = doing.busy)
        },
    ) {
        Hint(row.hint?.let { t(it) })
        texts.forEachIndexed { i, s ->
            TextField(
                s, { v -> texts = ArrayList(texts).also { it[i] = v }; wrong = null }, Modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("edit.field.$i"),
                label = t("Limit {number}", "number" to i + 1), hint = t("No limit"), error = wrong?.takeIf { it.first == i }?.second,
                help = if (i == count - 1) t("e.g. 500k, 2M, 1.5 MB/s. Empty = unlimited.") else null,
            )
        }
    }
}

/** What was typed as the values it stands for: one with spaces only in a password. */
internal fun tagsOf(path: String, typed: String, secret: Boolean): List<String> {
    if (secret) return listOf(typed).filter { it.isNotBlank() }
    val dots = path == "capture.extensions" || path == "downloads.openTypes"
    return typed.split(Regex("[,;\\s]+")).map { if (dots) it.removePrefix("*").trimStart('.').lowercase() else it }.filter { it.isNotEmpty() }
}

/** A list: each word is saved as it is added or taken away. */
@Composable
private fun TagsSheet(row: SettingRow, kind: RowKind.Tags, values: Values) {
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    val now = values.texts(row.path)
    var draft by rememberSaveable { mutableStateOf("") }
    var shown by rememberSaveable { mutableStateOf(!kind.secret) }
    var note by remember { mutableStateOf<String?>(null) }
    fun add() {
        val fresh = tagsOf(row.path, draft, kind.secret).filter { it !in now }.distinct()
        note = null
        if (fresh.isEmpty()) {
            draft = ""
            return
        }
        doing.run {
            state.write(row.path, now + fresh)
            draft = ""
            // The core leaves out what it doesn't take; say so instead of losing it silently.
            val kept = Values(state.saved()).texts(row.path)
            fresh.firstOrNull { f -> kept.none { it.equals(f, true) } }?.let {
                note = if (row.path == "downloads.openTypes") t("Prism never opens .{type} files by themselves: they could run a program.", "type" to it) else t("This value can't be used here.")
            }
        }
    }
    SheetBody(
        t(row.title), { nav.close(entry) },
        actions = if (!kind.secret || now.isEmpty()) null else {
            { IconButton(if (shown) "eye-off" else "eye", if (shown) t("Hide passwords") else t("Show passwords"), { shown = !shown }) }
        },
        footer = {
            doing.problem?.let { ErrorLine(it.plainAgain()) { add() } }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
                TextField(
                    draft, { draft = it; note = null }, Modifier.weight(1f).testTag("edit.field"), hint = if (kind.secret) t("Add a password") else kind.placeholder.orEmpty(),
                    password = kind.secret, keyboard = KeyboardType.Uri.takeIf { !kind.secret } ?: KeyboardType.Text, onAction = { add() },
                )
                PrismButton(t("Add"), { add() }, Modifier.testTag("edit.add"), enabled = draft.isNotBlank(), busy = doing.busy)
            }
            note?.let { Text(it, style = Prism.type.small, color = Prism.colors.warning) }
        },
    ) {
        Hint(row.hint?.let { t(it) })
        if (now.isEmpty()) Text(t("Nothing yet"), Modifier.padding(horizontal = 20.dp, vertical = 16.dp), color = Prism.colors.text3)
        Tags(now, shown) { i -> state.set(row.path, now.filterIndexed { n, _ -> n != i }) }
    }
}

@Composable
internal fun ColumnScope.Tags(all: List<String>, shown: Boolean = true, onRemove: (Int) -> Unit) {
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(4.dp)) {
        all.forEachIndexed { i, v -> Chip(if (shown) app.prism.mobile.format.shown(v) else t("password {number}", "number" to i + 1), false, {}, onRemove = { onRemove(i) }) }
    }
}
