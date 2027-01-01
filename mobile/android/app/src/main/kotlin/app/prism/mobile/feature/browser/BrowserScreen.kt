package app.prism.mobile.feature.browser

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ActionTile
import app.prism.mobile.components.SettingsButton
import app.prism.mobile.feature.onboarding.WelcomeMemory
import app.prism.mobile.feature.player.LocalPlayer
import app.prism.mobile.feature.player.page
import app.prism.mobile.format.inside
import app.prism.mobile.format.shown
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Menu
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.components.ready
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Bookmark
import app.prism.mobile.format.formatAgo
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** The start page: the address, Prism Tube, pinned pages and what was visited last. */
@Composable
internal fun StartScreen() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    // Opened by its tab the page begins anew: at its top, and with nothing being written.
    var typing by key(nav.visits) { rememberSaveable { mutableStateOf(false) } }
    val scroll = key(nav.visits) { rememberScrollState() }
    val wish = nav.wish(Tab.Browser)
    LaunchedEffect(wish) {
        val url = wish?.get("url") ?: return@LaunchedEffect
        nav.granted(Tab.Browser)
        browser.visit(url)
    }
    LaunchedEffect(Unit) {
        browser.refresh()
        // After the first frames, so the start page itself never waits.
        kotlinx.coroutines.delay(400)
        browser.warm()
        // This page comes again after every other one, also after the one where the user has signed in.
        browser.lookAtAccount()
    }
    BrowserHost(browser)
    val private = browser.startPrivate
    Column(
        Modifier.fillMaxSize().verticalScroll(scroll).padding(LocalSpace.current),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        PageHeader(if (private) t("Private tabs") else t("Prism Browser")) {
            if (!private) AccountButton(browser.signedIn) { nav.open(ACCOUNT) }
            TabsButton(browser.tabs.count { it.private == private }, { nav.open(TABS) }, filled = true)
            SettingsButton()
        }
        Column(Modifier.widthIn(max = 720.dp)) {
            Field { typing = true }
            browser.notice?.let { n ->
                ErrorLine(Problem(n.text, n.fix), Modifier.padding(start = EDGE, end = EDGE, top = 12.dp)) { browser.library { browser.reopen() } }
            }
            if (private) {
                Continue(browser, private = true)
                PrivateNote { browser.startPrivate = false }
            } else Normal(browser)
            Spacer(Modifier.height(20.dp))
        }
    }
    if (typing) AddressOverlay(browser, "", private, { typing = false }) { browser.go(it, private) }
}

/** The margin of the page. */
private val EDGE = 20.dp

/** Looks like the field it opens. */
@Composable
private fun Field(onClick: () -> Unit) {
    val c = Prism.colors
    val hint = t("Search or type an address")
    Row(
        Modifier.padding(horizontal = EDGE, vertical = 4.dp).fillMaxWidth().testTag("browser.address").press(Radii.button, shrink = false, onClick = onClick)
            .background(c.raised, Radii.button).border(1.dp, c.line2, Radii.button).defaultMinSize(minHeight = 54.dp).padding(horizontal = 16.dp)
            .semantics(mergeDescendants = true) {},
        Arrangement.spacedBy(10.dp), Alignment.CenterVertically,
    ) {
        Icon("search", null, size = 20.dp, tint = c.text3)
        Text(hint, Modifier.weight(1f).padding(vertical = 14.dp), style = Prism.type.body, color = c.text3, maxLines = 1)
    }
}

/** The way back to Prism Tube, or to the video in it, that was open. Returns whether there is one. */
@Composable
private fun Aside(): Boolean {
    val nav = LocalNav.current
    val was = nav.aside ?: return false
    val playing by LocalPlayer.state.collectAsStateWithLifecycle()
    val video = playing?.takeIf { it.page() == was.route }?.track
    Card(Modifier.padding(start = EDGE, end = EDGE, top = 14.dp)) {
        ListRow(
            t("Back to {name}", "name" to shown(video?.title.orEmpty()).ifEmpty { t("Prism Tube") }), Modifier.testTag("browser.aside"),
            detail = if (video?.title.isNullOrEmpty()) null else t("Prism Tube"), titleLines = 1,
            leading = { Box(Modifier.size(40.dp).background(Prism.colors.accentSoft, Radii.control), Alignment.Center) { Icon("play", null, size = 22.dp, tint = Prism.colors.accent) } },
            trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
        ) { nav.backAside() }
    }
    return true
}

/** The way back to the page that is open. */
@Composable
private fun Continue(browser: Browser, private: Boolean, under: Boolean = false): BrowserTab? {
    val now = browser.current?.takeIf { it.private == private && it.url.isNotEmpty() } ?: return null
    Card(Modifier.padding(start = EDGE, end = EDGE, top = if (under) 8.dp else 14.dp)) {
        ListRow(
            t("Back to {name}", "name" to shown(now.title).ifEmpty { now.host }), Modifier.testTag("browser.continue"), detail = now.host, titleLines = 1,
            leading = { SiteIcon(browser, now.host, 40.dp, picture = now.icon) },
            trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
        ) { browser.show(now) }
    }
    return now
}

@Composable
private fun Normal(browser: Browser) {
    val nav = LocalNav.current
    if (nav.has("tube")) TubeCard { nav.open("tube") }
    Row(Modifier.padding(start = EDGE, end = EDGE, top = 10.dp).height(IntrinsicSize.Min), Arrangement.spacedBy(8.dp)) {
        val one = Modifier.weight(1f).fillMaxHeight()
        ActionTile(t("Bookmarks"), "star", { nav.open(LIBRARY) }, one.testTag("browser.bookmarks"), card = true)
        ActionTile(t("History"), "history", { nav.open(LIBRARY, "at" to "history") }, one.testTag("browser.history"), card = true)
        if (browser.vault.offered) ActionTile(t("Private"), "private", { if (!browser.fresh(true)) nav.stack().getOrNull(1)?.let(nav::close) }, one.testTag("browser.private"), card = true)
    }
    val now = Continue(browser, private = false, under = Aside())
    // Only what was put here by hand; the rest is under its tile.
    val pinned = browser.bookmarks.filter { it.pinned }.take(12)
    if (pinned.isNotEmpty()) {
        SectionHeader(t("Pinned"), Modifier.padding(top = 8.dp))
        Tiles(browser, pinned)
    }
    val app = LocalApp.current
    val introduced = remember(nav.visits) { WelcomeMemory(app).seen(Tab.Browser) }
    // The open page has its own way back above.
    val recent = browser.recent.filter { it.url != now?.url }
    if (recent.isNotEmpty()) {
        // Folded again each time this page is opened anew.
        var all by key(nav.visits) { rememberSaveable { mutableStateOf(false) } }
        SectionHeader(t("Recently visited"), Modifier.padding(top = 8.dp))
        Card(Modifier.padding(horizontal = EDGE)) {
            recent.take(if (all) recent.size else FEW).forEachIndexed { i, v ->
                if (i > 0) Divider(70.dp)
                ListRow(v.title.ifEmpty { v.host }, detail = "${v.host} · ${formatAgo(v.at).inside()}", titleLines = 1, detailLines = 1, leading = { SiteIcon(browser, v.host, 40.dp) }) { browser.go(v.url) }
            }
            if (recent.size > FEW) {
                Divider()
                More(all) { all = !all }
            }
        }
    } else if (!introduced && !browser.reading && browser.recent.isEmpty() && pinned.isEmpty() && now == null) {
        // Somebody came here by a link the first time: what this place can do. Who tapped the tab has read it.
        SectionHeader(t("What the browser can do"), Modifier.padding(top = 8.dp))
        Card(Modifier.padding(horizontal = EDGE)) {
            Can("beam", Prism.colors.accent, t("It downloads what a page plays"), t("Open a page with a video or files. Everything that can be downloaded shows up at the bottom."))
            Divider(70.dp)
            Can("private", Prism.colors.spectrum[3], t("Private tabs"), t("They have their own cookies, and nothing of them stays in the device."), browser.vault.offered)
            Divider(70.dp)
            Can("star", Prism.colors.warning, t("Bookmarks on this page"), t("Add a page with the star in its menu and it's here at hand."))
        }
    }
}

/** So many of the last pages are shown at first. */
private const val FEW = 2

@Composable
private fun More(all: Boolean, onClick: () -> Unit) {
    val c = Prism.colors
    Row(
        Modifier.fillMaxWidth().testTag("browser.more").press(RectangleShape, shrink = false, onClick = onClick).defaultMinSize(minHeight = 48.dp).padding(horizontal = 16.dp, vertical = 8.dp),
        Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally), Alignment.CenterVertically,
    ) {
        Text(if (all) t("Show less") else t("Show more"), style = Prism.type.buttonSmall, color = c.accent)
        Icon(if (all) "chevron-up" else "chevron-down", null, size = 18.dp, tint = c.accent)
    }
}

/** One thing the browser can do; [shown] is `false` when this phone can't. */
@Composable
private fun Can(icon: String, tint: Color, title: String, detail: String, shown: Boolean = true) {
    if (!shown) return
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(14.dp)) {
        Box(Modifier.size(40.dp).background(tint.copy(alpha = 0.14f), Radii.control), Alignment.Center) { Icon(icon, null, size = 20.dp, tint = tint) }
        Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
            Text(title, style = Prism.type.bodyMedium)
            Text(detail, style = Prism.type.small, color = Prism.colors.text2)
        }
    }
}

@Composable
private fun Tiles(browser: Browser, all: List<Bookmark>) {
    BoxWithConstraints(Modifier.padding(horizontal = 14.dp)) {
        val n = (maxWidth / (82.dp * LocalDensity.current.fontScale.coerceIn(1f, 1.4f))).toInt().coerceIn(3, 8)
        Column {
            all.chunked(n).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    for (b in row) Box(Modifier.weight(1f)) {
                        var menu by remember { mutableStateOf(false) }
                        SiteTile(browser, b.host, b.title, { browser.go(b.url) }, { menu = true })
                        BookmarkMenu(browser, b, menu) { menu = false }
                    }
                    repeat(n - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

/** What can be done with a bookmark, on its tile and in the list. */
@Composable
internal fun BookmarkMenu(browser: Browser, b: Bookmark, open: Boolean, onClose: () -> Unit) {
    var naming by rememberSaveable(b.url) { mutableStateOf(false) }
    Menu(open, onClose) {
        MenuItem(t("Open in a new tab"), {
            onClose()
            browser.openBeside(b.url, null, private = false, front = false)
        }, "tabs")
        if (browser.vault.offered) MenuItem(t("Open in a private tab"), {
            onClose()
            browser.openBeside(b.url, null, private = true, front = true)
        }, "private")
        MenuItem(if (b.pinned) t("Remove from the start page") else t("Pin to the start page"), {
            onClose()
            browser.saveBookmark(b.url, b.title, !b.pinned)
        }, "pin")
        MenuItem(t("Rename"), {
            onClose()
            naming = true
        }, "rename")
        MenuItem(t("Remove"), {
            onClose()
            browser.deleteBookmark(b)
        }, "trash", danger = true)
    }
    if (naming) NameDialog(b.title, { naming = false }) { browser.saveBookmark(b.url, it, b.pinned) }
}

@Composable
private fun NameDialog(start: String, onClose: () -> Unit, onName: (String) -> Unit) {
    var name by rememberSaveable { mutableStateOf(start) }
    val save = {
        if (name.isNotBlank()) {
            onClose()
            onName(name.trim())
        }
    }
    app.prism.mobile.components.ConfirmDialog(t("Rename"), t("Save"), onConfirm = { if (name.isNotBlank()) onName(name.trim()) }, onDismiss = onClose) {
        app.prism.mobile.components.TextField(name, { name = it.take(200) }, Modifier.ready(), label = t("Name"), onAction = save)
    }
}

@Composable
private fun PrivateNote(onLeave: () -> Unit) {
    val c = Prism.colors
    Column(Modifier.padding(horizontal = EDGE, vertical = 16.dp).fillMaxWidth().clip(Radii.card).background(c.raised).border(1.dp, c.line, Radii.card).padding(20.dp), Arrangement.spacedBy(10.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon("private", null, size = 26.dp, tint = c.accent)
            Text(t("What you open here isn't remembered"), Modifier.weight(1f), style = Prism.type.h3)
        }
        Text(t("Private tabs have their own cookies and sign-ins. With the last one everything they left on the device is deleted, and nothing goes into the history. Your network and the pages still see you, and downloaded files stay."), style = Prism.type.body, color = c.text2)
        PrismButton(t("Back to normal browsing"), onLeave, kind = ButtonKind.Secondary, small = true)
    }
}

/** The way to Prism Tube: its mark, whose rays shine over the card, its name, and an arrow that says that it opens something. */
@Composable
private fun TubeCard(onClick: () -> Unit) {
    val c = Prism.colors
    val shape = RoundedCornerShape(24.dp)
    val glows = Prism.motion.shadows
    val large = LocalDensity.current.fontScale > 1.45f
    Row(
        Modifier.padding(start = EDGE, end = EDGE, top = 14.dp).fillMaxWidth().testTag("browser.tube").press(shape, onClick = onClick).clip(shape)
            .background(if (c.dark) c.overlay else c.raised).then(if (glows) Modifier.rays(if (c.dark) 0.26f else 0.2f) else Modifier)
            .border(1.dp, if (c.dark) c.line2 else c.line, shape).defaultMinSize(minHeight = 104.dp).padding(16.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        if (large) Column(Modifier.weight(1f), Arrangement.spacedBy(12.dp)) {
            TubeSign(60.dp)
            TubeWords()
        } else {
            TubeSign(68.dp)
            TubeWords(Modifier.weight(1f))
        }
        Box(Modifier.size(44.dp).background(c.accentSolid, CircleShape), Alignment.Center) { Icon("arrow-right", null, size = 20.dp, tint = c.onAccent) }
    }
}

@Composable
private fun TubeWords(modifier: Modifier = Modifier) = Column(modifier, Arrangement.spacedBy(3.dp)) {
    Text(t("Prism Tube"), style = Prism.type.h2)
    Text(t("Videos and music, straight to your device"), style = Prism.type.small, color = Prism.colors.text2)
}

/** The light of the mark's rays on the card behind it. */
@Composable
private fun Modifier.rays(strong: Float): Modifier {
    val c = Prism.colors
    val colors = List(4) { c.ray(it).copy(alpha = strong) }
    return graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithCache {
        val from = Offset(50.dp.toPx(), size.height / 2)
        val turn = 1 / 360f
        val between = lerp(colors[1], colors[2], 0.5f)
        // Angles go down from the right, so the middle of the fan is where the circle begins and ends.
        val fan = Brush.sweepGradient(
            0f to between, 7 * turn to colors[2], 21 * turn to colors[3], 36 * turn to colors[3].copy(alpha = 0f),
            324 * turn to colors[0].copy(alpha = 0f), 339 * turn to colors[0], 353 * turn to colors[1], 1f to between, center = from,
        )
        val ends = Brush.radialGradient(0f to Color.Black, 0.12f to Color.Black, 1f to Color.Transparent, center = from, radius = size.width * 0.85f)
        onDrawWithContent {
            drawRect(fan)
            drawRect(ends, blendMode = BlendMode.DstIn)
            drawContent()
        }
    }
}

/** The mark of Prism Tube: a prism that is a play sign. A white beam goes in and comes out in colours. The same in both looks, as the icon of an app. */
@Composable
private fun TubeSign(side: Dp) {
    val shape = RoundedCornerShape(side * 0.27f)
    val ground = remember { Brush.linearGradient(listOf(Color(0xFF3A2F86), Color(0xFF17153A), Color(0xFF0D2636))) }
    Canvas(Modifier.size(side).clip(shape).background(ground).border(1.dp, Color.White.copy(alpha = 0.2f), shape)) {
        // Drawn in a field of 64.
        val u = size.width / 64
        SIGN_RAYS.forEach { (ray, y) -> drawLine(ray, Offset(40 * u, (32 + (y - 32) * 0.22f) * u), Offset(70 * u, y * u), 4.6f * u, StrokeCap.Round) }
        drawLine(Color.White.copy(alpha = 0.9f), Offset(-4 * u, 36 * u), Offset(22 * u, 32 * u), 2.6f * u, StrokeCap.Round)
        val glass = Path().apply {
            moveTo(21 * u, 17 * u)
            lineTo(46 * u, 32 * u)
            lineTo(21 * u, 47 * u)
            close()
        }
        drawPath(glass, Color.White)
        drawPath(glass, Color.White, style = Stroke(5 * u, join = StrokeJoin.Round))
    }
}

private val SIGN_RAYS = listOf(Color(0xFF8B7BFF) to 10f, Color(0xFF46A8FF) to 24.5f, Color(0xFF2ED3A9) to 39.5f, Color(0xFFF2C14E) to 54f)
