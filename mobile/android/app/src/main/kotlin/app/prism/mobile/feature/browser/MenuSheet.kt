package app.prism.mobile.feature.browser

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.createBitmap
import androidx.core.graphics.drawable.IconCompat
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Slider
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.format.percentSign
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Links
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** Everything about the page and the browser. Over the start page only what makes sense there. */
@Composable
internal fun MenuSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val context = LocalContext.current
    val close = { nav.close(entry) }
    // The page is under the sheet, not only somewhere among the tabs.
    val tab = browser.current.takeIf { nav.top.route.name == Browser.PAGE }
    var sizes by rememberSaveable { mutableStateOf(false) }
    var more by rememberSaveable { mutableStateOf(false) }
    fun then(block: () -> Unit) {
        close()
        block()
    }
    SheetBody(tab?.let { it.host.ifEmpty { t("Empty page") } } ?: t("Prism Browser"), close) {
        if (tab != null) {
            val web = Addresses.isWeb(tab.url)
            val starred = browser.bookmarked(tab.url)
            // All as tall as the tallest.
            Row(Modifier.padding(horizontal = 20.dp, vertical = 8.dp).height(IntrinsicSize.Max), Arrangement.spacedBy(8.dp)) {
                Quick("home", t("Home"), Modifier.weight(1f).testTag("browser.home")) { nav.home(Tab.Browser) }
                Quick("arrow-right", t("Forward"), Modifier.weight(1f), enabled = tab.canForward) { then { browser.forward(tab) } }
                Quick(if (starred) "star-filled" else "star", if (starred) t("Saved") else t("Bookmark"), Modifier.weight(1f).testTag("browser.star"), on = starred, enabled = web) {
                    if (starred) browser.bookmarks.firstOrNull { it.url == tab.url }?.let(browser::deleteBookmark)
                    else browser.saveBookmark(tab.url, tab.title.ifEmpty { tab.host }, pinned = false, said = t("Added to bookmarks"))
                    close()
                }
                Quick("share", t("Share"), Modifier.weight(1f), enabled = web) { then { share(context, tab.url, tab.title) } }
            }
            Group(buildList {
                add {
                    val found = counted(tab.finds).size
                    ListRow(
                        t("On this page"), Modifier.testTag("browser.menu.finds"),
                        detail = if (tab.finds.isEmpty()) t("No videos or files found yet") else if (found == 0) t("Only pictures") else t("Videos and files to download"),
                        icon = "beam", iconTint = Prism.colors.accent, trailing = if (tab.finds.isEmpty()) null else { { Number(if (found == 0) tab.finds.size else found) } },
                    ) { nav.replace(Route(FINDS)) }
                }
                if (Addresses.isYouTube(tab.url) && nav.has("tube")) add { ListRow(t("Open in Prism Tube"), icon = "play") { then { nav.open("tube", "url" to tab.url) } } }
            })
        }
        val offered = browser.vault.offered
        Group(listOfNotNull(
            // On the start page a new tab would be the same page again.
            if (tab == null && nav.top.route.name == Tab.Browser.route && !browser.startPrivate && !browser.hasHome) null else ({
                ListRow(t("New tab"), icon = "plus") {
                    nav.closeSheets()
                    if (!browser.fresh(false)) nav.stack().getOrNull(1)?.let(nav::close)
                }
            }),
            {
                ListRow(
                    t("New private tab"), Modifier.testTag("browser.private"), detail = if (offered) null else t("This device's Android System WebView can't keep them apart from normal tabs."), icon = "private", enabled = offered,
                ) {
                    nav.closeSheets()
                    if (!browser.fresh(true)) nav.stack().getOrNull(1)?.let(nav::close)
                }
            },
            { ListRow(t("Bookmarks"), icon = "star") { then { nav.open(LIBRARY) } } },
            { ListRow(t("History"), icon = "history") { then { nav.open(LIBRARY, "at" to "history") } } },
        ))
        // What is needed now and then doesn't stand in the way of the rest.
        Group(listOf {
            ListRow(
                t("More options"), Modifier.testTag("browser.more"), detail = if (more || tab == null) null else t("Find on page, desktop site, text size…"), icon = "options",
                trailing = { Icon(if (more) "chevron-up" else "chevron-down", null, size = 18.dp, tint = Prism.colors.text3) },
            ) { more = !more }
        })
        if (more && tab != null) Group(buildList {
            add { ListRow(t("Find on page"), Modifier.testTag("browser.menu.find"), icon = "search", enabled = tab.web != null) { then { tab.finding = Finding() } } }
            if (Addresses.isWeb(tab.url)) add { ListRow(t("Copy address"), icon = "copy") { then { browser.copy(tab.url) } } }
            add { ListRow(t("Desktop site"), Modifier.testTag("browser.desktop"), icon = "monitor", on = tab.desktop, onToggle = { browser.desktop(tab, it) }) }
            if (Addresses.isWeb(tab.url)) {
                add {
                    val pinned = browser.bookmarks.any { it.url == tab.url && it.pinned }
                    ListRow(t("On the start page"), icon = "pin", on = pinned, onToggle = { browser.saveBookmark(tab.url, tab.title.ifEmpty { tab.host }, it) })
                }
                if (ShortcutManagerCompat.isRequestPinShortcutSupported(context)) add {
                    ListRow(t("Add to the home screen"), icon = "phone") {
                        then { if (!pin(context, browser, tab)) browser.say(t("This device's home screen doesn't take shortcuts."), "info", app.prism.mobile.format.Tone.Info) }
                    }
                }
            }
        })
        if (more) Group(buildList {
            add {
                Column {
                    ListRow(
                        t("Text size"), icon = "text-size",
                        trailing = {
                            Text(percentSign(browser.prefs.textSize), style = Prism.type.body, color = Prism.colors.text3)
                            Icon(if (sizes) "chevron-up" else "chevron-down", null, size = 18.dp, tint = Prism.colors.text3)
                        },
                    ) { sizes = !sizes }
                    if (sizes) TextSize(browser)
                }
            }
            if (browser.canDarken) add {
                ListRow(
                    t("Dark pages"), detail = t("In the dark look, pages without one of their own are darkened too"), icon = "moon", on = browser.prefs.darkPages,
                    onToggle = {
                        browser.prefs.darkPages = it
                        browser.restyle()
                    },
                )
            }
            if (browser.prefs.youTube != YouTube.Ask && nav.has("tube")) add {
                ListRow(t("YouTube links open in Prism Tube"), icon = "play", on = browser.prefs.youTube == YouTube.Tube, onToggle = { browser.prefs.youTube = if (it) YouTube.Tube else YouTube.Web })
            }
        })
        if (more) Group(listOf(
            { ListRow(t("Clear browsing data"), icon = "trash") { nav.replace(Route("browser.clear")) } },
            { ListRow(t("Browser settings"), icon = "settings") { then { nav.open("settings", "at" to "prismBrowser") } } },
        ))
    }
}

/** Rows that belong together, on one surface. */
@Composable
internal fun Group(rows: List<@Composable () -> Unit>) = Card(Modifier.padding(horizontal = 20.dp, vertical = 6.dp)) {
    rows.forEachIndexed { i, row ->
        if (i > 0) Divider(54.dp)
        row()
    }
}

/** How many, at the end of a row. */
@Composable
private fun Number(n: Int) {
    val c = Prism.colors
    Text("$n", Modifier.background(c.accentSoft, Radii.small).padding(horizontal = 9.dp, vertical = 3.dp), style = Prism.type.smallStrong, color = c.accent)
}

/** One of the four things done most, with its name under the icon. */
@Composable
private fun Quick(icon: String, text: String, modifier: Modifier, on: Boolean = false, enabled: Boolean = true, onClick: () -> Unit) {
    val c = Prism.colors
    val ink = if (!enabled) c.disabled else if (on) c.accent else c.text
    Column(
        modifier.fillMaxHeight().press(Radii.button, enabled, onClick = onClick).background(if (on) c.accentSoft else c.quiet, Radii.button).border(1.dp, if (on) c.accentBorder else c.line, Radii.button)
            .defaultMinSize(minHeight = 72.dp).padding(horizontal = 4.dp, vertical = 12.dp).semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(7.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        Icon(icon, null, size = 22.dp, tint = ink)
        // Four in a row: with the largest letters of the phone the words would break in the middle.
        val density = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale.coerceAtMost(1.25f))) {
            Text(text, style = Prism.type.caption, color = if (enabled) c.text2 else c.disabled, maxLines = 2, align = TextAlign.Center)
        }
    }
}

@Composable
private fun TextSize(browser: Browser) {
    var at by remember { mutableFloatStateOf(browser.prefs.textSize.toFloat()) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)) {
        Slider(at, 50f..200f, { at = it }, t("Text size"), { percentSign(it.toInt()) }, step = 10f, onDone = {
            browser.prefs.textSize = it.toInt()
            browser.restyle()
        })
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            Text(percentSign(at.toInt()), style = Prism.type.smallStrong, color = Prism.colors.text2)
            PrismButton(t("Normal size"), {
                at = 100f
                browser.prefs.textSize = 100
                browser.restyle()
            }, kind = ButtonKind.Ghost, small = true, enabled = at != 100f)
        }
    }
}

/** A shortcut to the page on the phone's home screen; the system asks about it. */
private fun pin(context: Context, browser: Browser, tab: BrowserTab): Boolean {
    val name = tab.title.ifEmpty { tab.host }.take(40)
    val icon = tab.icon ?: browser.shots.icon(tab.host).takeIf { it.exists() }?.let { BitmapFactory.decodeFile(it.path) }
    val shortcut = ShortcutInfoCompat.Builder(context, "page:" + tab.url.hashCode()).setShortLabel(name).setLongLabel(name)
        .setIcon(IconCompat.createWithAdaptiveBitmap(tile(tab.host, icon))).setIntent(Links.intent(context, Route("browser", "url" to tab.url))).build()
    return ShortcutManagerCompat.requestPinShortcut(context, shortcut, null)
}

/** Icons of sites are small; on the home screen they stand on a tile, or their letter does. */
private fun tile(host: String, icon: Bitmap?): Bitmap {
    val b = createBitmap(216, 216)
    val canvas = Canvas(b)
    canvas.drawColor(Color(0xFF14151C).toArgb())
    if (icon != null) canvas.drawBitmap(icon, null, RectF(66f, 66f, 150f, 150f), Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
    else canvas.drawText(host.firstOrNull { it.isLetterOrDigit() }?.uppercase() ?: "·", 108f, 136f, Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color(0xFF8E8CFF).toArgb()
        textSize = 82f
        textAlign = Paint.Align.CENTER
        typeface = Typeface.DEFAULT_BOLD
    })
    return b
}

/** Deletes what the browser keeps. Open private tabs aren't touched; theirs goes with them. */
@Composable
internal fun ClearSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val close = { nav.close(entry) }
    var history by rememberSaveable { mutableStateOf(true) }
    var sites by rememberSaveable { mutableStateOf(false) }
    var cache by rememberSaveable { mutableStateOf(true) }
    var hours by rememberSaveable { mutableStateOf(0) }
    val doing = rememberDoing()
    SheetBody(
        t("Clear browsing data"), close,
        footer = {
            PrismButton(t("Clear"), {
                doing.run {
                    browser.clear(history, if (hours == 0) 0L else System.currentTimeMillis() - hours * 3_600_000L, sites, cache)
                    close()
                    browser.say(t("Browsing data cleared"), "trash")
                }
            }, Modifier.fillMaxWidth().testTag("browser.clear"), kind = ButtonKind.Danger, enabled = history || sites || cache, busy = doing.busy)
        },
    ) {
        doing.problem?.let { app.prism.mobile.components.ErrorLine(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
        Group(listOf(
            {
                Column {
                    ListRow(t("History"), detail = t("Visited pages and suggestions from them"), icon = "history", on = history, onToggle = { history = it })
                    if (history) androidx.compose.foundation.layout.FlowRow(Modifier.padding(start = 16.dp, end = 16.dp, top = 2.dp, bottom = 14.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
                        for ((h, name) in listOf(1 to t("Last hour"), 24 to t("Last day"), 24 * 7 to t("Last week"), 0 to t("Everything"))) app.prism.mobile.components.Chip(name, hours == h, { hours = h })
                    }
                }
            },
            { ListRow(t("Cookies and data of sites"), detail = t("You will be signed out everywhere in the browser"), icon = "user", on = sites, onToggle = { sites = it }) },
            { ListRow(t("Saved parts of pages"), detail = t("Pictures and files kept so that pages load faster"), icon = "images", on = cache, onToggle = { cache = it }) },
        ))
        Text(t("Bookmarks, open tabs and downloads stay."), Modifier.padding(horizontal = 20.dp, vertical = 10.dp), style = Prism.type.small, color = Prism.colors.text3)
    }
}
