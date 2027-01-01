package app.prism.mobile.feature.downloads

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.MenuItem
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.Text
import app.prism.mobile.components.ValueMenu
import app.prism.mobile.core.ffi.MobileDataNeed
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.feature.settings.displayName
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.theme.Prism
import kotlinx.coroutines.delay

/** What mobile data mean for something that is about to be added; the core decides, the panel says it before the tap. */
internal enum class Over { Nothing, Mobile, Wifi, WifiOnly }

/** What the tap said about mobile data. */
internal enum class How { Plain, Mobile, Wifi }

/** @param size All that is picked; `null` while it isn't known. */
@Composable
internal fun rememberOver(size: ULong?, torrent: Boolean = false, wifiOnly: Boolean = false): Over {
    val app = LocalApp.current
    val via by app.monitors.via.collectAsStateWithLifecycle()
    val settings by app.store.settings.collectAsStateWithLifecycle()
    var over by remember { mutableStateOf(Over.Nothing) }
    LaunchedEffect(size, torrent, wifiOnly, via, settings) {
        // Somebody who ticked "Only on Wi-Fi" has answered. The core hears about a new connection
        // a moment after the app, so it is asked once more.
        repeat(3) {
            over = if (wifiOnly) Over.Nothing else app.core.call {
                when (it.mobileDataFor(size, torrent)) {
                    MobileDataNeed.NOTHING -> Over.Nothing
                    MobileDataNeed.OVER_MOBILE -> Over.Mobile
                    MobileDataNeed.WAITS_FOR_WIFI -> if (it.mobileDataPossible()) Over.Wifi else Over.WifiOnly
                }
            }
            delay(800)
        }
    }
    return over
}

/** One quiet line under the size; nothing when there is nothing to say. */
@Composable
internal fun OverLine(over: Over) {
    if (over == Over.Nothing) return
    val c = Prism.colors
    Row(Modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("add.over"), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Icon(if (over == Over.Mobile) "cellular" else "wifi", null, size = 18.dp, tint = c.text2)
        Text(if (over == Over.Mobile) t("Over mobile data") else t("It waits for Wi-Fi"), style = Prism.type.small, color = c.text2, maxLines = 2)
    }
}

/**
 * How every panel of Add ends: one button that says what it does. Over mobile data, where it costs
 * something, the other way stands under it, and the tap is the only question about it.
 */
@Composable
internal fun StartButtons(title: String, busy: Boolean, enabled: Boolean, at: Start = Start.Now, over: Over = Over.Nothing, onStart: (Start, How) -> Unit) {
    val queues by LocalApp.current.store.queues.collectAsStateWithLifecycle()
    val now = at == Start.Now
    val main = when {
        busy -> t("Starting…")
        !now -> whenWords(at, queues.firstOrNull { it.id == (at as? Start.Queue)?.id }?.name)
        over == Over.Mobile -> t("Download over mobile data")
        over != Over.Nothing -> t("Wait for Wi-Fi")
        else -> title
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        PrismButton(main, { onStart(at, if (now && over == Over.Mobile) How.Mobile else if (now && over == Over.Wifi) How.Wifi else How.Plain) }, Modifier.fillMaxWidth().testTag("add.download"), icon = if (now && over != Over.Nothing && over != Over.Mobile) "wifi" else "download", enabled = enabled, busy = busy)
        if (now && (over == Over.Mobile || over == Over.Wifi)) PrismButton(
            if (over == Over.Mobile) t("Wait for Wi-Fi") else t("Download over mobile data"), { onStart(at, if (over == Over.Mobile) How.Wifi else How.Mobile) },
            Modifier.fillMaxWidth().testTag("add.other"), ButtonKind.Secondary, enabled = enabled && !busy,
        )
    }
}

@Composable
private fun whenWords(at: Start, queue: String?): String = when (at) {
    Start.Now -> t("Now")
    Start.Later -> t("Download later")
    is Start.Queue -> t("Add to {queue}", "queue" to displayName(queue.orEmpty()))
}

/** When it starts: now, later by hand, or with a queue. */
@Composable
internal fun WhenRow(at: Start, onPick: (Start) -> Unit) {
    val queues by LocalApp.current.store.queues.collectAsStateWithLifecycle()
    var open by remember { mutableStateOf(false) }
    Box {
        ListRow(t("Start"), Modifier.testTag("add.when"), whenWords(at, queues.firstOrNull { it.id == (at as? Start.Queue)?.id }?.name), "clock", trailing = { Icon("chevrons-up-down", null, tint = Prism.colors.text3) }) { open = true }
        ValueMenu(open, { open = false }) {
            MenuItem(t("Now"), { open = false; onPick(Start.Now) }, "download", at == Start.Now)
            MenuItem(t("Download later"), { open = false; onPick(Start.Later) }, "pause", at == Start.Later)
            queues.sortedBy { it.position }.forEach { q -> MenuItem(t("Add to {queue}", "queue" to displayName(q.name)), { open = false; onPick(Start.Queue(q.id)) }, "queue", (at as? Start.Queue)?.id == q.id) }
        }
    }
}
