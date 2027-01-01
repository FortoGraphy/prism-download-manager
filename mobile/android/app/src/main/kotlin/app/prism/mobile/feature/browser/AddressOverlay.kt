package app.prism.mobile.feature.browser

import android.content.ClipboardManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PlatformImeOptions
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.Text
import app.prism.mobile.components.ambientHere
import app.prism.mobile.core.ffi.Suggestion
import app.prism.mobile.core.ffi.SuggestionKind
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** Bookmarks and pages visited lately that fit what is typed. */
private fun Browser.known(typed: String): List<Suggestion> {
    val q = typed.trim()
    fun fits(title: String, url: String) = title.contains(q, true) || url.substringAfter("://").contains(q, true)
    val marks = bookmarks.filter { fits(it.title, it.url) }.map { Suggestion(SuggestionKind.BOOKMARK, it.title, it.url) }
    val visits = recent.filter { v -> fits(v.title, v.url) && marks.none { it.url == v.url } }.map { Suggestion(SuggestionKind.HISTORY, it.title, it.url) }
    return (marks + visits).take(5)
}

/** In the order of the full answer: the address, own pages, the search. */
private fun List<Suggestion>.plusAround(other: List<Suggestion>) =
    other.filter { it.kind == SuggestionKind.ADDRESS } + this + other.filter { it.kind != SuggestionKind.ADDRESS }

/**
 * Typing an address or words, over the screen it was opened from. The core suggests own pages at
 * once and the search engine's words after them; from a private tab nothing leaves the phone.
 */
@Composable
internal fun AddressOverlay(browser: Browser, start: String, private: Boolean, onClose: () -> Unit, onGo: (String) -> Unit) {
    val c = Prism.colors
    val app = browser.app
    var text by rememberSaveable(stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue(start, TextRange(0, start.length))) }
    // Suggestions are for what was typed; the page's own address isn't a question.
    var found by remember { mutableStateOf<List<Suggestion>>(emptyList()) }
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val go = { what: String ->
        if (what.isNotBlank()) {
            keyboard?.hide()
            onClose()
            onGo(what)
        }
    }
    LaunchedEffect(Unit) {
        focus.requestFocus()
        keyboard?.show()
    }
    LaunchedEffect(text.text) {
        if (text.text.isBlank() || text.text == start) {
            found = emptyList()
            return@LaunchedEffect
        }
        try {
            val typed = text.text
            // The full answer waits for the search engine; what the phone knows itself shows at once.
            found = app.core.call { it.browserSuggest(typed, true) }.let { if (private) it else browser.known(typed).plusAround(it) }
            if (private) return@LaunchedEffect
            delay(90)
            found = app.core.call { it.browserSuggest(typed, false) }.distinctBy { it.kind to it.url to it.title }.take(12)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // The address can be typed without them.
            found = emptyList()
        }
    }
    BackHandler(onBack = onClose)
    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    val title = t("Address and search")
    Column(
        Modifier.fillMaxSize().ambientHere().pointerInput(Unit) { detectTapGestures { } }.semantics { paneTitle = title }
            .padding(start = space.calculateStartPadding(way), end = space.calculateEndPadding(way), top = space.calculateTopPadding()),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.widthIn(max = 760.dp).fillMaxWidth().padding(start = 4.dp, end = 12.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton("arrow-left", t("Back"), onClose)
            Row(
                Modifier.weight(1f).background(c.quiet, Radii.button).border(1.5.dp, c.accent, Radii.button).defaultMinSize(minHeight = 50.dp).padding(start = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (private) Icon("private", t("Private tab"), Modifier.padding(end = 10.dp), size = 20.dp, tint = c.accent)
                Box(Modifier.weight(1f).padding(vertical = 13.dp)) {
                    if (text.text.isEmpty()) Text(t("Search or type an address"), style = Prism.type.body, color = c.text3, maxLines = 1)
                    BasicTextField(
                        text, { text = if (it.text.length > 4000) it.copy(text = it.text.take(4000)) else it },
                        Modifier.fillMaxWidth().focusRequester(focus).testTag("browser.input").semantics { contentDescription = title },
                        textStyle = Prism.type.body.copy(color = c.text), singleLine = true, cursorBrush = SolidColor(c.accent),
                        // "noPersonalizedLearning": the keyboard doesn't learn from private tabs.
                        keyboardOptions = KeyboardOptions(
                            autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go,
                            platformImeOptions = if (private) PlatformImeOptions("noPersonalizedLearning") else null,
                        ),
                        keyboardActions = KeyboardActions { go(text.text) },
                    )
                }
                if (text.text.isNotEmpty()) IconButton("close", t("Clear"), { text = TextFieldValue("") }, iconSize = 18.dp)
            }
        }
        LazyColumn(Modifier.widthIn(max = 760.dp).fillMaxSize(), contentPadding = PaddingValues(top = 4.dp, bottom = space.calculateBottomPadding())) {
            if (text.text.isEmpty() || text.text == start) {
                if (start.isNotEmpty() && text.text.isNotEmpty()) item("copy") {
                    ListRow(t("Copy address"), detail = start, icon = "copy", detailLines = 1) {
                        browser.copy(start)
                        onClose()
                    }
                }
                item("paste") {
                    val context = LocalContext.current
                    // Whether there is a text can be asked without reading it: the system tells the user about reading.
                    val clipboard = context.getSystemService(ClipboardManager::class.java)
                    val has = remember { clipboard.primaryClipDescription?.hasMimeType("text/*") == true }
                    if (has) ListRow(t("Paste and open"), icon = "clipboard") {
                        clipboard.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()?.take(4000)?.let(go)
                    }
                }
            }
            // Before anything is typed: where people mostly go.
            if ((text.text.isEmpty() || text.text == start) && !private) {
                val liked = browser.bookmarks.filter { it.pinned }.ifEmpty { browser.bookmarks }.take(4)
                val been = browser.recent.filter { r -> r.url != start && liked.none { it.url == r.url } }.take(6)
                if (liked.isEmpty() && been.isEmpty() && start.isEmpty()) item("none") {
                    Text(t("Pages you visit or bookmark will be here."), Modifier.padding(horizontal = 20.dp, vertical = 16.dp), Prism.type.body, c.text2)
                }
                if (liked.isNotEmpty()) item("liked") { SectionHeader(t("Bookmarks")) }
                items(liked, { "b" + it.url }) { b -> ListRow(b.title.ifEmpty { Addresses.host(b.url) }, detail = Addresses.host(b.url), titleLines = 1, detailLines = 1, leading = { SiteIcon(browser, Addresses.host(b.url), 40.dp) }) { go(b.url) } }
                if (been.isNotEmpty()) item("been") { SectionHeader(t("Recently visited")) }
                items(been, { "r" + it.url }) { v -> ListRow(v.title.ifEmpty { v.host }, detail = v.host, titleLines = 1, detailLines = 1, leading = { SiteIcon(browser, v.host, 40.dp) }) { go(v.url) } }
            }
            items(found, { "${it.kind}\n${it.url}\n${it.title}" }) { s ->
                val page = s.kind == SuggestionKind.BOOKMARK || s.kind == SuggestionKind.HISTORY
                ListRow(
                    s.title.ifEmpty { s.url }, detail = if (page) s.url.substringAfter("://") else if (s.kind == SuggestionKind.ADDRESS) t("Open the address") else null,
                    icon = when (s.kind) {
                        SuggestionKind.BOOKMARK -> "star"
                        SuggestionKind.HISTORY -> "history"
                        SuggestionKind.ADDRESS -> "globe"
                        SuggestionKind.SEARCH -> "search"
                    },
                    titleLines = 1, detailLines = 1,
                    trailing = if (s.kind != SuggestionKind.SEARCH) null else {
                        { IconButton("insert", t("Edit {name}", "name" to s.title), { text = TextFieldValue(s.title + " ", TextRange(s.title.length + 1)) }, iconSize = 18.dp) }
                    },
                ) { go(s.url) }
            }
        }
    }
}
