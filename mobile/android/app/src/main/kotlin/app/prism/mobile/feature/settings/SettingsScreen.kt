package app.prism.mobile.feature.settings

import android.content.Intent
import android.provider.Settings
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.ButtonKind
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Page
import app.prism.mobile.components.PageHeader
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SearchField
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.rememberFix
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Group
import app.prism.mobile.core.ffi.RowKind
import app.prism.mobile.core.ffi.Section
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.LocalSpace
import app.prism.mobile.nav.Nav
import app.prism.mobile.nav.Route
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii

/** One section of the settings: `id`, and `at` to come to a row of it. */
internal const val SECTION = "settings.section"

/** The sections of the settings with a search over all of them. */
@Composable
fun SettingsScreen(at: String?) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val state = rememberSettings()
    val values = rememberValues()
    val schema = state.schema

    // A link into the settings goes on to its section, once.
    var went by rememberSaveable { mutableStateOf(at == null) }
    LaunchedEffect(schema.isEmpty(), went) {
        if (went || schema.isEmpty()) return@LaunchedEffect
        went = true
        placeOf(schema, at.orEmpty())?.let { p ->
            val screen = schema.first { it.id == p.section }.onlyScreen()
            nav.open(if (screen != null) Route(screen) else Route(SECTION, "id" to p.section, "at" to p.row))
        }
    }

    var query by rememberSaveable { mutableStateOf("") }
    fun openOver(route: Route) {
        // Beside the list there is room for one: what stood there goes.
        if (nav.twoPane) nav.stack().let { s -> s.getOrNull(s.indexOfFirst { it.id == entry.id } + 1) }?.let { if (it.route == route) return else nav.close(it) }
        nav.open(route)
    }

    // Read here, so the search answers in the language of the screen.
    val language = I18n.language
    val hits = remember(schema, query, language) { if (query.isBlank()) null else find(schema, query) { t(it) } }
    LazyColumn(Modifier.fillMaxSize().testTag("settings"), contentPadding = LocalSpace.current) {
        item(key = "head") {
            PageHeader(t("Settings"))
            SearchField(query, { query = it }, t("Search settings"), Modifier.padding(horizontal = EDGE, vertical = 4.dp).testTag("settings.search"))
        }
        when {
            schema.isEmpty() || values == null -> item(key = "wait") { NotReady() }
            hits == null -> blocks(schema).forEachIndexed { i, block ->
                val name = block.first().block
                item(key = "block$i") {
                    if (name != null) GroupTitle(t(name))
                    Card(Modifier.padding(horizontal = EDGE).padding(top = if (name == null) 16.dp else 0.dp)) {
                        block.forEachIndexed { n, s ->
                            if (n > 0) Divider(70.dp)
                            SectionRow(s, values, chosen(nav, schema) == s.id) { openOver(s.onlyScreen()?.let { Route(it) } ?: Route(SECTION, "id" to s.id)) }
                        }
                    }
                }
            }
            hits.isEmpty() -> item(key = "none") { EmptyState("search", t("Nothing found"), detail = t("Try another word. The search looks at names and explanations.")) }
            else -> {
                item(key = "found") { Spacer(Modifier.height(8.dp)) }
                items(hits, key = { it.section.id + "/" + it.row?.path + "/" + it.row?.title }, contentType = { "hit" }) { hit ->
                    val s = hit.section
                    val row = hit.row
                    ListRow(
                        t(row?.title ?: s.title), detail = if (row == null) t(s.hint) else t(s.title), leading = { Tile(s.icon, tileColour(s.id)) },
                        trailing = { Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3) },
                    ) {
                        val screen = s.onlyScreen()
                        if (screen != null) openOver(Route(screen)) else openOver(Route(SECTION, "id" to s.id, "at" to row?.path?.ifEmpty { row.title }))
                    }
                }
            }
        }
        item(key = "end") { Spacer(Modifier.height(16.dp)) }
    }
}

/** The space between the edge of the window and a card. */
internal val EDGE = 20.dp

/** The name over a card. */
@Composable
internal fun GroupTitle(text: String, modifier: Modifier = Modifier, action: @Composable (() -> Unit)? = null) = Row(
    modifier.fillMaxWidth().padding(start = EDGE + 4.dp, end = EDGE, top = 24.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically,
) {
    Text(text, Modifier.weight(1f).semantics { heading() }, style = Prism.type.buttonSmall, color = Prism.colors.text2)
    action?.invoke()
}

/** The picture of a row on its own tinted square, so the eye finds the row by its colour. */
@Composable
internal fun Tile(icon: String, colour: Color) = Box(
    Modifier.size(40.dp).background(colour.copy(alpha = if (Prism.colors.dark) 0.16f else 0.12f), Radii.control), Alignment.Center,
) { Icon(icon, null, size = 21.dp, tint = colour) }

/** Colours of the spectrum by what the section is about; grey for what is only about the app. */
@Composable
internal fun tileColour(section: String): Color {
    val c = Prism.colors
    return when (section) {
        "appearance" -> c.accent
        "sounds", "prismTube" -> c.spectrum[7]
        "downloads", "statistics" -> c.spectrum[2]
        "video" -> c.spectrum[0]
        "torrents", "send" -> c.spectrum[4]
        "speed", "storage" -> c.spectrum[6]
        "mobile", "backup" -> c.spectrum[5]
        "connection" -> c.spectrum[3]
        "prismBrowser" -> c.spectrum[1]
        else -> c.text2
    }
}

@Composable
private fun SectionRow(s: Section, values: Values, on: Boolean, onClick: () -> Unit) {
    val now = mainValue(s, values)
    // Beside large letters there is no room for the value: it stands under the title instead of the grey line.
    val large = LocalDensity.current.fontScale > 1.3f
    ListRow(
        t(s.title), Modifier.testTag("settings.${s.id}"), detail = now?.takeIf { large } ?: t(s.hint), detailLines = if (large) 2 else 1, leading = { Tile(s.icon, tileColour(s.id)) }, selected = on,
        trailing = {
            if (now != null && !large) Text(now, Modifier.widthIn(max = 130.dp), style = Prism.type.small, color = Prism.colors.text2, maxLines = 1, align = TextAlign.End)
            Icon("chevron-right", null, size = 18.dp, tint = Prism.colors.text3)
        },
        onClick = onClick,
    )
}

/** What a section with one main value is set to, so nobody has to open it to see. */
@Composable
private fun mainValue(s: Section, values: Values): String? {
    fun choice(path: String): String? {
        val kind = s.groups.firstNotNullOfOrNull { g -> g.rows.firstOrNull { it.path == path } }?.kind
        val all = (kind as? RowKind.Segments)?.choices ?: (kind as? RowKind.Choices)?.choices
        return all?.firstOrNull { values.isAt(path, it.value) }?.let { nameOf(it) }
    }
    return when (s.id) {
        "appearance" -> choice("appearance.theme")
        "general" -> choice("general.language").takeIf { values.text("general.language").isNotEmpty() }
        "speed" -> if (values.flag("downloads.speedLimiterEnabled")) rateName(values.number("downloads.speedLimit").toLong()) else t("No limit")
        "mobile" -> if (values.text("mobile.network.policy") == "ask") t("Ask") else choice("mobile.network.policy")
        else -> null
    }
}

/** The section open beside the list; the first one while nothing was chosen. */
@Composable
private fun chosen(nav: Nav, schema: List<Section>): String? {
    if (!nav.twoPane) return null
    val entry = LocalEntry.current
    val stack = nav.stack()
    val next = stack.getOrNull(stack.indexOfFirst { it.id == entry.id } + 1)?.route ?: return schema.firstOrNull()?.id
    return next["id"] ?: schema.firstOrNull { it.onlyScreen() == next.name }?.id
}

private fun blocks(schema: List<Section>): List<List<Section>> {
    val out = ArrayList<ArrayList<Section>>()
    for (s in schema) if (s.startsBlock || out.isEmpty()) out += arrayListOf(s) else out.last() += s
    return out
}

/** The core still starts, or it couldn't. */
@Composable
internal fun NotReady() {
    val app = LocalApp.current
    val phase by app.store.phase.collectAsStateWithLifecycle()
    val failed = phase as? Phase.Failed
    if (failed == null) SkeletonRows(6) else ErrorState(failed.problem, onFix = rememberFix { app.core.start() })
}

/** One section as a screen. */
@Composable
internal fun SectionScreen(id: String, at: String?) {
    val section = rememberSettings().schema.firstOrNull { it.id == id }
    Page(section?.let { t(it.title) } ?: t("Settings"), Modifier.testTag("settings.page")) { if (section == null) NotReady() else SectionBody(section, at) }
}

/** What stands beside the list before a section is chosen: the first one. */
@Composable
internal fun FirstSection() {
    val nav = LocalNav.current
    val section = rememberSettings().schema.firstOrNull() ?: return
    CompositionLocalProvider(LocalEntry provides nav.stack().last()) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(top = 12.dp, bottom = 16.dp)) {
            Text(t(section.title), Modifier.padding(horizontal = EDGE).semantics { heading() }, style = Prism.type.h1)
            SectionBody(section, null)
        }
    }
}

@Composable
private fun ColumnScope.SectionBody(section: Section, at: String?) {
    val values = rememberValues()
    if (values == null) {
        NotReady()
        return
    }
    val aim = remember(at) { at?.let { visibleRow(section, values, it) } }
    val actions = rememberActions()
    if (section.id == "sounds") Refused()
    section.groups.forEachIndexed { i, g ->
        GroupCard(section, i, g, values, aim, actions)
        if (section.id == "about" && i == 0) ReportRow(Modifier.padding(horizontal = EDGE).padding(top = 16.dp))
    }
}

@Composable
private fun GroupCard(section: Section, index: Int, group: Group, values: Values, aim: String?, actions: SettingsActions) {
    // A group only for the advanced isn't hidden behind one more tap.
    val allMore = group.rows.all { it.advanced }
    var open by rememberSaveable(section.id, index) { mutableStateOf(allMore || group.rows.any { it.advanced && it.isAt(aim) }) }
    // A title that only repeats its one row says nothing.
    val title = group.title?.takeIf { it != group.rows.singleOrNull()?.title }
    if (title != null) GroupTitle(t(title))
    Card(Modifier.padding(horizontal = EDGE).padding(top = if (title == null) 16.dp else 0.dp)) {
        val first = group.rows.firstOrNull { !it.advanced && values.shows(it) }
        for (row in group.rows) if (!row.advanced) Shown(values.shows(row)) {
            if (row !== first) Divider()
            SettingRow(row, values, row.isAt(aim), actions)
        }
        val more = group.rows.filter { it.advanced }
        if (more.isEmpty()) return@Card
        if (!allMore) {
            Divider()
            More(open) { open = !open }
        }
        Shown(open) {
            Column {
                val start = if (allMore) more.firstOrNull(values::shows) else null
                for (row in more) Shown(values.shows(row)) {
                    if (row !== start) Divider()
                    SettingRow(row, values, row.isAt(aim), actions)
                }
            }
        }
    }
}

/** Rows without a value are found by their title. */
private fun app.prism.mobile.core.ffi.Row.isAt(aim: String?) = aim != null && (path.ifEmpty { title }) == aim

@Composable
private fun More(open: Boolean, onClick: () -> Unit) {
    val turn by animateFloatAsState(if (open) 180f else 0f, Prism.motion.move(), label = "more")
    val state = if (open) t("Expanded") else t("Collapsed")
    ListRow(
        t("More settings"), Modifier.testTag(if (open) "settings.less" else "settings.more").semantics { stateDescription = state },
        trailing = { Icon("chevron-down", null, Modifier.rotate(turn), size = 18.dp, tint = Prism.colors.text3) }, onClick = onClick,
    )
}

/** Comes and goes with its height, so what is below moves with it. */
@Composable
internal fun Shown(on: Boolean, content: @Composable () -> Unit) {
    val m = Prism.motion
    AnimatedVisibility(on, enter = fadeIn(m.fade()) + expandVertically(m.move()), exit = fadeOut(m.fade()) + shrinkVertically(m.move())) {
        Column(verticalArrangement = Arrangement.Top) { content() }
    }
}

/** The system doesn't let Prism send notifications: the switches below then change nothing. */
@Composable
internal fun noticesRefused(): Boolean {
    val context = LocalContext.current
    val manager = remember(context) { NotificationManagerCompat.from(context) }
    var refused by remember { mutableStateOf(!manager.areNotificationsEnabled()) }
    LifecycleResumeEffect(manager) {
        refused = !manager.areNotificationsEnabled()
        onPauseOrDispose { }
    }
    return refused
}

@Composable
private fun Refused() {
    val context = LocalContext.current
    val refused = noticesRefused()
    Shown(refused) {
        Card(Modifier.padding(horizontal = EDGE).padding(top = 16.dp), padding = 16.dp) {
            Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                Tile("bell", Prism.colors.warning)
                Column(Modifier.weight(1f)) {
                    Text(t("Notifications from Prism are off in the system's settings."), style = Prism.type.bodyMedium)
                    PrismButton(t("Allow notifications"), {
                        runCatching { context.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)) }
                    }, Modifier.padding(top = 12.dp), ButtonKind.Secondary, small = true)
                }
            }
        }
    }
}
