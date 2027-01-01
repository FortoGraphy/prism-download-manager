package app.prism.mobile.feature.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.Thumbnail
import app.prism.mobile.components.sudden
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.feature.downloads.How
import app.prism.mobile.feature.downloads.Over
import app.prism.mobile.feature.downloads.OverLine
import app.prism.mobile.feature.downloads.PickRow
import app.prism.mobile.feature.downloads.SpaceLine
import app.prism.mobile.feature.downloads.Subject
import app.prism.mobile.feature.downloads.rememberOver
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism

/**
 * "Download this file?": what a page wants to give, before anything of it is here. Closed in any
 * way but by its main button, it means no.
 */
@Composable
internal fun OfferSheet() {
    val browser = rememberBrowser()
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val catcher = browser.catcher
    val offer = remember { catcher.offers.shown }
    // The question went with its answer, with the end of the process, or it was a page after all.
    val gone = offer == null || offer !in catcher.offers
    LaunchedEffect(gone) { if (gone) nav.close(entry) }
    DisposableEffect(offer) { onDispose { if (offer != null && nav.sheets.none { it.id == entry.id }) catcher.refuse(offer) } }
    if (offer == null) return
    val haptics = Prism.haptics
    val no = {
        catcher.refuse(offer)
        nav.close(entry)
    }
    val files = offer.files
    val one = files.singleOrNull()
    val picked = files.filter { it.picked && it.wrong == null }
    val already = one?.capture?.already
    val problem = one?.let { it.wrong?.let { w -> Problem(Problem.plain(w), Fix.NONE) } ?: it.capture?.takeIf { c -> !c.needsAuth && !it.asking }?.problem?.let { p -> Problem(p, Fix.RETRY) } }
    val signs = one?.capture?.needsAuth == true && already == null
    var user by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val size = if (picked.isNotEmpty() && picked.all { it.size != null }) picked.fold(0uL) { a, f -> a + (f.size ?: 0uL) } else null
    val waits = one?.asking == true
    val over = rememberOver(size).takeIf { picked.isNotEmpty() && already == null && problem == null && !waits } ?: Over.Nothing
    val yes = { how: How ->
        haptics.added()
        catcher.take(offer, how, user, password)
        nav.close(entry)
    }
    SheetBody(
        if (already != null) t("Already in your list") else if (files.size > 1) t("Download {count} files?", "count" to files.size) else t("Download this file?"),
        null, Modifier.sudden(offer), scroll = false,
        footer = {
            if (over == Over.Mobile) PrismButton(t("Download over mobile data"), { yes(How.Mobile) }, Modifier.fillMaxWidth().testTag("browser.offer.yes"), icon = "download")
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                PrismButton(if (one?.wrong != null) t("Close") else t("Cancel"), no, Modifier.weight(1f).testTag("browser.offer.no"), kind = ButtonKind.Secondary)
                if (already != null) PrismButton(t("Show it"), {
                    catcher.refuse(offer)
                    nav.replace(Route("item", "id" to already))
                }, Modifier.weight(1.5f).testTag("add.show"))
                else if (over == Over.Mobile) PrismButton(t("Wait for Wi-Fi"), { yes(How.Wifi) }, Modifier.weight(1.5f).testTag("add.other"), ButtonKind.Secondary)
                else if (one?.wrong == null) PrismButton(
                    if (files.size > 1 && picked.size < files.size) t("Download selected: {count}", "count" to picked.size) else t("Download"), { yes(How.Plain) }, Modifier.weight(1.5f).testTag("browser.offer.yes"), icon = "download", enabled = picked.isNotEmpty() && problem == null,
                )
            }
        },
    ) {
        if (one != null) {
            Subject(shown(one.name), about(one), one.capture?.icon ?: "file", one.capture?.tint ?: "type-other")
            OverLine(over)
            if (already == null) SpaceLine(one.size)
            if (signs) Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
                Text(t("The server wants a user name and password."), style = Prism.type.body, color = Prism.colors.text2)
                TextField(user, { user = it }, Modifier.testTag("add.user"), label = t("User name"), action = ImeAction.Next)
                TextField(password, { password = it }, Modifier.testTag("add.password"), label = t("Password"), password = true, onAction = { yes(How.Plain) })
            }
            if (problem != null) ErrorLine(problem, Modifier.padding(horizontal = 20.dp, vertical = 8.dp)) { catcher.again(one) }
        } else LazyColumn {
            item("over") { OverLine(over) }
            item("space") { SpaceLine(picked.fold(0uL) { a, f -> a + (f.size ?: 0uL) }.takeIf { it > 0uL }) }
            items(files, { it.url }) { f ->
                PickRow(f.picked && f.wrong == null, shown(f.name), f.wrong?.let { t(it) } ?: about(f), {
                    Thumbnail(null, f.capture?.icon ?: if (f.torrent) "torrent" else "file", f.capture?.tint ?: if (f.torrent) "type-archive" else "type-other", width = 42.dp, height = 42.dp)
                }) { f.picked = !f.picked }
            }
        }
    }
}

/** "60 MB · louka.cz" */
@Composable
private fun about(f: Offered): String =
    listOfNotNull(f.size?.let { formatBytes(it) } ?: if (f.torrent) null else if (f.asking) t("Asking the server…") else f.capture?.quality ?: t("Unknown size"), f.host.ifEmpty { null }).joinToString(" · ")
