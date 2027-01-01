package app.prism.mobile.feature.browser

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SegmentedControl
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.Picking
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade

/** The open pages as pictures, private ones apart. */
@Composable
internal fun TabsScreen() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    BrowserHost(browser)
    // "New tab" stands where the slip of a download would lie.
    Picking(true)
    var private by rememberSaveable { mutableStateOf(browser.startPrivate) }
    val open = browser.tabs.filter { it.private == private }
    var menu by remember { mutableStateOf(false) }
    if (private && open.isNotEmpty()) Covered(LocalActivity.current)
    val new = {
        // The start page is under everything of the browser.
        if (!browser.fresh(private)) nav.stack().getOrNull(1)?.let(nav::close) ?: nav.close(entry)
    }
    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    Column(Modifier.fillMaxSize().padding(start = space.calculateStartPadding(way), end = space.calculateEndPadding(way), top = space.calculateTopPadding()), horizontalAlignment = Alignment.CenterHorizontally) {
        PageHeader(t("Tabs")) {
            Box {
                IconButton("more-vertical", t("More"), { menu = true }, enabled = open.isNotEmpty(), filled = true, size = 44.dp)
                Menu(menu, { menu = false }) {
                    MenuItem(if (private) t("Close private tabs") else t("Close all tabs"), {
                        menu = false
                        browser.closeAll(private)
                    }, "trash", danger = true)
                }
            }
        }
        val normal = browser.tabs.count { !it.private }
        SegmentedControl(
            listOf(false to t("Tabs: {count}", "count" to normal), true to t("Private: {count}", "count" to browser.tabs.size - normal)), private, { private = it },
            Modifier.padding(horizontal = 20.dp, vertical = 6.dp).widthIn(max = 520.dp).fillMaxWidth(),
        )
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                private && !browser.vault.offered -> EmptyState(
                    "private", t("Private tabs need a newer system part"),
                    detail = t("This device's Android System WebView can't keep them apart from normal tabs, so Prism doesn't offer them. Update it in Google Play and open Prism again."),
                )
                browser.reading && !private -> LazyVerticalGrid(GridCells.Adaptive(150.dp), contentPadding = PaddingValues(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    items(4) { Skeleton(Modifier.fillMaxWidth().aspectRatio(0.8f), Radii.card) }
                }
                open.isEmpty() -> EmptyState(
                    if (private) "private" else "tabs", if (private) t("No private tabs") else t("No open tabs"),
                    detail = if (private) t("What you open in them isn't remembered.") else t("Open a page and it stays here, also after you close Prism."),
                )
                else -> Grid(browser, open, private, space.calculateBottomPadding() + 76.dp)
            }
            if (!private || browser.vault.offered) PrismButton(
                if (private) t("New private tab") else t("New tab"), new, Modifier.align(Alignment.BottomCenter).padding(bottom = space.calculateBottomPadding() + 10.dp).testTag("browser.new"), icon = "plus",
            )
            Says(browser, Modifier.align(Alignment.BottomCenter).padding(bottom = space.calculateBottomPadding() + 66.dp))
        }
    }
}

@Composable
private fun Grid(browser: Browser, open: List<BrowserTab>, private: Boolean, bottom: androidx.compose.ui.unit.Dp) {
    val at = remember(private) { open.indexOf(browser.current).coerceAtLeast(0) }
    val state = rememberLazyGridState(initialFirstVisibleItemIndex = (at - 2).coerceAtLeast(0))
    LazyVerticalGrid(
        GridCells.Adaptive(150.dp), Modifier.fillMaxSize(), state, contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = 10.dp, bottom = bottom),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        items(open, { it.id }) { tab -> TabTile(browser, tab, Modifier.animateItem(fadeInSpec = Prism.motion.fade(), placementSpec = Prism.motion.move(), fadeOutSpec = Prism.motion.fade())) }
    }
}

@Composable
private fun TabTile(browser: Browser, tab: BrowserTab, modifier: Modifier) {
    val c = Prism.colors
    val on = browser.current === tab
    val title = tab.title.ifEmpty { tab.host.ifEmpty { t("Empty page") } }
    val close = t("Close the tab {name}", "name" to title)
    Column(
        modifier.testTag("browser.tab").press(Radii.card) { browser.show(tab) }.background(c.raised, Radii.card).border(if (on) 2.dp else 1.dp, if (on) c.accent else c.line, Radii.card)
            .semantics(mergeDescendants = true) {
                contentDescription = "$title, ${tab.host}"
                customActions = listOf(CustomAccessibilityAction(close) {
                    browser.close(tab)
                    true
                })
            },
    ) {
        Row(Modifier.fillMaxWidth().padding(start = 10.dp).height(48.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            SiteIcon(browser, tab.host, 24.dp, picture = tab.icon)
            Text(title, Modifier.weight(1f), style = Prism.type.caption, maxLines = 2)
            IconButton("close", close, { browser.close(tab) }, iconSize = 16.dp)
        }
        // The page itself has round corners in its picture; these are a little rounder and hide them.
        val shape = RoundedCornerShape(topStart = 10.dp, topEnd = 10.dp, bottomStart = 18.dp, bottomEnd = 18.dp)
        Box(Modifier.padding(start = 5.dp, end = 5.dp, bottom = 5.dp).fillMaxWidth().aspectRatio(0.92f).clip(shape).background(c.sunken), Alignment.Center) {
            // Until there is a picture of the page (or in a private tab), it says which site it is.
            Column(Modifier.padding(horizontal = 10.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
                SiteIcon(browser, tab.host, 44.dp, picture = tab.icon)
                if (tab.host.isNotEmpty()) Text(tab.host, style = Prism.type.caption, color = c.text2, maxLines = 1, align = androidx.compose.ui.text.style.TextAlign.Center)
            }
            val context = LocalContext.current
            val request = remember(tab.id, tab.shotTurn) {
                ImageRequest.Builder(context).data(tab.shot ?: browser.shots.file(tab)).memoryCacheKey("tab-${tab.id}-${tab.shotTurn}").crossfade(false).build()
            }
            if (!tab.private || tab.shot != null) AsyncImage(request, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopStart)
        }
    }
}
