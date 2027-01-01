package app.prism.mobile.feature.browser

import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import android.content.ContentValues
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.MessageHost
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.feature.downloads.AnswerSheet
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade

@Composable
internal fun rememberBrowser(): Browser {
    val app = LocalApp.current
    return remember(app) { Browser.of(app) }
}

/**
 * The page over the start page, wherever the user is: what is open above it closes, so Back
 * never leads to the same place twice.
 */
private fun Nav.page() {
    closeSheets()
    if (tab != Tab.Browser) open(Tab.Browser)
    val open = stack()
    // The last one: a link from a video's description has its own page over the video.
    val at = open.indexOfLast { it.route.name == Browser.PAGE }
    if (at >= 0) open.getOrNull(at + 1)?.let(::close)
    else {
        open.getOrNull(1)?.takeIf { it.route.name.startsWith("browser.") }?.let(::close)
        open(Route(Browser.PAGE))
    }
}

/**
 * A question about a download from a page, when the user has gone elsewhere before it came: none of the
 * browser's screens is there to open it, and it would wait there unseen.
 */
@Composable
internal fun LateAnswer(nav: Nav) {
    val browser = Browser.now ?: return
    val asks = browser.openers == 0 && Route(ANSWER) in browser.doors
    LaunchedEffect(asks, nav) { if (asks && browser.doors.remove(Route(ANSWER))) nav.open(Route(ANSWER)) }
}

/** What every screen of the browser does for it: opens its screens, shows its questions, asks the system. */
@Composable
internal fun BrowserHost(browser: Browser) {
    val nav = LocalNav.current
    val activity = LocalActivity.current
    val dark = Prism.colors.dark
    SideEffect { browser.look(dark) }
    DisposableEffect(browser, activity) {
        browser.activity(activity)
        browser.openers++
        onDispose { browser.openers-- }
    }
    LaunchedEffect(browser, nav, browser.doors.size) {
        while (browser.doors.isNotEmpty()) {
            val route = browser.doors.removeAt(0)
            if (route.name == Browser.PAGE) nav.page() else nav.open(route)
        }
    }
    val offers = browser.catcher.offers
    // About a page that is being looked at, or one that had nothing but the file and is closed.
    val next = offers.next { it == null || it === browser.current || it !in browser.tabs }
    LaunchedEffect(next) { if (next != null && offers.shown == null) browser.catcher.show(next) }
    AskHost(browser)
    SystemQuestions(browser)
    FilePicker(browser)
}

/** Messages of the browser over the buttons at the bottom of a screen, which the app's own would cover. */
@Composable
internal fun Says(browser: Browser, modifier: Modifier) {
    DisposableEffect(browser) {
        browser.tells(true)
        onDispose { browser.tells(false) }
    }
    MessageHost(browser.messages, modifier)
}

@Composable
private fun SystemQuestions(browser: Browser) {
    val ask = browser.systemAsk
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        browser.systemAsk?.let {
            browser.systemAsk = null
            // An approximate location is a location too.
            it.answer(granted.values.any { yes -> yes })
        }
    }
    LaunchedEffect(ask) { ask?.let { launcher.launch(it.permissions.toTypedArray()) } }
}

/** Files, photos or a new picture from the camera for a page that asks for them. */
@Composable
private fun FilePicker(browser: Browser) {
    val context = LocalContext.current
    val app = LocalApp.current
    var photo by rememberSaveable { mutableStateOf<String?>(null) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        val p = browser.picking
        browser.picking = null
        val data = result.data
        val many = data?.clipData?.let { c -> (0 until c.itemCount).mapNotNull { c.getItemAt(it).uri } }.orEmpty()
        // Only what a picker may give: nothing of Prism's own files by an address made up elsewhere.
        val picked = many.ifEmpty { listOfNotNull(data?.data) }.filter { it.scheme == "content" && it.authority?.startsWith(app.packageName) != true }
        p?.answer(picked.takeIf { result.resultCode == android.app.Activity.RESULT_OK && it.isNotEmpty() }?.toTypedArray())
    }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { taken ->
        val p = browser.picking
        browser.picking = null
        val uri = photo?.let(Uri::parse)
        photo = null
        if (!taken && uri != null) runCatching { context.contentResolver.delete(uri, null, null) }
        p?.answer(uri?.takeIf { taken }?.let { arrayOf(it) })
    }
    val picking = browser.picking
    LaunchedEffect(picking) {
        val p = picking ?: return@LaunchedEffect
        if (p.open) return@LaunchedEffect
        p.open = true
        fun pick() {
            browser.away = true
            val intent = runCatching { p.params.createIntent() }.getOrNull() ?: Intent(Intent.ACTION_GET_CONTENT).setType("*/*")
            if (p.params.mode == android.webkit.WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE) intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
            // createIntent knows one type only; a page may take several.
            val types = p.params.acceptTypes.flatMap { it.split(',') }.map { it.trim() }.filter { '/' in it }
            if (types.size > 1) intent.setType("*/*").putExtra(Intent.EXTRA_MIME_TYPES, types.toTypedArray())
            runCatching { files.launch(intent) }.onFailure {
                browser.picking = null
                p.answer(null)
                browser.say(t("No app on this device can open this link."), "info")
            }
        }
        // The page wants a new picture right from the camera (a document, a receipt).
        // The site itself never gets the camera: the user takes one picture in the camera's own app.
        if (p.params.isCaptureEnabled && p.params.acceptTypes.any { it.startsWith("image/") }) browser.camera { yes ->
            val uri = if (!yes) null else runCatching {
                context.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, ContentValues().apply { put(MediaStore.Images.Media.MIME_TYPE, "image/jpeg") })
            }.getOrNull()
            if (uri == null) pick() else {
                photo = uri.toString()
                browser.away = true
                runCatching { camera.launch(uri) }.onFailure { pick() }
            }
        } else pick()
    }
}

/** The core's question about a file of a page: the same sheet as for a link from elsewhere. */
@Composable
internal fun BrowserAnswer() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val asking = remember { browser.catcher.asking }
    // After the end of the process there is nothing left to answer.
    LaunchedEffect(asking) { if (asking == null) nav.close(entry) }
    DisposableEffect(asking) {
        onDispose {
            if (nav.sheets.none { it.id == entry.id }) {
                asking?.gate?.refused(listOfNotNull((asking.ask as? Ask.File)?.capture?.url))
                browser.catcher.answered()
            }
        }
    }
    if (asking != null) AnswerSheet(asking.ask, { nav.close(entry) }, asking.session)
}

/** The tabs with their number, as a small window. */
@Composable
internal fun TabsButton(count: Int, onClick: () -> Unit, modifier: Modifier = Modifier, filled: Boolean = false, onLongClick: (() -> Unit)? = null) {
    val c = Prism.colors
    val label = t("Tabs: {count}", "count" to count)
    Box(
        modifier.testTag("browser.tabs").size(48.dp).press(RoundedCornerShape(14.dp), onLongClick = onLongClick, onClick = onClick).semantics { contentDescription = label },
        Alignment.Center,
    ) {
        // As the other buttons of a header.
        if (filled) Box(Modifier.size(44.dp).background(c.quiet, Radii.control).border(1.dp, c.line, Radii.control))
        Box(Modifier.defaultMinSize(23.dp, 23.dp).border(1.75.dp, c.text2, RoundedCornerShape(7.dp)).padding(horizontal = 4.dp), Alignment.Center) {
            app.prism.mobile.components.UpTo(1.15f) { Text(if (count > 99) "99+" else "$count", style = Prism.type.caption, color = c.text2, maxLines = 1) }
        }
    }
}

/** A site's icon, or its first letter on a tile of a colour that is always the same for it. */
@Composable
internal fun SiteIcon(browser: Browser, host: String, size: Dp, modifier: Modifier = Modifier, corner: Dp = size * 0.31f, picture: Any? = null) {
    val c = Prism.colors
    // The first digit of "192.168.1.1" says nothing.
    val numeric = remember(host) { host.isEmpty() || host.substringBefore(':').all { it.isDigit() || it == '.' } || host.startsWith('[') }
    val colour = if (numeric) c.text2 else c.spectrum[(host.hashCode() and 0x7fffffff) % c.spectrum.size]
    val shape = RoundedCornerShape(corner)
    val file = remember(host) { browser.shots.icon(host) }
    val turn = browser.shots.iconTurn(file)
    val some = picture != null || turn != null && host.isNotEmpty()
    // The letter would blink under an icon that is only being read.
    var loaded by remember(host, some) { mutableStateOf(some) }
    Box(modifier.size(size).clip(shape).background(colour.copy(alpha = if (loaded) 0.10f else 0.17f)).border(1.dp, c.line, shape), Alignment.Center) {
        if (!loaded && numeric) Icon("globe", null, size = size * 0.5f, tint = colour)
        else if (!loaded) Text(host.firstOrNull { it.isLetterOrDigit() }?.uppercase() ?: "·", style = if (size > 40.dp) Prism.type.h2 else Prism.type.smallStrong, color = colour, maxLines = 1)
        if (some) {
            val context = LocalContext.current
            val request = remember(host, picture, turn) {
                ImageRequest.Builder(context).data(picture ?: file).apply { if (picture == null) memoryCacheKey("icon-${file.name}-$turn") }.crossfade(false).build()
            }
            AsyncImage(request, null, Modifier.size(size * 0.56f), contentScale = ContentScale.Fit, onSuccess = { loaded = true }, onError = { loaded = false })
        }
    }
}

/** A tile of the start page: the icon and the name under it. */
@Composable
internal fun SiteTile(browser: Browser, host: String, title: String, onClick: () -> Unit, onLongClick: () -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier.fillMaxWidth().press(RoundedCornerShape(19.dp), onLongClick = onLongClick, longLabel = t("More"), onClick = onClick).padding(vertical = 6.dp),
        Arrangement.spacedBy(7.dp), Alignment.CenterHorizontally,
    ) {
        SiteIcon(browser, host, 56.dp)
        Text(title, Modifier.padding(horizontal = 2.dp), style = Prism.type.caption, color = Prism.colors.text2, maxLines = 1)
    }
}

/** Shares an address by the system's sheet. */
internal fun share(context: android.content.Context, url: String, title: String?) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, url)
    if (!title.isNullOrEmpty()) send.putExtra(Intent.EXTRA_SUBJECT, title).putExtra(Intent.EXTRA_TITLE, title)
    context.startActivity(Intent.createChooser(send, null).apply { if (context !is android.app.Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) })
}

/** Copies and says it, unless the system does (Android 13 and newer show their own word). */
internal fun Browser.copy(text: String) {
    app.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("", text))
    if (android.os.Build.VERSION.SDK_INT < 33) say(t("Address copied"), "copy")
}

@Composable
internal fun Filler() = Box(Modifier.fillMaxSize())
