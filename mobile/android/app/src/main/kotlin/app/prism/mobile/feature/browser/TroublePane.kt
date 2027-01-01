package app.prism.mobile.feature.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.openSettings
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** What stands in place of a page that isn't there: it's loading, didn't come, or crashed. */
@Composable
internal fun TroublePane(browser: Browser, tab: BrowserTab, onBack: () -> Unit) {
    val c = Prism.colors
    val error = tab.error
    if (error == null && !tab.crashed) {
        // White of an empty web view would blink in the dark look.
        if (tab.blank) Box(Modifier.fillMaxSize().background(c.canvas).background(c.raised))
        return
    }
    val context = LocalContext.current
    val danger = error?.kind == Trouble.Certificate || error?.kind == Trouble.Dangerous
    val host = Addresses.host(error?.url ?: tab.url)
    Column(
        Modifier.fillMaxSize().background(c.canvas).background(c.raised).pointerInput(Unit) { detectTapGestures { } }.testTag("browser.trouble").verticalScroll(rememberScrollState())
            .padding(horizontal = 28.dp, vertical = 48.dp).semantics { liveRegion = LiveRegionMode.Polite },
        Arrangement.spacedBy(10.dp, Alignment.CenterVertically), Alignment.CenterHorizontally,
    ) {
        val tint = if (danger) c.danger else c.accent
        Box(Modifier.size(64.dp).background(tint.copy(alpha = 0.13f), Radii.card), Alignment.Center) {
            Icon(if (danger) "shield" else if (error == null) "warning" else if (error.kind == Trouble.Offline) "wifi" else "globe", null, size = 28.dp, tint = tint)
        }
        Text(if (error == null && tab.ended) t("Prism stopped the page") else title(error), Modifier.padding(top = 8.dp).widthIn(max = 420.dp).semantics { heading() }, style = Prism.type.h2, align = TextAlign.Center)
        Text(if (error == null && tab.ended) t("It didn't respond. You can load it again.") else detail(error, host), Modifier.widthIn(max = 440.dp), style = Prism.type.body, color = c.text2, align = TextAlign.Center)
        if (host.isNotEmpty() && error != null && error.kind != Trouble.Certificate) Text(listOfNotNull(host, error.code).joinToString(" · "), style = Prism.type.mono, color = c.text3, align = TextAlign.Center)
        FlowRow(Modifier.padding(top = 12.dp), Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally), Arrangement.spacedBy(10.dp)) {
            // The way back is the one that helps with a page that may be a trap.
            if (danger) PrismButton(t("Back"), onBack, small = true)
            PrismButton(t("Load again"), { browser.reload(tab) }, Modifier.testTag("browser.again"), kind = if (danger) ButtonKind.Ghost else ButtonKind.Primary, small = true)
            // Such an address seldom begins to work, so the way back stands here too.
            if (error?.code != null) PrismButton(t("Back"), onBack, Modifier.testTag("browser.leave"), kind = ButtonKind.Secondary, small = true)
            if (error?.kind == Trouble.Offline) PrismButton(t("Network settings"), { context.openSettings(Fix.NETWORK_SETTINGS) }, kind = ButtonKind.Secondary, small = true)
        }
    }
}

@Composable
private fun title(error: PageError?): String = when (error?.kind) {
    null -> t("The page crashed")
    Trouble.Offline -> t("You're offline")
    Trouble.NoServer -> t("This site can't be found")
    Trouble.Refused -> t("The site doesn't answer")
    Trouble.Slow -> t("The page didn't answer in time.")
    Trouble.Certificate -> t("The connection isn't safe")
    Trouble.Dangerous -> t("This page is dangerous")
    Trouble.Circle -> t("The page only sends you around")
    Trouble.Missing -> t("This page isn't here")
    Trouble.Closed -> t("The site doesn't let you in here")
    Trouble.Broken -> t("The site is having trouble")
    Trouble.NoWebView -> t("Pages can't be shown now")
    Trouble.Other -> t("The page couldn't be loaded")
}

@Composable
private fun detail(error: PageError?, host: String): String = when (error?.kind) {
    null -> t("The rest of Prism goes on. Load the page again.")
    Trouble.Offline -> t("Connect to Wi-Fi or turn mobile data on, then load the page again.")
    Trouble.NoServer -> t("Check the address, whether there isn't a mistake in it.")
    Trouble.Refused -> t("It may be only for a while. Try it again later.")
    Trouble.Slow -> t("The site or your connection is too slow now.")
    Trouble.Certificate -> t("The site didn't prove that it really is {site}, so Prism stopped the page. Somebody could read what you send, or give you something else. It's often a mistake of the site or a wrong date in the device.", "site" to host)
    Trouble.Dangerous -> t("Google Safe Browsing warns that it may steal passwords or harm the device. Prism didn't open it.")
    Trouble.Circle -> t("It keeps sending you from one address to another. Clearing its cookies may help.")
    Trouble.Missing -> t("The site doesn't have anything at this address. It may have been moved or deleted.")
    Trouble.Closed -> t("You may have to sign in first, or the page isn't for everybody.")
    Trouble.Broken -> t("It may be only for a while. Try it again later.")
    Trouble.NoWebView -> t("The system part that shows pages (Android System WebView) is missing or is just being updated. Try it again in a while.")
    Trouble.Other -> t("Something went wrong. Try it again.")
}
