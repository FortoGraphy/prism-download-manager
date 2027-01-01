package app.prism.mobile.feature.browser

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.feature.downloads.rememberBegin
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch

/**
 * The row over the page, always there: back, the address, the open pages and the menu. Wide
 * windows ([full]) have room for forward and a new tab too; a phone has them in the menu.
 */
@Composable
internal fun AddressRow(browser: Browser, tab: BrowserTab, on: PageActions, full: Boolean, modifier: Modifier) {
    val c = Prism.colors
    Row(
        modifier.fillMaxWidth().padding(horizontal = if (full) 8.dp else 4.dp),
        Arrangement.spacedBy(if (full) 2.dp else 0.dp), Alignment.CenterVertically,
    ) {
        IconButton("arrow-left", t("Back"), on.back, Modifier.testTag("browser.back"))
        if (full) IconButton("arrow-right", t("Forward"), on.forward, enabled = tab.canForward)
        val shape = RoundedCornerShape(14.dp)
        val label = t("Address: {address}", "address" to tab.host)
        Row(
            Modifier.weight(1f).height(42.dp).background(c.quiet, shape).border(1.dp, c.line, shape), verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier.weight(1f).fillMaxHeight().testTag("browser.address").press(shape, shrink = false, onLongClick = { browser.copy(tab.url) }, longLabel = t("Copy address"), onClick = on.address)
                    .semantics(mergeDescendants = true) { contentDescription = label }.padding(start = 14.dp),
                Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Alignment.CenterVertically,
            ) {
                when {
                    tab.private -> Icon("private", t("Private tab"), size = 16.dp, tint = c.accent)
                    tab.error != null || tab.url.isEmpty() || tab.url == "about:blank" -> Unit
                    tab.secure -> Icon("lock-closed", t("Secure connection"), size = 14.dp, tint = c.text3)
                    else -> Icon("lock-open", t("The connection isn't secure"), size = 15.dp, tint = c.warning)
                }
                Text(tab.host.ifEmpty { if (tab.loading) t("Loading…") else t("Empty page") }, Modifier.weight(1f, fill = false), style = Prism.type.bodyMedium, maxLines = 1, overflow = TextOverflow.StartEllipsis)
            }
            IconButton(if (tab.loading) "close" else "retry", if (tab.loading) t("Stop loading") else t("Load again"), on.reload, iconSize = 18.dp)
        }
        if (full) IconButton("plus", t("New tab"), on.add)
        TabsButton(browser.tabs.count { it.private == tab.private }, on.tabs)
        IconButton("more", t("Browser menu"), on.menu, Modifier.testTag("browser.menu"))
    }
}

/** How much of the page came, as a thin ray under the address. */
@Composable
internal fun LoadLine(tab: BrowserTab) {
    val c = Prism.colors
    val motion = Prism.motion
    // It starts with something, so the tap has an answer at once.
    val part by animateFloatAsState(if (tab.loading) (tab.progress / 100f).coerceIn(0.08f, 1f) else 1f, motion.move(), label = "load")
    val shown by animateFloatAsState(if (tab.loading) 1f else 0f, motion.fade(), label = "loadShown")
    Box(
        Modifier.fillMaxWidth().height(3.dp).drawBehind {
            if (shown <= 0f) return@drawBehind
            val y = size.height / 2
            val x = size.width * part
            drawLine(c.accent.copy(alpha = 0.25f * shown), Offset(0f, y), Offset(x, y), 3.dp.toPx())
            drawLine(c.accent.copy(alpha = shown), Offset(0f, y), Offset(x, y), 2.dp.toPx())
        },
    )
}

// ----- find on page ------------------------------------------------------------------------------

internal fun Browser.stopFinding(tab: BrowserTab) {
    tab.finding = null
    tab.web?.clearMatches()
}

@Composable
internal fun FindRow(browser: Browser, tab: BrowserTab, modifier: Modifier) {
    val c = Prism.colors
    val f = tab.finding ?: return
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    val name = t("Find on page")
    LaunchedEffect(Unit) {
        focus.requestFocus()
        keyboard?.show()
    }
    Row(modifier.fillMaxWidth().padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        val shape = RoundedCornerShape(14.dp)
        Row(Modifier.weight(1f).height(42.dp).background(c.quiet, shape).border(1.dp, c.accentBorder, shape).padding(horizontal = 14.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) {
                if (f.text.isEmpty()) Text(name, style = Prism.type.body, color = c.text3, maxLines = 1)
                BasicTextField(
                    f.text, {
                        tab.finding = Finding(it.take(200))
                        if (it.isEmpty()) tab.web?.clearMatches() else tab.web?.findAllAsync(it.take(200))
                    },
                    Modifier.fillMaxWidth().focusRequester(focus).testTag("browser.find").semantics { contentDescription = name },
                    textStyle = Prism.type.body.copy(color = c.text), singleLine = true, cursorBrush = SolidColor(c.accent),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions {
                        keyboard?.hide()
                        tab.web?.findNext(true)
                    },
                )
            }
            if (f.text.isNotEmpty() && f.done) Text(if (f.count == 0) t("Nothing found") else "${f.at + 1}/${f.count}", style = Prism.type.small, color = if (f.count == 0) c.warning else c.text2, maxLines = 1)
        }
        IconButton("chevron-up", t("Previous match"), { tab.web?.findNext(false) }, enabled = f.count > 0)
        IconButton("chevron-down", t("Next match"), { tab.web?.findNext(true) }, enabled = f.count > 0)
        IconButton("close", t("Close"), {
            keyboard?.hide()
            browser.stopFinding(tab)
        })
    }
}

// ----- what the page plays ---------------------------------------------------------------------

/**
 * Over the corner of a page that has something to download, a pill that says what its tap does:
 * "Download video" when that is what the page has, else the list of what was found. Its icon has one
 * place and never moves; the words left of it fold away when the page is read on, and then the icon
 * leads to the list. Settings can keep only the icon, or none.
 */
@Composable
internal fun FindsButton(browser: Browser, tab: BrowserTab, onOpen: () -> Unit, modifier: Modifier) {
    val settings by LocalApp.current.store.settings.collectAsStateWithLifecycle()
    val now = remember(tab.found) { subject(tab.found) }
    if (settings?.videoButton == false) return
    val wide = tab.words.shown && settings?.videoButtonStyle != "compact"
    // One thing at a time over the bar: Undo or an error, then the slip of a download, then this.
    val said = browser.app.slips.current != null || browser.app.messages.current != null
    val fade = Prism.motion.fade<Float>()
    // Leaving, it still says what it said.
    val last = remember(tab) { arrayOfNulls<Subject>(1) }
    if (now != null) last[0] = now
    AnimatedVisibility(now != null && !said, modifier, enter = fadeIn(fade), exit = fadeOut(fade)) {
        val about = last[0] ?: return@AnimatedVisibility
        val video = about.video
        // Beside other things a video is one row of the list.
        if (video == null) Pill(t("Download from the page"), "download", about.count, about.count > 1, wide, false, onOpen, onOpen)
        else {
            val id = browser.catcher.begun[video.url]
            val items by LocalApp.current.store.items.collectAsStateWithLifecycle()
            val scope = rememberCoroutineScope()
            var waits by remember(tab) { mutableStateOf(false) }
            val b = rememberBegin(id?.let { items[it] }, id == "", if (Addresses.isPlaylist(video.url)) t("Download playlist") else t("Download video"), t("Open video")) { browser.catcher.take(tab, video.url, tab.title, again = true) }
            Pill(b.text, b.icon, about.count, false, wide, b.busy || waits, {
                if (!tab.kept.late) b.go()
                // Its words are about the last video for a moment more: a tap means the one that is there now.
                else if (id == null && !waits) scope.launch {
                    waits = true
                    try {
                        tab.kept.video { tab.found }?.let { if (browser.catcher.begun[it.url] == null) browser.catcher.take(tab, it.url, tab.title, again = true) }
                    } finally {
                        waits = false
                    }
                }
            }, onOpen)
        }
    }
}

private val NUMBER = Regex("\\d+")

/** The same words with the widest number they are going to have: what is counted in them must not make them tremble. */
internal fun widest(text: String): String = text.replace(NUMBER) { "0".repeat(it.value.length.coerceAtLeast(2)) }

/**
 * @param onTap What the words say; the icon alone leads to the list ([onOpen]).
 * @param counts The number of things stands beside the words.
 */
@Composable
private fun Pill(text: String, icon: String, count: Int, counts: Boolean, wide: Boolean, busy: Boolean, onTap: () -> Unit, onOpen: () -> Unit) {
    val c = Prism.colors
    val motion = Prism.motion
    val found = t("Found on this page: {count}", "count" to count)
    Row(
        Modifier.testTag("browser.finds").then(if (motion.shadows) Modifier.shadow(14.dp, Radii.pill, clip = false) else Modifier).clip(Radii.pill).background(c.accentSolid, Radii.pill)
            .press(Radii.pill, shrink = false, onClick = if (wide) onTap else onOpen).semantics(mergeDescendants = true) { contentDescription = if (wide) text else found },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // Everything here grows and shrinks to the left: at the right end stands the icon.
        AnimatedVisibility(
            wide, Modifier.weight(1f, fill = false), enter = fadeIn(motion.fade()) + expandHorizontally(motion.enter(), Alignment.End),
            exit = fadeOut(motion.fade()) + shrinkHorizontally(motion.exit(), Alignment.End),
        ) {
            Row(
                Modifier.animateContentSize(motion.move(), Alignment.CenterEnd).padding(start = 20.dp).clearAndSetSemantics { },
                Arrangement.spacedBy(8.dp), Alignment.CenterVertically,
            ) {
                Box(Modifier.weight(1f, fill = false)) {
                    val type = Prism.type.button.copy(fontFeatureSettings = "tnum")
                    val room = widest(text)
                    if (room != text) Text(room, Modifier.alpha(0f), style = type, maxLines = 1)
                    Text(text, style = type, color = c.onAccent, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                if (counts) Box(Modifier.background(c.onAccent.copy(alpha = 0.2f), Radii.pill).defaultMinSize(32.dp, 26.dp).padding(horizontal = 8.dp), Alignment.Center) {
                    Text(if (count > 99) "99+" else "$count", style = Prism.type.smallStrong, color = c.onAccent, maxLines = 1)
                }
            }
        }
        Box(Modifier.size(52.dp), Alignment.Center) { if (busy) Spinner(20.dp, c.onAccent) else Icon(icon, null, size = 20.dp, tint = c.onAccent) }
    }
}
