package app.prism.mobile.feature.downloads

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.core.ffi.Ask
import app.prism.mobile.core.ffi.WebSession
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route

/**
 * The core's question about a link: what it is and everything that can be picked about it. The
 * sheet that opens after pasting and the one about something shared or found in a page are this.
 */
@Composable
fun AnswerSheet(ask: Ask, onClose: () -> Unit, session: WebSession? = null) {
    when (ask) {
        is Ask.File -> FileSheet(ask.capture, onClose, session != null)
        is Ask.Video -> VideoSheet(ask.pageUrl, onClose, session = session)
        is Ask.Torrent -> TorrentSheet(ask.source, onClose)
        is Ask.Links -> LinksSheet(ask.batch, onClose)
        is Ask.Model -> {
            val nav = LocalNav.current
            LaunchedEffect(ask.source) { nav.replace(Route("model", "source" to ask.source)) }
            SheetBody(t("Download a model"), onClose) { SkeletonRows(3) }
        }
    }
}
