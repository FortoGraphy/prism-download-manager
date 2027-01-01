package app.prism.mobile.feature.downloads

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.view.textclassifier.TextClassifier
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SectionHeader
import app.prism.mobile.components.Text
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.readingTime
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Announcement
import app.prism.mobile.core.ffi.Notice
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.shown
import app.prism.mobile.format.title
import app.prism.mobile.feature.settings.askForBattery
import app.prism.mobile.i18n.t
import app.prism.mobile.i18n.tk
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Tab
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import java.util.Locale
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * A copied link worth downloading. From Android 12 on, reading the clipboard shows a note of the
 * system, so only its description is looked at; it's read when the user says yes.
 */
internal class Copied(private val app: PrismApp) {
    var offered by mutableStateOf<Offered?>(null)
        private set

    data class Offered(val stamp: Long, val url: String?, val name: String?)

    private val prefs = app.getSharedPreferences("downloads", Context.MODE_PRIVATE)
    private val board get() = app.getSystemService(ClipboardManager::class.java)

    suspend fun look() {
        if (app.store.settings.value?.clipboardWatch != true) {
            offered = null
            return
        }
        val about = runCatching { board?.primaryClipDescription }.getOrNull() ?: return
        // What Prism has put there itself isn't something to offer.
        if (about.label == Outlet.LABEL || about.timestamp <= prefs.getLong("copied", 0)) {
            offered = null
            return
        }
        if (!about.hasMimeType("text/*")) return
        if (Build.VERSION.SDK_INT >= 31) {
            if (about.classificationStatus != ClipDescription.CLASSIFICATION_COMPLETE || about.getConfidenceScore(TextClassifier.TYPE_URL) < 0.6f) return
            offered = Offered(about.timestamp, null, null)
        } else {
            val text = read() ?: return
            val found = runCatching { app.core.call { it.clipboardOffer(text) } }.getOrNull() ?: return
            offered = Offered(about.timestamp, found.urls.joinToString("\n"), found.name ?: found.host)
        }
    }

    fun read(): String? = runCatching { board?.primaryClip?.getItemAt(0)?.coerceToText(app)?.toString()?.takeIf { it.isNotBlank() } }.getOrNull()

    companion object {
        /** Goes up when a copied link was used elsewhere. */
        var used by mutableIntStateOf(0)
            private set

        /** It was pasted into "Add download": the card at home would offer the same once more. */
        fun pasted(app: PrismApp) {
            val at = runCatching { app.getSystemService(ClipboardManager::class.java).primaryClipDescription?.timestamp }.getOrNull() ?: return
            app.getSharedPreferences("downloads", Context.MODE_PRIVATE).edit().putLong("copied", at).apply()
            used++
        }
    }

    /** Answered: the same copy isn't offered again. */
    fun done() {
        offered?.let { prefs.edit().putLong("copied", it.stamp).apply() }
        offered = null
    }
}

@Composable
internal fun rememberCopied(): Copied {
    val app = LocalApp.current
    val copied = remember { Copied(app) }
    val focused = LocalWindowInfo.current.isWindowFocused
    val settings by app.store.settings.collectAsStateWithLifecycle()
    // Only the app in front may look, and only when its window has the focus.
    LaunchedEffect(focused, settings?.clipboardWatch, Copied.used) {
        if (!focused || settings == null) return@LaunchedEffect
        copied.look()
        // "Ask about copied links" is off: it starts by itself.
        val offer = copied.offered
        if (offer != null && settings?.clipboardAsk == false) {
            val text = offer.url ?: copied.read()
            copied.done()
            if (text != null && app.core.call { it.clipboardOffer(text) } != null) app.scope.launch { app.actions.share(text).collect {} }
        }
    }
    return copied
}

@Composable
internal fun CopiedCard(copied: Copied, modifier: Modifier = Modifier) {
    val offer = copied.offered ?: return
    val app = LocalApp.current
    val nav = LocalNav.current
    // An offer, not a question: unanswered it goes away, and this copy isn't offered again.
    LaunchedEffect(offer.stamp) {
        delay(app.readingTime(20_000))
        copied.done()
    }
    val c = Prism.colors
    Row(
        modifier.padding(horizontal = 20.dp, vertical = 6.dp).fillMaxWidth().background(c.accentSoft, Radii.card).border(1.dp, c.accentBorder, Radii.card).padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp).testTag("clipboard"),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Icon("link", null, tint = c.accent)
        Column(Modifier.weight(1f)) {
            Text(t("Copied link"), style = Prism.type.bodyStrong)
            Text(offer.name?.let { shown(middleTruncate(it, 40)) } ?: t("Download it?"), style = Prism.type.small, color = c.text2, maxLines = 2)
        }
        PrismButton(t("Download"), {
            val text = offer.url ?: copied.read()
            copied.done()
            if (text != null) begin(app, nav, text)
        }, Modifier.testTag("clipboard.add"), small = true)
        IconButton("close", t("Close"), { copied.done() }, iconSize = 18.dp)
    }
}

/**
 * "Download" on a link that is already here: it begins at once, as Settings say, and the slip
 * tells about it. Only what can't be begun without a choice (a playlist, a torrent) opens its panel.
 */
internal fun begin(app: PrismApp, nav: Nav, link: String) = app.scope.launch {
    app.asks.storage()
    app.actions.share(link).collect { u -> if (u.state is ShareState.Asking) nav.open("add", "share" to u.id) }
}

/** What the core has to say about the list once, for example that it was repaired. */
internal class Said(private val app: PrismApp) {
    var notice by mutableStateOf<Notice?>(null)
        private set

    suspend fun look() {
        notice = runCatching { app.core.call { it.listNotice() } }.getOrNull()
    }

    fun seen() {
        notice = null
        app.core.tell { it.listNoticeSeen() }
    }
}

@Composable
internal fun rememberSaid(phase: Phase): Said {
    val app = LocalApp.current
    val said = remember { Said(app) }
    LaunchedEffect(phase) { if (phase is Phase.Ready) said.look() }
    return said
}

@Composable
internal fun NoticeCard(notice: Notice, modifier: Modifier = Modifier, onClose: () -> Unit) {
    val c = Prism.colors
    Card(modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("notice")) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(14.dp)) {
            Icon("info", null, Modifier.padding(top = 14.dp), tint = c.accent)
            Text(notice.text.tr(), Modifier.weight(1f).padding(vertical = 14.dp), style = Prism.type.small)
            IconButton("close", t("Close"), onClose, iconSize = 18.dp)
        }
    }
}

/** The phone stopped the downloads: what the user can do about it, offered once and only after it happened. */
@Composable
internal fun StoppedCard(modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val context = LocalContext.current
    var free by remember { mutableStateOf(app.stops.free) }
    LifecycleResumeEffect(Unit) {
        // Back from the system's question.
        free = app.stops.free
        onPauseOrDispose { }
    }
    val more = remember { startsByItself(Build.MANUFACTURER) }
    LaunchedEffect(free) { if (free && more == null) app.stops.done() }
    Card(modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("stopped")) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(14.dp)) {
            Icon("info", null, Modifier.padding(top = 14.dp), tint = Prism.colors.accent)
            Column(Modifier.weight(1f).padding(vertical = 14.dp), Arrangement.spacedBy(4.dp)) {
                Text(t("The phone stopped Prism during a download"), style = Prism.type.bodyStrong)
                if (!free) Text(t("Allow unrestricted battery use, so that downloads can go on with the screen off."), style = Prism.type.small, color = Prism.colors.text2)
                if (more != null) Text(t(more), style = Prism.type.small, color = Prism.colors.text2)
                if (!free) PrismButton(t("Allow"), { context.askForBattery() }, Modifier.padding(top = 6.dp).testTag("stopped.allow"), small = true)
            }
            IconButton("close", t("Close"), { app.stops.close() }, iconSize = 18.dp)
        }
    }
}

/**
 * Makers with a switch of their own for what may run out of sight, only those that describe it on
 * their pages: mi.com (support KA-507611), support.oppo.com, realme.com, OnePlus's manual, consumer.huawei.com, honor.com.
 */
internal fun startsByItself(maker: String): String? = when (maker.lowercase(Locale.ROOT)) {
    "xiaomi", "redmi", "poco" -> tk("Also turn on background autostart for Prism: phone Settings › Apps › Permissions.")
    "oppo", "realme", "oneplus" -> tk("Also turn on auto launch for Prism: phone Settings › Apps › Auto launch.")
    "huawei", "honor" -> tk("Also find App launch in the phone's Settings, turn off Manage automatically for Prism and leave Run in background on.")
    else -> null
}

/** News from Prism's authors. */
@Composable
internal fun NewsCard(news: Announcement, modifier: Modifier = Modifier) {
    val app = LocalApp.current
    val context = LocalContext.current
    fun seen() {
        app.store.announcementSeen()
        app.actions.run { it.announcementSeen(news.id) }
    }
    Card(modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("news")) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), Arrangement.spacedBy(14.dp)) {
            Icon("bell", null, Modifier.padding(top = 14.dp), tint = Prism.colors.accent)
            Column(Modifier.weight(1f).padding(vertical = 14.dp), Arrangement.spacedBy(4.dp)) {
                Text(news.title, style = Prism.type.bodyStrong)
                Text(news.body, style = Prism.type.small, color = Prism.colors.text2)
                val url = news.url?.takeIf { it.startsWith("https://") }
                if (url != null) PrismButton(news.button ?: t("Open"), {
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
                    seen()
                }, Modifier.padding(top = 6.dp), ButtonKind.Secondary, small = true)
            }
            IconButton("close", t("Close"), { seen() }, iconSize = 18.dp)
        }
    }
}

/** An empty list says how to begin. */
@Composable
internal fun Beginnings(modifier: Modifier = Modifier) {
    val nav = LocalNav.current
    Column(modifier) {
        SectionHeader(t("How to begin"))
        Card(Modifier.padding(horizontal = 20.dp).testTag("begin")) {
            // Under the name, not under the picture.
            val start = 70.dp
            ListRow(t("Share to Prism"), detail = t("In any app, tap Share and choose Prism."), leading = { Thumbnail(null, "share", "type-image", width = 40.dp, height = 40.dp) })
            Divider(start)
            ListRow(t("Paste a link"), Modifier.testTag("begin.link"), detail = t("A file, a video or a torrent"), leading = { Thumbnail(null, "link", "type-document", width = 40.dp, height = 40.dp) }, trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open("add") }
            Divider(start)
            ListRow(t("Prism Browser"), Modifier.testTag("begin.browser"), detail = t("Browse the web and download what a page plays."), leading = { Thumbnail(null, "globe", "type-video", width = 40.dp, height = 40.dp) }, trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) }) { nav.open(Tab.Browser) }
        }
    }
}
