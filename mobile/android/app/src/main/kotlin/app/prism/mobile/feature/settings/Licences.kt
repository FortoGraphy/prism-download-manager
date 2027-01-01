package app.prism.mobile.feature.settings

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal const val LICENCE = "licence"

/** Something in the app that others made. */
@Immutable
internal data class Part(val name: String, val version: String, val licence: String, val url: String, val kind: String, val note: String, val text: String) {
    val id get() = "$name $version"
}

/** The parts of the Android app out of `mobile/licences.json`, which both apps share. */
internal fun readParts(json: String): List<Part> {
    val all = JSONObject(json)
    val texts = all.getJSONObject("texts")
    val parts = all.getJSONArray("parts")
    return (0 until parts.length()).map(parts::getJSONObject).filter { p -> p.getJSONArray("platforms").let { l -> (0 until l.length()).any { l.getString(it) == "android" } } }.map { p ->
        Part(p.getString("name"), p.getString("version"), p.getString("licence"), p.getString("url"), p.getString("kind"), p.optString("note"), texts.getString(p.getString("text")))
    }
}

private val GROUPS = listOf("program" to tk("Programs"), "library" to tk("Libraries"), "font" to tk("Fonts"), "crate" to tk("Rust libraries"))
private var known: List<Part>? = null
private val MISSING = tk("The list of licences can't be read.")

@Composable
private fun rememberParts(): Result<List<Part>>? {
    val app = LocalApp.current
    val all by produceState(known?.let { Result.success(it) }) {
        if (value == null) value = withContext(Dispatchers.IO) { runCatching { readParts(app.assets.open("licences.json").use { it.readBytes().decodeToString() }) } }.onSuccess { known = it }
    }
    return all
}

/** Everything of others in the app: what it is, its version and licence; a tap shows the whole text. */
@Composable
internal fun LicencesScreen() {
    val nav = LocalNav.current
    val all = rememberParts()
    var query by rememberSaveable { mutableStateOf("") }
    val shown = remember(all, query) { fold(query.trim()).let { q -> all?.getOrNull()?.filter { q.isEmpty() || q in fold(it.name + " " + it.licence) } } }
    LazyColumn(Modifier.fillMaxSize().testTag("licences"), contentPadding = LocalSpace.current) {
        item(key = "head") {
            Column {
                PageHeader(t("Licences"))
                Text(t("Prism is open source under the MIT licence. It stands on the work of all these people."), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text3)
                SearchField(query, { query = it }, t("Search"), Modifier.padding(horizontal = EDGE, vertical = 4.dp))
            }
        }
        when {
            all == null -> item(key = "wait") { SkeletonRows(8) }
            shown == null -> item(key = "error") { ErrorState(Problem(Problem.plain(MISSING), Fix.NONE, all.exceptionOrNull()?.message)) }
            shown.isEmpty() -> item(key = "none") { EmptyState("search", t("Nothing found")) }
            else -> for ((kind, title) in GROUPS) {
                val group = shown.filter { it.kind == kind }
                if (group.isEmpty()) continue
                item(key = kind, contentType = "title") { GroupTitle(t(title)) }
                items(group, key = { it.kind + it.id }, contentType = { "part" }) { p ->
                    ListRow(p.name, detail = listOf(p.version, p.licence).filter { it.isNotEmpty() }.joinToString(" · "), trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open(LICENCE, "name" to p.id) }
                }
            }
        }
    }
}

/** One part with the whole text of its licence. */
@Composable
internal fun LicenceScreen(id: String) {
    val context = LocalContext.current
    val part = rememberParts()?.getOrNull()?.firstOrNull { it.id == id }
    // Texts have up to 75 KB: by paragraphs only the ones on the screen are laid out.
    val paragraphs = remember(part) { part?.let { listOf(it.note, it.text).filter(String::isNotEmpty).flatMap { t -> t.split(Regex("\n\\s*\n")) } }.orEmpty() }
    SelectionContainer {
        LazyColumn(Modifier.fillMaxSize().testTag("licence"), contentPadding = LocalSpace.current) {
            item(key = "head") {
                Column {
                    PageHeader(part?.name ?: t("Licences"))
                    if (part == null) SkeletonRows(4) else {
                        Text(listOf(part.version, part.licence).filter { it.isNotEmpty() }.joinToString(" · "), Modifier.padding(horizontal = 20.dp), style = Prism.type.smallStrong, color = Prism.colors.accent)
                        if (part.url.isNotEmpty()) ListRow(part.url.removePrefix("https://"), icon = "globe", trailing = { Icon("external", null, size = 18.dp, tint = Prism.colors.text3) }) {
                            runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(part.url))) }
                        }
                    }
                }
            }
            items(paragraphs.size) { i -> Text(paragraphs[i], Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 6.dp), style = Prism.type.small, color = Prism.colors.text2) }
        }
    }
}
