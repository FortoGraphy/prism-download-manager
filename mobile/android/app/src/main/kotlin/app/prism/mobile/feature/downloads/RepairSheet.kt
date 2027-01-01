package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.fixable
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.ItemChange
import app.prism.mobile.core.label
import app.prism.mobile.format.title
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.share.Shared
import app.prism.mobile.theme.Prism

/** What a failed download needs from the user: a new address, a sign-in, or an archive's password. */
@Composable
fun RepairSheet(id: String, what: String) {
    val app = LocalApp.current
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val items by app.store.items.collectAsStateWithLifecycle()
    val item = items[id]
    val fix = Fix.entries.firstOrNull { it.name == what }
    val phase by app.store.phase.collectAsStateWithLifecycle()
    LaunchedEffect(item == null || fix == null, phase) { if ((item == null || fix == null) && phase !is Phase.Starting) nav.close(entry) }
    if (item == null || fix == null) return
    var text by rememberSaveable { mutableStateOf(if (fix == Fix.CHANGE_ADDRESS) item.url else "") }
    // Not saved with the screen: a password doesn't belong in the system's memory of it.
    var password by remember { mutableStateOf("") }
    val doing = rememberDoing()
    val ready = if (fix == Fix.ARCHIVE_PASSWORD) password.isNotEmpty() else text.isNotBlank()
    val go = {
        if (ready) doing.run {
            app.core.call { core ->
                when (fix) {
                    Fix.ARCHIVE_PASSWORD -> core.extractArchiveFile(item.path, password, false)
                    Fix.CHANGE_ADDRESS -> core.changeItem(id, change(url = text.trim()))
                    else -> core.changeItem(id, change(username = text.trim(), password = password))
                }
                if (fix != Fix.ARCHIVE_PASSWORD) core.startItems(listOf(id))
            }
            nav.close(entry)
        }
    }
    SheetBody(
        fix.label().orEmpty(), { nav.close(entry) },
        footer = { PrismButton(t("Try again"), go, Modifier.fillMaxWidth().testTag("repair.go"), enabled = ready, busy = doing.busy) },
    ) {
        Column(Modifier.padding(horizontal = 20.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp)) {
            Text(item.title, style = Prism.type.small, color = Prism.colors.text2, maxLines = 2)
            if (fix == Fix.CHANGE_ADDRESS) TextField(text, { text = Shared.capped(it) }, label = t("New address"), icon = "link", keyboard = KeyboardType.Uri, onAction = go)
            if (fix == Fix.SIGN_IN) TextField(text, { text = Shared.capped(it) }, label = t("User name"), action = ImeAction.Next)
            if (fix != Fix.CHANGE_ADDRESS) TextField(password, { password = it }, label = t("Password"), password = true, onAction = go)
            doing.problem?.let { ErrorLine(it.fixable(null), onFix = rememberFix { go() }) }
        }
    }
}

