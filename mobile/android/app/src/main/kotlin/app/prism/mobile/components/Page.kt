package app.prism.mobile.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.LocalWindow
import app.prism.mobile.nav.Width
import app.prism.mobile.theme.Prism

/**
 * Text that grows with the text size only up to [most]: what is large already (a title), or stands
 * in an icon. Everything meant for reading grows all the way.
 */
@Composable
internal fun UpTo(most: Float, content: @Composable () -> Unit) {
    val d = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(most)), content = content)
}

/** The head of a screen: its title, Back when there is where to go, and buttons. */
@Composable
fun PageHeader(title: String, modifier: Modifier = Modifier, actions: @Composable (RowScope.() -> Unit)? = null) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    // Beside the list of Settings a section needs no Back: the list has its own, and it is still there.
    val under = remember(entry) { nav.stack().let { it.getOrNull(it.indexOf(entry) - 1) }?.route?.name }
    val beside = nav.twoPane && under == "settings"
    // As tall with a button as without one, so titles don't jump between tabs.
    // The box of a button is 2 dp smaller than its touch on each side; it ends where the cards end.
    Row(modifier.fillMaxWidth().padding(start = if (entry.id >= 0 && !beside) 18.dp else 20.dp, end = 18.dp, top = 12.dp, bottom = 8.dp).heightIn(min = 48.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        // Screens of tabs have ids below zero and nothing under them.
        if (entry.id >= 0 && !beside) IconButton("arrow-left", t("Back"), { nav.close(entry) }, Modifier.padding(end = 4.dp), filled = true, size = 44.dp)
        Box(Modifier.weight(1f)) { UpTo(1.4f) { Text(title, Modifier.semantics { heading() }, style = Prism.type.h1, maxLines = 2) } }
        actions?.invoke(this)
    }
}

/** The way to Settings, the last button of every main screen; a wider window has it in the rail. */
@Composable
fun SettingsButton() {
    val nav = LocalNav.current
    if (LocalWindow.current.width == Width.Compact) IconButton("settings", t("Settings"), { nav.open("settings") }, Modifier.testTag("settings"), filled = true, size = 44.dp)
}

/** A plain screen that scrolls: a header and content. Long lists use `LazyColumn` with [LocalSpace]. */
@Composable
fun Page(title: String, modifier: Modifier = Modifier, actions: @Composable (RowScope.() -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(LocalSpace.current), horizontalAlignment = Alignment.CenterHorizontally) {
        PageHeader(title, actions = actions)
        Column(Modifier.widthIn(max = 720.dp), content = content)
    }
}
