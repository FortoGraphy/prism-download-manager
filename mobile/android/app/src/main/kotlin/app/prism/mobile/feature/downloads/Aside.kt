package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.EmptyState
import app.prism.mobile.core.isActive
import app.prism.mobile.i18n.t

/** Whose detail stands beside the list when none was opened. */
internal object Aside {
    var id by mutableStateOf<String?>(null)
}

/**
 * The second column of a wide window. It shows the last opened download, else a running one, else
 * the newest. Once chosen it stays until it's gone: it must not change under a finger.
 */
@Composable
fun DownloadsAside() {
    val app = LocalApp.current
    val items by app.store.items.collectAsStateWithLifecycle()
    val shown by remember {
        derivedStateOf {
            val rows = items.all.filter { !it.trashed }
            rows.firstOrNull { it.id == Aside.id } ?: rows.filter { it.status.isActive() && it.hold == null }.maxByOrNull { it.addedAt } ?: rows.maxByOrNull { it.addedAt }
        }
    }
    val item = shown
    SideEffect { if (item != null) Aside.id = item.id }
    if (item != null) key(item.id) { ItemDetail(item, onClose = null) }
    else Box(Modifier.fillMaxSize(), Alignment.Center) { EmptyState("download", t("Nothing here yet"), detail = t("The details of a download will show here.")) }
}
