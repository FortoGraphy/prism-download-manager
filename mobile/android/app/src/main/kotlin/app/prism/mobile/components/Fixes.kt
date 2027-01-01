package app.prism.mobile.components

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.core.Problem
import app.prism.mobile.core.Via
import app.prism.mobile.core.ffi.Fix
import app.prism.mobile.core.ffi.Item
import app.prism.mobile.LocalApp
import app.prism.mobile.feature.browser.again
import app.prism.mobile.feature.downloads.canChangeQuality
import app.prism.mobile.feature.downloads.isTorrent
import app.prism.mobile.feature.downloads.page
import app.prism.mobile.i18n.tk
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Route

/** What can be repaired from any screen; for the rest the screen of the download has its forms. */
private val ANYWHERE = setOf(Fix.RETRY, Fix.FREE_SPACE, Fix.NETWORK_SETTINGS, Fix.OPEN_BROWSER)
private val FORMS = setOf(Fix.SIGN_IN, Fix.CHANGE_ADDRESS, Fix.ARCHIVE_PASSWORD, Fix.RESTART)

/**
 * The problem with a button that really does something here: what this place can't repair is
 * offered as "Try again".
 */
fun Problem.fixable(item: Item?): Problem = when {
    fix == Fix.NONE || fix in ANYWHERE || item != null && fix in FORMS -> this
    // Only what has nothing on the disk yet can go to another folder.
    fix == Fix.CHOOSE_FOLDER && item != null && !item.isTorrent && item.downloaded == 0uL -> this
    fix == Fix.CHOOSE_QUALITY && item?.canChangeQuality() == true -> this
    else -> copy(fix = Fix.RETRY)
}

/**
 * Does what the button of a problem says. [retry] is "Try again" of this place; [item] is the
 * download the problem is about and [url] what to open in Prism Browser: its page, where a new
 * link can be got, not the link that has just failed.
 */
@Composable
fun rememberFix(item: Item? = null, url: String? = item?.let { page(it) ?: it.url }, retry: () -> Unit): (Fix) -> Unit {
    val nav = LocalNav.current
    val app = LocalApp.current
    val context = LocalContext.current
    val again by rememberUpdatedState(retry)
    val about by rememberUpdatedState(item)
    val address by rememberUpdatedState(url)
    return remember(nav, app, context) {
        { fix ->
            when (fix) {
                Fix.FREE_SPACE -> if (nav.has("storage")) nav.open("storage") else context.openSettings(fix)
                Fix.NETWORK_SETTINGS -> context.openSettings(fix)
                Fix.OPEN_BROWSER -> nav.open("browser", "url" to address)
                Fix.RESTART -> about?.let { i -> app.actions.run { it.again(i) } } ?: again()
                Fix.CHOOSE_FOLDER -> about?.let { nav.open("act", "do" to "move", "ids" to it.id) } ?: again()
                Fix.CHOOSE_QUALITY -> about?.let { nav.open("quality", "id" to it.id) } ?: again()
                in FORMS -> about?.let { nav.open(Route("repair", "id" to it.id, "fix" to fix.name)) } ?: again()
                else -> again()
            }
        }
    }
}

/** Opens the place in the system's settings that helps with [fix]; `false` when none does. */
internal fun Context.openSettings(fix: Fix): Boolean {
    val actions = when (fix) {
        Fix.FREE_SPACE -> listOf(Settings.ACTION_INTERNAL_STORAGE_SETTINGS, Settings.ACTION_SETTINGS)
        // A small panel over the app, with Wi-Fi and mobile data in it.
        Fix.NETWORK_SETTINGS -> listOf(Settings.Panel.ACTION_INTERNET_CONNECTIVITY, Settings.ACTION_WIRELESS_SETTINGS)
        else -> return false
    }
    // Not every phone has all of them.
    return actions.any { runCatching { startActivity(Intent(it).apply { if (this@openSettings !is Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }) }.isSuccess }
}

private val OFFLINE = tk("You're offline. Connect and try it again.")

/** With no connection at all the address isn't to blame, and the phone knows it. */
@Composable
internal fun Problem.orOffline(): Problem {
    val via by LocalApp.current.monitors.via.collectAsStateWithLifecycle()
    return if (via == Via.None && (fix == Fix.RETRY || fix == Fix.OPEN_BROWSER || fix == Fix.NETWORK_SETTINGS)) Problem(Problem.plain(OFFLINE), Fix.NETWORK_SETTINGS) else this
}
