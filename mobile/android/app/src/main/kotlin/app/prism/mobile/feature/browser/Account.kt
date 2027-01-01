package app.prism.mobile.feature.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ConfirmDialog
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.feature.tube.IMPORT
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** The way to it on the browser's main page. A dot says that somebody is signed in. */
@Composable
internal fun AccountButton(signedIn: Boolean, onClick: () -> Unit) {
    val c = Prism.colors
    val state = if (signedIn) t("Signed in") else ""
    Box {
        IconButton("user", t("Account"), onClick, Modifier.testTag("browser.account").semantics { if (state.isNotEmpty()) stateDescription = state }, filled = true, size = 44.dp)
        if (signedIn) Box(Modifier.align(Alignment.TopEnd).offset((-6).dp, 6.dp).size(13.dp).background(c.canvas, CircleShape).padding(2.dp).background(c.accent, CircleShape))
    }
}

/** YouTube in the browser with the user's own account, for those who want it. Prism Tube stays without one. */
@Composable
internal fun AccountSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    var asks by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) { browser.lookAtAccount() }
    val on = browser.signedIn
    SheetBody(
        t("YouTube with your account"), { nav.close(entry) },
        footer = {
            if (on) PrismButton(t("Sign out"), { asks = true }, Modifier.fillMaxWidth().testTag("account.out"), kind = ButtonKind.Danger, busy = doing.busy)
            else {
                PrismButton(t("Sign in with Google"), { browser.account(Google.SIGN_IN) }, Modifier.fillMaxWidth().testTag("account.in"), icon = "user")
                PrismButton(t("Bring subscriptions without an account"), {
                    nav.closeSheets()
                    nav.open(IMPORT)
                }, Modifier.fillMaxWidth().testTag("account.import"), kind = ButtonKind.Secondary, icon = "import")
            }
        },
    ) {
        doing.problem?.let { ErrorLine(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
        if (on) Group(listOf<@Composable () -> Unit>(
            { Page(t("For you"), "home", "") },
            { Page(t("Subscriptions"), "play", "feed/subscriptions") },
            { Page(t("Watch history"), "history", "feed/history") },
            { Page(t("Your playlists"), "playlist", "feed/playlists") },
        )) else {
            Text(
                t("Optional. You sign in on Google's own page in Prism Browser. Prism never sees your password and the sign-in stays on this device."),
                Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.body,
            )
            Text(
                t("Google sometimes refuses to sign you in in other browsers. Prism doesn't go around that."),
                Modifier.padding(start = 20.dp, end = 20.dp, top = 8.dp, bottom = 8.dp), style = Prism.type.small, color = Prism.colors.text2,
            )
        }
    }
    if (asks) ConfirmDialog(
        t("Sign out of Google and YouTube?"), t("Sign out"), onConfirm = { doing.run { browser.signOut() } }, onDismiss = { asks = false },
        detail = t("Their cookies and saved data are deleted from Prism Browser. Nothing changes in your account."), danger = true,
    )
}

/**
 * What YouTube picks for the account is only in the browser, and nobody looks for it in a panel: the
 * way to it on the first page of Prism Tube. Only for who is signed in, see [accountOn].
 */
@Composable
internal fun AccountCard(modifier: Modifier = Modifier) {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val c = Prism.colors
    Column(modifier.padding(horizontal = 20.dp).fillMaxWidth().testTag("tube.account").background(c.raised, Radii.card).border(1.dp, c.line, Radii.card).padding(16.dp), Arrangement.spacedBy(14.dp)) {
        Row(Modifier.semantics(mergeDescendants = true) {}, Arrangement.spacedBy(14.dp), Alignment.CenterVertically) {
            Box(Modifier.background(c.accentSoft, Radii.control).padding(10.dp)) { Icon("user", null, size = 22.dp, tint = c.accent) }
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(t("YouTube with your account"), style = Prism.type.bodyStrong)
                Text(t("Opens in Prism Browser"), style = Prism.type.small, color = c.text2)
            }
        }
        Halves {
            PrismButton(t("For you"), { browser.account(Google.YOUTUBE, nav) }, Modifier.testTag("tube.account.home"), ButtonKind.Secondary, "home", small = true)
            PrismButton(t("Subscriptions"), { browser.account(Google.YOUTUBE + "feed/subscriptions", nav) }, Modifier.testTag("tube.account.subscriptions"), ButtonKind.Secondary, "play", small = true)
        }
    }
}

/** Two buttons of the same width beside each other, or under each other when their words need the room. */
@Composable
private fun Halves(content: @Composable () -> Unit) = Layout(content) { buttons, c ->
    val gap = 10.dp.roundToPx()
    val half = (c.maxWidth - gap) / 2
    val beside = buttons.all { it.maxIntrinsicWidth(Constraints.Infinity) <= half }
    val wide = if (beside) half else c.maxWidth
    val high = if (beside) buttons.maxOf { it.minIntrinsicHeight(half) } else 0
    val all = buttons.map { it.measure(Constraints(minWidth = wide, maxWidth = wide, minHeight = high)) }
    layout(c.maxWidth, if (beside) all.maxOf { it.height } else all.sumOf { it.height } + gap) {
        var at = 0
        for (p in all) {
            if (beside) p.placeRelative(at, 0) else p.placeRelative(0, at)
            at += (if (beside) p.width else p.height) + gap
        }
    }
}

/**
 * Whether somebody is signed in to YouTube in the browser; `null` = not known yet, for a moment right
 * after the app's start. Who asks waits with what stands under the card, so nothing moves later. An
 * answer that takes too long counts from the next time on.
 */
@Composable
internal fun accountOn(): Boolean? {
    val browser = rememberBrowser()
    val app = LocalApp.current
    var late by remember { mutableStateOf(false) }
    LaunchedEffect(browser) {
        if (browser.looked) return@LaunchedEffect
        app.scope.launch { browser.lookAtAccount() }
        delay(WAITS)
        late = !browser.looked
    }
    return if (late) false else if (browser.looked) browser.signedIn else null
}

private const val WAITS = 600L

@Composable
private fun Page(title: String, icon: String, path: String) {
    val browser = rememberBrowser()
    ListRow(title, Modifier.testTag("account.${path.ifEmpty { "home" }}"), icon = icon) { browser.account(Google.YOUTUBE + path) }
}
