package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.ProxyButton
import app.prism.mobile.components.Spinner
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.ShareState
import app.prism.mobile.core.ffi.ShareUpdate
import app.prism.mobile.core.label
import app.prism.mobile.core.tr
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import kotlinx.coroutines.delay

/** What shows as cards: what is only being read shows when it takes long, or it would just flash. */
@Composable
fun rememberShareCards(): List<ShareUpdate> {
    val store = LocalApp.current.store
    val shares by store.shares.collectAsStateWithLifecycle()
    val items by store.items.collectAsStateWithLifecycle()
    val working = shares.filter { it.state is ShareState.Working }.map { it.id }.toSet()
    var slow by remember { mutableStateOf(emptySet<String>()) }
    LaunchedEffect(working) {
        delay(1500)
        slow = working
    }
    return shares.filter {
        when (it.state) {
            // Mostly its download stands in the list already, under the same id: that says it all.
            ShareState.Working -> it.id in slow && items[it.id] == null
            is ShareState.Asking, is ShareState.Page, is ShareState.Failed -> true
            else -> false
        }
    }
}

/**
 * What was shared to Prism and isn't over: it is still being read, asks something or failed.
 * It stays here, also after the app was closed, until the user answers it or puts it away.
 */
@Composable
internal fun ShareRow(s: ShareUpdate) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val away: @Composable () -> Unit = {
        IconButton("close", t("Put away"), { app.actions.run { it.shareDone(s.id) } }, Modifier.testTag("share.${s.id}.away"), iconSize = 18.dp)
    }
    val answer = { nav.open("add", "share" to s.id) }
    val name = shown(s.title).ifEmpty { t("Shared link") }
    when (val state = s.state) {
        ShareState.Working -> ListRow(name, detail = t("Finding out what it is…"), icon = "link", trailing = {
            Spinner(20.dp)
            away()
        })
        is ShareState.Asking -> ListRow(state.ask.name() ?: name, detail = state.ask.todo(), icon = "download", trailing = { away() }, onClick = { answer() })
        is ShareState.Page -> {
            val open = rememberFix(url = state.url) {}
            ListRow(name, detail = t("There is nothing to download on this page itself. Open it in Prism Browser and pick what you want."), icon = "globe", detailLines = 8, trailing = { away() }) {
                open(Fix.OPEN_BROWSER)
                app.actions.run { it.shareDone(s.id) }
            }
        }
        is ShareState.Failed -> Column {
            val problem = Problem(state.text, state.fix).fixable(null)
            val repair = rememberFix(url = state.url) { app.actions.run { it.shareRetry(s.id) } }
            ListRow(name, detail = problem.text.tr(), icon = "status-error", detailLines = 10, trailing = { away() })
            if (problem.proxy) ProxyButton(ButtonKind.Secondary, true, Modifier.padding(start = 50.dp, bottom = 10.dp))
            problem.fix.label()?.let { label ->
                PrismButton(label, { repair(problem.fix) }, Modifier.padding(start = 50.dp, bottom = 10.dp).testTag("share.${s.id}.fix"), ButtonKind.Secondary, small = true)
            }
        }
        // These are over as soon as they come.
        is ShareState.Started, is ShareState.Already, is ShareState.Files -> Unit
    }
}

/** What the user is to do. */
internal fun Ask.todo(): String = when {
    this !is Ask.File -> t("Choose what to download")
    capture.needsAuth -> t("The server wants a user name and password.")
    else -> t("Confirm the download")
}

/** The file or the number of links; of a site only its name is known yet. */
internal fun Ask.name(): String? = when (this) {
    is Ask.File -> shown(capture.fileName).ifEmpty { null }
    is Ask.Links -> t("{count} files", "count" to batch.links.size)
    is Ask.Model -> shown(source)
    is Ask.Video, is Ask.Torrent -> null
}
