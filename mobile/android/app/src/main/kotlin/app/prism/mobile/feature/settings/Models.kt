package app.prism.mobile.feature.settings

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Model
import app.prism.mobile.core.ffi.ModelHit
import app.prism.mobile.feature.downloads.CheckMark
import app.prism.mobile.feature.downloads.How
import app.prism.mobile.feature.downloads.Over
import app.prism.mobile.feature.downloads.OverLine
import app.prism.mobile.feature.downloads.StartButtons
import app.prism.mobile.feature.downloads.rememberOver
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeout
import java.text.NumberFormat

private val NAME = Regex("(datasets/)?[\\w.-]+/[\\w.-]+")

/** "owner/name" or a link opens at once; anything else is searched for. */
internal fun isModel(text: String): Boolean = text.trim().let { s ->
    if ("://" in s) s.none(Char::isWhitespace) && s.length > 12 else NAME.matches(s)
}

private fun line(vararg parts: String?): String = parts.filter { !it.isNullOrBlank() }.joinToString(" · ")

/** What of a model to download. */
internal data class Pick(val model: Model, val variant: String?, val paths: Set<String>) {
    val size: ULong get() = model.files.fold(0uL) { a, f -> if (f.path in paths) a + f.size else a }
    val fits: Boolean get() = model.freeSpace.let { it == null || it > size }

    fun version(label: String): Pick {
        val v = model.variants.firstOrNull { it.label == label } ?: return this
        return copy(variant = label, paths = missing(model, v.files + model.extras))
    }

    fun toggle(path: String): Pick {
        val next = if (path in paths) paths - path else paths + path
        return copy(paths = next, variant = model.variants.firstOrNull { next.isNotEmpty() && missing(model, it.files + model.extras) == next }?.label)
    }

    companion object {
        fun of(m: Model) = Pick(m, m.variant, missing(m, m.files.filter { it.suggested }.map { it.path }))

        /** What isn't here nor in the list yet. */
        private fun missing(m: Model, all: List<String>): Set<String> = all.toSet() - m.files.filter { it.onDisk || it.listed }.map { it.path }.toSet()
    }
}

/** Finding a model on Hugging Face. */
@Composable
internal fun ModelsScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    var text by rememberSaveable { mutableStateOf("") }
    var asked by rememberSaveable { mutableStateOf("") }
    var hits by remember { mutableStateOf<List<ModelHit>?>(null) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    var again by remember { mutableIntStateOf(0) }
    val fix = rememberFix { again++ }
    // Typing settles first; the server isn't asked for every letter.
    LaunchedEffect(text) {
        if (text.trim() == asked || isModel(text)) return@LaunchedEffect
        delay(450)
        asked = text.trim()
    }
    LaunchedEffect(asked, again) {
        hits = null
        problem = null
        try {
            hits = withTimeout(30_000) { app.core.call { it.modelSearch(asked) } }
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    val open = { id: String -> nav.open("model", "source" to id.trim()) }
    LazyColumn(Modifier.fillMaxSize().testTag("models"), contentPadding = LocalSpace.current, horizontalAlignment = Alignment.CenterHorizontally) {
        item("head") { PageHeader(t("Download a model")) }
        item("search") { SearchField(text, { text = it }, t("Model name, link or search"), Modifier.widthIn(max = 720.dp).padding(horizontal = EDGE).testTag("models.search"), onSearch = { if (isModel(text)) open(text) else asked = text.trim() }) }
        if (isModel(text)) {
            item("this") { ListRow(text.trim(), Modifier.widthIn(max = 720.dp).padding(top = 10.dp), t("Open this model"), "model") { open(text) } }
            return@LazyColumn
        }
        item("title") { Column(Modifier.widthIn(max = 720.dp)) { GroupTitle(if (asked.isEmpty()) t("Trending on Hugging Face") else t("Models")) } }
        val all = hits
        when {
            problem != null -> item("problem") { problem?.let { ErrorState(it, onFix = fix) } }
            all == null -> item("wait") { SkeletonRows(6, Modifier.widthIn(max = 720.dp)) }
            all.isEmpty() -> item("none") { EmptyState("search", t("No models found."), detail = t("Try another word.")) }
            else -> items(all, { it.id }) { h ->
                ListRow(
                    shown(h.id), Modifier.widthIn(max = 720.dp).testTag("models.hit"),
                    line(h.task, if (h.gguf) "GGUF" else null, h.downloads?.let { t("{count} downloads", "count" to short(it.toLong()), count = it.toLong()) }, if (h.gated) t("needs a token") else null), "model",
                ) { open(h.id) }
            }
        }
    }
}

/** 1.2M: thousands are enough to compare two models. */
private fun short(n: Long): String = if (n < 10_000) NumberFormat.getInstance(I18n.locale).format(n) else android.icu.text.CompactDecimalFormat.getInstance(I18n.locale, android.icu.text.CompactDecimalFormat.CompactStyle.SHORT).format(n)

/** One model: its versions, and each file by itself. */
@Composable
internal fun ModelSheet(source: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val context = LocalContext.current
    var pick by remember(source) { mutableStateOf<Pick?>(null) }
    var problem by remember(source) { mutableStateOf<Problem?>(null) }
    var again by remember { mutableIntStateOf(0) }
    // The choice outlives a rotation and the app being ended; the model itself is read again.
    var chosen by rememberSaveable(source) { mutableStateOf<List<String>?>(null) }
    var every by rememberSaveable(source) { mutableStateOf<Boolean?>(null) }
    val fix = rememberFix(url = "https://huggingface.co/$source") { again++ }
    val doing = rememberDoing()
    LaunchedEffect(source, again) {
        problem = null
        try {
            val m = withTimeout(45_000) { app.core.call { it.modelOpen(source) } }
            val first = Pick.of(m)
            pick = chosen?.let { kept -> first.copy(paths = kept.toSet(), variant = null).let { p -> m.variants.firstOrNull { first.version(it.label).paths == p.paths }?.let { p.copy(variant = it.label) } ?: p } } ?: first
        } catch (e: Exception) {
            problem = Problem.of(e)
        }
    }
    fun set(p: Pick) {
        pick = p
        chosen = p.paths.toList()
    }
    val p = pick
    val m = p?.model
    SheetBody(shown(m?.id ?: source), { nav.close(entry) }, scroll = false, footer = if (p == null) null else {
        {
            doing.problem?.let { ErrorLine(it, onFix = { f -> doing.problem = null; if (f != Fix.RETRY) fix(f) }) }
            val free = p.model.freeSpace?.let { t("{size} free", "size" to formatBytes(it)) }
            Text(line(if (p.fits) null else t("Not enough free space"), free), style = Prism.type.small, color = if (p.fits) Prism.colors.text2 else Prism.colors.danger)
            val over = rememberOver(p.size)
            if (p.paths.isNotEmpty()) OverLine(over)
            StartButtons(
                if (p.paths.isEmpty()) t("Nothing to download") else t("Download {size}", "size" to formatBytes(p.size)), doing.busy, p.paths.isNotEmpty() && p.fits, over = if (p.paths.isEmpty()) Over.Nothing else over,
            ) { _, how ->
                doing.run {
                    val n = app.core.call { it.modelDownload(p.model, p.paths.toList(), how == How.Mobile, true.takeIf { how == How.Wifi }) }
                    nav.close(entry)
                    app.messages.toast(t("{count} files will wait for their turn", "count" to n.toInt()), "download")
                }
            }
        }
    }) {
        val wrong = problem
        if (m == null) {
            if (wrong != null) ErrorState(wrong, onFix = fix) else SkeletonRows(5)
            return@SheetBody
        }
        val all = every ?: m.variants.isEmpty()
        LazyColumn(Modifier.fillMaxWidth()) {
            item("about") {
                Column(Modifier.padding(horizontal = 20.dp)) {
                    Text(line(if (m.dataset) t("Dataset") else m.task, m.downloads?.let { t("{count} downloads", "count" to short(it.toLong()), count = it.toLong()) }), style = Prism.type.small, color = Prism.colors.text2)
                    if (m.gated) Text(t("This model is gated: accept its terms on its Hugging Face page, then add an access token so Prism can download it."), Modifier.padding(top = 8.dp), style = Prism.type.small, color = Prism.colors.warning)
                }
                PrismButton(t("Open the model’s page"), { runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(m.pageUrl))) }.onFailure { nav.open("browser", "url" to m.pageUrl) } }, Modifier.padding(horizontal = 6.dp), ButtonKind.Ghost, "external", small = true)
            }
            if (m.variants.isNotEmpty()) {
                item("version") { GroupTitle(t("Version")) }
                items(m.variants, { "v" + it.label }) { v ->
                    val on = p.variant == v.label
                    ListRow(
                        v.label, Modifier.testTag("model.version").semantics { selected = on }, line(formatBytes(v.size), if (v.label == m.variant) t("Recommended") else null), selected = on,
                        trailing = { if (on) Icon("check", null, tint = Prism.colors.accent) },
                    ) { set(p.version(v.label)) }
                }
                item("every") { PrismButton(if (all) t("Fewer files") else t("All files ({count})", "count" to m.files.size), { every = !all }, Modifier.padding(horizontal = 6.dp), ButtonKind.Ghost, small = true) }
            }
            if (all) items(m.files, { "f" + it.path }) { f ->
                val here = f.onDisk || f.listed
                val on = f.path in p.paths
                ListRow(
                    shown(f.path), Modifier.semantics { if (!here) selected = on }, line(formatBytes(f.size), if (f.onDisk) t("Already on this device") else if (f.listed) t("Already in your list") else null),
                    trailing = if (here) null else { { CheckMark(if (on) ToggleableState.On else ToggleableState.Off) } }, onClick = if (here) null else { { set(p.toggle(f.path)) } },
                )
            }
        }
    }
}
