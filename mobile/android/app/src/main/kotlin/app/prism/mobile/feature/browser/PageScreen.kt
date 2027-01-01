package app.prism.mobile.feature.browser

import android.app.Activity
import android.graphics.Rect
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityManager
import android.widget.FrameLayout
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.WholeWindow
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest

/** The row with the address. */
private val TOP = 54.dp
private val GAP = 8.dp

/** One page with its bars: the row with the address and the bar of the app are always there, and nothing moves them. */
@Composable
internal fun PageScreen() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val activity = LocalActivity.current
    val tab = browser.current
    DisposableEffect(browser) {
        browser.onPage(true)
        onDispose { browser.onPage(false) }
    }
    BrowserHost(browser)
    LaunchedEffect(tab == null, browser.reading) { if (tab == null && !browser.reading) nav.close(entry) }
    if (tab == null) return
    LaunchedEffect(tab) {
        browser.wake(tab)?.apply {
            resumeTimers()
            onResume()
        }
    }
    val page = remember { PageFrame() }
    // Nothing of a private tab shows among the recent apps.
    if (tab.private) Covered(activity)
    // Not while a sheet lies over the page: it would be in the picture. And never of the page where a password is written.
    val shoot = { if (tab.host != Google.SIGN_IN_HOST && nav.top.route.name == Browser.PAGE && nav.sheets.isEmpty() && nav.covers == 0) activity?.let { page.shoot(it, browser, tab) } }
    var typing by rememberSaveable { mutableStateOf(false) }
    val finding = tab.finding != null
    val window = LocalWindow.current
    val phone = window.width == Width.Compact
    val opener = tab.opener != null && browser.tabs.any { it.id == tab.opener }
    BackHandler(!typing && (finding || tab.canBack || opener || tab.error?.stopped == true && !tab.blank)) {
        if (finding) browser.stopFinding(tab) else browser.back(tab)
    }
    LaunchedEffect(tab.loading, tab.url, tab.blank) {
        if (tab.loading || tab.blank) return@LaunchedEffect
        delay(900)
        shoot()
    }
    // An old web view has to be asked what the page plays.
    if (!browser.hasScript) LaunchedEffect(tab) {
        while (true) {
            delay(4000)
            browser.lookThrough(tab)
        }
    }

    val space = LocalSpace.current
    val way = LocalLayoutDirection.current
    val density = LocalDensity.current
    val keyboard = WindowInsets.ime.getBottom(density) > WindowInsets.navigationBars.getBottom(density)
    val motion = Prism.motion
    BoxWithConstraints(Modifier.fillMaxSize().padding(start = space.calculateStartPadding(way), end = space.calculateEndPadding(way))) {
        val top = space.calculateTopPadding()
        // The shell leaves a little more under every screen; the page may use it.
        val under = (space.calculateBottomPadding() - if (phone && !keyboard) 4.dp else 8.dp).coerceAtLeast(0.dp)
        val high = maxHeight - top - TOP - under
        Box(
            Modifier.offset(y = top + TOP).fillMaxWidth().height(high).graphicsLayer {
                clip = true
                shape = RoundedCornerShape(if (phone) 20.dp else 16.dp)
            },
        ) {
            PageBox(browser, tab, page, Modifier.fillMaxSize())
            TroublePane(browser, tab) {
                // Where the arrow at the top leads; the tab with the bad page doesn't stay.
                if (!browser.back(tab)) {
                    nav.close(entry)
                    browser.close(tab, quiet = true)
                }
            }
            Pull(page, Modifier.align(Alignment.TopCenter))
        }
        // The strip under the clock and the row with the address.
        Column {
            val actions = PageActions(
                back = { if (!browser.back(tab)) nav.close(entry) }, forward = { browser.forward(tab) },
                reload = { if (tab.loading) browser.stop(tab) else browser.reload(tab) },
                add = {
                    shoot()
                    if (!browser.fresh(tab.private)) nav.close(entry)
                },
                tabs = {
                    shoot()
                    nav.open(TABS)
                },
                menu = { nav.open(MENU) }, address = { typing = true }, finds = { nav.open(FINDS) },
            )
            if (finding) FindRow(browser, tab, Modifier.padding(top = top).height(TOP))
            else AddressRow(browser, tab, actions, full = !phone, Modifier.padding(top = top).height(TOP))
            LoadLine(tab)
        }
        val lift = under + if (phone) GAP else 16.dp
        if (!keyboard && tab.error == null && !tab.crashed) FindsButton(
            browser, tab, { nav.open(FINDS) }, Modifier.align(Alignment.BottomEnd).padding(bottom = lift, start = 12.dp, end = 12.dp),
        )
    }
    if (typing) AddressOverlay(browser, tab.url.takeIf { it != "about:blank" }.orEmpty(), tab.private, { typing = false }) { browser.go(it, tab.private, tab) }
    if (tab.stuck) ConfirmDialog(
        t("The page isn't responding"), t("Close the page"), onConfirm = { browser.end(tab) }, onDismiss = { tab.stuck = false },
        detail = t("You can wait for it, or stop it and load it again."), cancel = t("Wait"), danger = true,
    )
    tab.full?.let { FullScreen(tab, it) }
}

/** What the buttons around a page do. */
internal class PageActions(
    val back: () -> Unit, val forward: () -> Unit, val reload: () -> Unit, val add: () -> Unit,
    val tabs: () -> Unit, val menu: () -> Unit, val address: () -> Unit, val finds: () -> Unit,
)

/** The place the web views of tabs are put in. */
@Stable
internal class PageFrame {
    var box: FrameLayout? = null

    /** How far the page is pulled, as a part of what reloads it; `null` when nobody pulls. */
    var pull by mutableStateOf<Float?>(null)

    fun shoot(activity: Activity, browser: Browser, tab: BrowserTab) {
        val v = box?.takeIf { it.isAttachedToWindow } ?: return
        if (tab.web?.parent !== v || tab.full != null || tab.asks.isNotEmpty()) return
        val at = IntArray(2)
        v.getLocationInWindow(at)
        val shown = Rect(at[0], at[1], at[0] + v.width, at[1] + v.height)
        if (shown.intersect(0, 0, activity.window.decorView.width, activity.window.decorView.height)) browser.shots.take(activity, tab, v, shown)
    }
}

@Composable
private fun PageBox(browser: Browser, tab: BrowserTab, page: PageFrame, modifier: Modifier) {
    val density = LocalDensity.current
    val context = LocalContext.current
    val step = with(density) { 28.dp.roundToPx() }
    val far = with(density) { 96.dp.toPx() }
    // A screen reader needs the words where it found them.
    val still = remember { (context.getSystemService(AccessibilityManager::class.java))?.isTouchExplorationEnabled == true }
    val web = tab.web
    AndroidView(
        { FrameLayout(it).apply { page.box = this } }, modifier.testTag("browser.web"),
        onRelease = {
            it.letGo()
            if (page.box === it) page.box = null
        },
    ) { box ->
        if (web == null || web.parent === box) {
            if (web == null) box.letGo()
            return@AndroidView
        }
        box.letGo()
        (web.parent as? ViewGroup)?.letGo(web)
        box.addView(web, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        web.requestFocus()
    }
    DisposableEffect(web) {
        val moved = { by: Int, at: Int -> if (!still && web != null) tab.words.moved(by, at, step, web.touchedAt, android.os.SystemClock.uptimeMillis()) }
        web?.onMoved = moved
        web?.far = step.toFloat()
        web?.onPushed = { if (!still) tab.words.pushed(web.touchedAt) }
        web?.onPull = { by ->
            page.pull = by / far
        }
        web?.onPullEnd = { by, cancelled ->
            page.pull = null
            if (!cancelled && by >= far) browser.reload(tab)
        }
        onDispose {
            page.pull = null
            // Another page of the browser over this one has the same web view, and listens already.
            if (web != null && web.onMoved === moved) {
                web.onMoved = null
                web.onPushed = null
                web.onPull = null
                web.onPullEnd = null
            }
        }
    }
}

/** Pulled down at its top, the page loads again: a small prism comes from under the bar. */
@Composable
private fun Pull(page: PageFrame, modifier: Modifier) {
    val c = Prism.colors
    val at = remember { Animatable(0f) }
    val motion = Prism.motion
    LaunchedEffect(page) {
        snapshotFlow { page.pull }.collectLatest { p -> if (p == null) at.animateTo(0f, motion.exit()) else at.snapTo(p.coerceAtMost(1.35f)) }
    }
    val seen by remember { derivedStateOf { at.value > 0.01f } }
    if (!seen) return
    Box(
        modifier.graphicsLayer {
            translationY = (at.value * 62 - 46).dp.toPx()
            alpha = (at.value * 1.6f).coerceIn(0f, 1f)
        }.size(42.dp).then(if (Prism.motion.shadows) Modifier.shadow(10.dp, RoundedCornerShape(50)) else Modifier).background(c.overlay, RoundedCornerShape(50)).border(1.dp, c.line2, RoundedCornerShape(50)),
        Alignment.Center,
    ) {
        val ready by remember { derivedStateOf { at.value >= 1f } }
        Icon("retry", null, Modifier.graphicsLayer { rotationZ = if (motion.moves) at.value * 270 else 0f }, size = 20.dp, tint = if (ready) c.accent else c.text2)
    }
}

/** A video over the whole screen: over the app's own bars and the system's. */
@Composable
private fun FullScreen(tab: BrowserTab, full: FullVideo) {
    val activity = LocalActivity.current ?: return
    WholeWindow()
    BackHandler { full.done.onCustomViewHidden() }
    DisposableEffect(full) {
        val window = activity.window
        val root = window.decorView as ViewGroup
        (full.view.parent as? ViewGroup)?.removeView(full.view)
        val stage = FrameLayout(activity).apply {
            setBackgroundColor(android.graphics.Color.BLACK)
            addView(full.view, FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT)
        }
        root.addView(stage, FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT)
        val bars = androidx.core.view.WindowCompat.getInsetsController(window, root)
        bars.systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(androidx.core.view.WindowInsetsCompat.Type.systemBars())
        onDispose {
            bars.show(androidx.core.view.WindowInsetsCompat.Type.systemBars())
            stage.removeAllViews()
            root.removeView(stage)
        }
    }
    val wide = tab.fullWide
    DisposableEffect(wide) {
        val was = activity.requestedOrientation
        if (wide) activity.requestedOrientation = android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        onDispose { activity.requestedOrientation = was }
    }
}

/** While it's on the screen, the system shows neither a picture of the app nor lets one be taken. */
@Composable
internal fun Covered(activity: Activity?) {
    DisposableEffect(activity) {
        // Newer systems can hide only the preview among recent apps, so screenshots still work.
        if (android.os.Build.VERSION.SDK_INT >= 33) activity?.setRecentsScreenshotEnabled(false)
        else activity?.window?.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        onDispose {
            if (android.os.Build.VERSION.SDK_INT >= 33) activity?.setRecentsScreenshotEnabled(true)
            else activity?.window?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        }
    }
}

/**
 * Takes a page (or all there is) out of its place. Android at once looks for somebody else to have
 * the focus, and Compose can't take it while it measures its screens: the app would fall. So for
 * that moment nobody is asked.
 */
internal fun ViewGroup.letGo(page: View? = null) {
    val root = rootView as? ViewGroup
    val before = root?.descendantFocusability
    root?.descendantFocusability = ViewGroup.FOCUS_BLOCK_DESCENDANTS
    try {
        if (page != null) removeView(page) else removeAllViews()
    } finally {
        if (before != null) root.descendantFocusability = before
    }
}
