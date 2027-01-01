package app.prism.mobile.share

import android.content.Context
import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.PrismApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProgressBeam
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.fixable
import app.prism.mobile.components.openSettings
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Hold
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.core.ffi.MobileData
import app.prism.mobile.core.ffi.MobileDataQuestion
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.feature.downloads.AddedCard
import app.prism.mobile.feature.downloads.TellRow
import app.prism.mobile.feature.downloads.name
import app.prism.mobile.feature.downloads.todo
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** What "Share to Prism" shows: it works, it downloads, or a question for the app. */
@Composable
fun ShareSheet(model: ShareModel, onClose: () -> Unit, onOpen: (Route) -> Unit) {
    val state by model.state.collectAsStateWithLifecycle()
    val haptics = Prism.haptics
    val done = (state as? ShareModel.State.Done)?.update
    val started = done?.state as? ShareState.Started
    val app = LocalApp.current
    val items by app.store.items.collectAsStateWithLifecycle()
    // A site takes its time to answer, but the download stands in the list at once, under the
    // same id: it is shown from the start.
    val added = started?.items ?: listOfNotNull(done?.takeIf { it.state is ShareState.Working }?.let { items[it.id] })
    val began = added.isNotEmpty()
    LaunchedEffect(began, model.turn) { if (began) haptics.added() }
    val ask by app.asks.notifications.collectAsStateWithLifecycle()
    // Only about what was shared now; the rest is asked in the app.
    val asked by app.store.mobileDataQuestion.collectAsStateWithLifecycle()
    val question = asked?.let { q -> added.map { it.id }.filter { it in q.ids }.takeIf { it.isNotEmpty() }?.let { MobileDataQuestion(it, null) } }
    // "Torrents only on Wi-Fi" keeps them without a question; here a yes for these is at hand, too.
    val settings by app.store.settings.collectAsStateWithLifecycle()
    val shut = settings?.mobile?.network?.let { it.policy == MobileData.WIFI_ONLY || app.monitors.roams && !it.roaming } != false
    val held = if (shut || question != null) emptyList() else added.mapNotNull { items[it.id] }.filter { it.wifiBySettings && it.hold == Hold.WIFI }.map { it.id }
    // A missing file or a full phone shows right after the start: that must not slip away.
    val failed = began && added.any { items[it.id]?.status == Status.FAILED }
    // What is still being read goes on without the sheet too; should it end with a question, a
    // notification says so.
    val over = began && !failed || done?.state is ShareState.Already
    // Small files are here before the sheet closes.
    val finished = began && added.all { items[it.id]?.status == Status.COMPLETED }
    val context = LocalContext.current
    LaunchedEffect(state is ShareModel.State.Over) { if (state is ShareModel.State.Over) onClose() }
    // It said what it had to; with a question on it, it waits.
    LaunchedEffect(over, question != null, model.turn) {
        if (over && question == null) {
            delay(if (context.reads()) 20_000 else 6_000)
            onClose()
        }
    }
    // Closed without a tap it waits for Wi-Fi, and nobody asks again.
    val open by rememberUpdatedState(question)
    val offered by rememberUpdatedState(ask && began)
    DisposableEffect(Unit) {
        onDispose {
            open?.let { q -> app.scope.launch { app.asks.mobileData(q, false) } }
            if (offered) app.asks.notificationsPassed()
        }
    }
    val title = when {
        failed -> t("A download failed")
        finished -> t("Downloaded")
        began -> t("Added to downloads")
        done?.state is ShareState.Already -> t("Already in the list")
        else -> t("Prism")
    }
    SheetBody(
        title, onClose, Modifier.testTag("share"),
        footer = {
            question?.let { q ->
                PrismButton(t("Download now over mobile data"), { app.scope.launch { app.asks.mobileData(q, true) } }, Modifier.fillMaxWidth())
            }
            if (held.isNotEmpty()) PrismButton(t("Download now over mobile data"), { app.actions.run { it.answerMobileData(held, true) } }, Modifier.fillMaxWidth().testTag("share.mobile"), ButtonKind.Secondary, icon = "cellular")
            // Several links: all of them with one tap, or picked in the app.
            val links = ((done?.state as? ShareState.Asking)?.ask as? Ask.Links)?.batch
            if (links != null) PrismButton(t("Download {count} files", "count" to links.links.size), { model.all(links) }, Modifier.fillMaxWidth().testTag("share.all"), icon = "download")
            // As high as the higher one, when large text breaks one of them.
            Row(Modifier.height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
                // Then there is nothing to cancel.
                val one = added.singleOrNull()?.takeIf { finished }
                if (one != null) PrismButton(t("Open"), {
                    app.wish.value = PrismApp.Wish(one.id, files = false)
                    onOpen(Route("downloads"))
                }, Modifier.weight(1f).fillMaxHeight().testTag("share.file"))
                else if (added.isNotEmpty() && !finished) PrismButton(if (failed) t("Remove") else t("Cancel"), {
                    app.actions.cancel(added)
                    onClose()
                }, Modifier.weight(1f).fillMaxHeight().testTag("share.cancel"), ButtonKind.Secondary)
                val page = done?.state is ShareState.Page
                PrismButton(if (page) t("Open in Prism Browser") else if (links != null) t("Pick in Prism") else t("Open Prism"), {
                    // Opened, it's settled; the rest stays among the cards at home until it is.
                    if (page) app.actions.run { it.shareDone(done.id) }
                    onOpen(route(done, added))
                }, Modifier.weight(1f).fillMaxHeight().testTag("share.open"), if (page) ButtonKind.Primary else ButtonKind.Secondary)
            }
        },
    ) {
        val left = (state as? ShareModel.State.Done)?.left ?: 0
        if (left > 0) ListRow(t("{count} files couldn't be used", "count" to left), icon = "info", titleLines = 3)
        if (began) {
            added.take(3).forEach { key(it.id) { AddedCard(it, onQuality = { i -> onOpen(Route("quality", "id" to i.id)) }, onFiles = { i ->
                app.wish.value = PrismApp.Wish(i.id, files = true)
                onOpen(Route("downloads"))
            }) } }
            if (added.size > 3) Text(t("…and {count} more", "count" to added.size - 3), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text2)
            if (ask) TellRow(Modifier.padding(horizontal = 20.dp), leading = { Box(Modifier.width(50.dp), Alignment.Center) { Icon("bell", null, size = 20.dp, tint = Prism.colors.text2) } })
        } else when (val s = state) {
            ShareModel.State.Working -> Reading(null)
            ShareModel.State.Over -> SkeletonRows(1)
            is ShareModel.State.Failed -> ErrorLine(s.problem.fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) { fix -> if (!context.openSettings(fix)) model.again() }
            is ShareModel.State.Done -> when (val what = s.update.state) {
                ShareState.Working -> Reading(s.update.title)
                // Its downloads are shown above.
                is ShareState.Started -> SkeletonRows(1)
                is ShareState.Already -> AddedCard(what.item)
                is ShareState.Page -> ListRow(s.update.title, detail = t("There is nothing to download on this page itself. Open it in Prism Browser and pick what you want."), icon = "globe", detailLines = 8)
                is ShareState.Asking -> ListRow(what.ask.name() ?: s.update.title.ifBlank { "BitTorrent" }, detail = what.ask.todo(), icon = "download", onClick = { onOpen(route(s.update, added)) })
                is ShareState.Files -> ListRow(s.update.title, icon = "file")
                is ShareState.Failed -> ErrorLine(Problem(what.text, what.fix).fixable(null), Modifier.padding(horizontal = 20.dp, vertical = 12.dp)) { fix ->
                    if (fix == Fix.OPEN_BROWSER) {
                        app.actions.run { it.shareDone(s.update.id) }
                        onOpen(Route("browser", "url" to what.url))
                    } else if (!context.openSettings(fix)) model.again()
                }
            }
        }
    }
}

/** Mostly it takes a moment; a slow server can take a minute, and that needs words. */
@Composable
private fun Reading(title: String?) {
    var slow by remember { mutableStateOf(title != null) }
    LaunchedEffect(Unit) {
        delay(800)
        slow = true
    }
    if (!slow) return SkeletonRows(1)
    ListRow(title ?: t("Finding out what it is…"), detail = if (title == null) null else t("Finding out what it is…"), icon = "link")
    ProgressBeam(null, Prism.colors.accent, Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
}

/** Where the app opens to go on with it. What isn't over is among the cards at home too. */
private fun route(update: ShareUpdate?, added: List<Item>): Route = when (val s = update?.state) {
    is ShareState.Started, ShareState.Working -> added.singleOrNull()?.let { Route("item", "id" to it.id) } ?: Route("downloads")
    is ShareState.Already -> Route("item", "id" to s.item.id)
    is ShareState.Page -> Route("browser", "url" to s.url)
    // A torrent that came as a file is known only here.
    is ShareState.Asking -> (s.ask as? Ask.Torrent)?.source?.takeIf { it.startsWith("content:") }?.let { Route("add", "torrent" to it) } ?: Route("add", "share" to update.id)
    else -> Route("downloads")
}

/** A screen reader needs longer than six seconds. */
private fun Context.reads() = (getSystemService(Context.ACCESSIBILITY_SERVICE) as? AccessibilityManager)?.isTouchExplorationEnabled == true
