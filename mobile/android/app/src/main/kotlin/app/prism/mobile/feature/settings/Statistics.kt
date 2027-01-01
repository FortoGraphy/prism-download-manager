package app.prism.mobile.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.prism.mobile.LocalApp
import app.prism.mobile.components.Card
import app.prism.mobile.components.Divider
import app.prism.mobile.components.EmptyState
import app.prism.mobile.components.ErrorLine
import app.prism.mobile.components.ErrorState
import app.prism.mobile.components.ListRow
import app.prism.mobile.components.Page
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.Skeleton
import app.prism.mobile.components.Text
import app.prism.mobile.components.TextField
import app.prism.mobile.components.rememberDoing
import app.prism.mobile.core.Problem
import app.prism.mobile.core.ffi.Event
import app.prism.mobile.core.ffi.Statistics
import app.prism.mobile.core.ffi.Total
import app.prism.mobile.format.dayPattern
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.shown
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.icons.Icon
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import app.prism.mobile.theme.Radii
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

internal const val HIDDEN_SITES = "statistics.hidden"
private const val CLEARED = "statistics"

/** Files and bytes of some days. */
internal data class Sum(val files: Long, val bytes: Long)

/** The last [n] days as the core writes them ("2026-12-24"), oldest first and today last. */
internal fun lastDays(n: Int, now: LocalDate = LocalDate.now()): List<String> = List(n) { now.minusDays((n - 1L - it)).toString() }

internal fun sumDays(days: List<Total>, keys: List<String>): Sum {
    val want = keys.toSet()
    return days.filter { it.key in want }.fold(Sum(0, 0)) { s, d -> Sum(s.files + d.files.toLong(), s.bytes + d.bytes.toLong()) }
}

/** Gridlines for amounts up to [max] bytes: 0 and round steps of one unit; as on the PC. */
internal fun byteTicks(max: Long): List<Long> {
    if (max <= 0) return listOf(0)
    var unit = 1L
    while (max / unit >= 1024) unit *= 1024
    val v = max.toDouble() / unit
    val step = listOf(1, 2, 5, 10, 20, 50, 100, 200, 500).firstOrNull { v / it <= 4 } ?: 1000
    return List(kotlin.math.ceil(v / step).toInt() + 1) { it * step * unit }
}

private val SITE = Regex("[a-z0-9_-]+(\\.[a-z0-9_-]+)*")

/** Host names out of what was typed: an address gives its host, `*.` and `www.` go; `null` when it isn't one. */
internal fun siteOf(typed: String): String? = runCatching {
    val s = typed.trim().removePrefix("*.")
    val host = java.net.URI(if ("://" in s) s else "https://$s").run { host ?: rawAuthority?.substringAfterLast('@')?.substringBefore(':') } ?: s.substringBefore('/')
    java.net.IDN.toASCII(host).lowercase().removePrefix("www.").removeSuffix(".").takeIf { SITE.matches(it) }
}.getOrNull()

/** How much Prism downloaded, when, from where and of what kind. */
@Composable
internal fun StatisticsScreen() {
    val app = LocalApp.current
    val nav = LocalNav.current
    val scope = rememberCoroutineScope()
    var stats by remember { mutableStateOf<Statistics?>(null) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    val categories by app.store.categories.collectAsStateWithLifecycle()
    val hidden = rememberValues()?.texts("hiddenStatisticsSites").orEmpty()
    suspend fun load() = try {
        stats = withTimeout(15_000) { app.core.call { it.statistics() } }
        problem = null
    } catch (e: Exception) {
        problem = Problem.of(e)
    }
    LaunchedEffect(hidden) { load() }
    // A download that finishes while this is open counts at once.
    LaunchedEffect(Unit) { app.store.events.collect { if (it is Event.Completed) load() } }
    // Cleared, with Undo still on the screen: it shows what it will be.
    val s = stats?.let { all -> if (app.later.pending != CLEARED) all else all.copy(total = all.total.copy(files = 0uL, bytes = 0uL), days = emptyList(), hosts = emptyList(), categories = emptyList()) }
    Page(t("Statistics"), Modifier.testTag("statistics")) {
        val failed = problem
        if (s == null && failed != null) {
            ErrorState(failed.plainAgain(), onFix = { scope.launch { load() } })
            return@Page
        }
        Text(t("How much Prism downloaded, when, and from where. Counted on this device only."), Modifier.padding(horizontal = 20.dp, vertical = 4.dp), style = Prism.type.small, color = Prism.colors.text3)
        val days = s?.days.orEmpty()
        val sums = remember(s) { listOf(sumDays(days, lastDays(1)), sumDays(days, lastDays(7)), sumDays(days, lastDays(30)), s?.total?.let { Sum(it.files.toLong(), it.bytes.toLong()) } ?: Sum(0, 0)) }
        Tiles(listOf(t("Today"), t("Last 7 days"), t("Last 30 days"), t("All time")), if (s == null) null else sums)
        val empty = s != null && s.total.files == 0uL
        GroupTitle(t("Last 30 days"))
        Card(Modifier.padding(horizontal = EDGE)) {
            if (s == null) Skeleton(Modifier.padding(16.dp).fillMaxWidth().height(170.dp))
            else if (empty) EmptyState("stats", t("Nothing finished yet"), detail = if (hidden.isEmpty()) t("Downloads count here once they finish.") else t("No downloads to show."))
            else DaysChart(days)
        }
        if (s != null && !empty) {
            GroupTitle(t("Top sites"))
            Card(Modifier.padding(horizontal = EDGE)) {
                Ranking(s.hosts.map { Ranked(shown(it.key).ifEmpty { t("Other") }, if (it.key == "BitTorrent") "torrent" else "globe", null, it) })
            }
            GroupTitle(t("By category"))
            Card(Modifier.padding(horizontal = EDGE)) {
                Ranking(s.categories.map { total ->
                    val c = categories.firstOrNull { it.id == total.key }
                    Ranked(c?.let { displayName(it.name) } ?: t("Other"), c?.let(::categoryIcon) ?: "other", categoryTint(c), total)
                })
            }
        }
        Card(Modifier.padding(horizontal = EDGE, vertical = 16.dp)) {
            ValueRow(Modifier.testTag("statistics.hidden"), t("Hidden sites"), t("These sites aren't counted here, nor are their subdomains."), if (hidden.isEmpty()) null else listOfFew(hidden), below = true, empty = t("None")) { nav.open(HIDDEN_SITES) }
            Divider()
            val since = days.minByOrNull { it.key }?.key
            ListRow(
                t("Clear statistics"), Modifier.testTag("statistics.clear"), titleLines = 3, danger = true, enabled = s != null && (!empty || hidden.isNotEmpty()),
                detail = if (since == null) t("Downloads removed from the list stay counted.") else t("Since {date}. Downloads removed from the list stay counted.", "date" to fullDate(since)), detailLines = 4,
            ) {
                app.later.run(CLEARED, t("The statistics start again from zero")) {
                    app.core.told { it.clearStatistics() }
                    load()
                }
            }
        }
    }
}

internal fun fullDate(key: String): String = runCatching { LocalDate.parse(key).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.LONG).withLocale(I18n.locale)) }.getOrDefault(key)
private fun shortDate(key: String): String = LocalDate.parse(key).format(DateTimeFormatter.ofPattern(dayPattern(I18n.locale, thisYear = true).toPattern(), I18n.locale))

@Composable
private fun Tiles(names: List<String>, sums: List<Sum>?) {
    val c = Prism.colors
    BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = EDGE, vertical = 8.dp)) {
        val each = maxWidth / LocalDensity.current.fontScale
        val columns = if (each >= 560.dp) 4 else if (each >= 270.dp) 2 else 1
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (row in names.indices.chunked(columns)) Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
                for (i in row) Card(Modifier.weight(1f)) {
                    Column(Modifier.padding(14.dp).semantics(mergeDescendants = true) {}, Arrangement.spacedBy(2.dp)) {
                        Text(names[i], style = Prism.type.small, color = c.text3)
                        Text(sums?.get(i)?.let { formatBytes(it.bytes) } ?: "—", style = Prism.type.h2, maxLines = 1)
                        Text(sums?.get(i)?.let { t("{count} files", "count" to it.files) }.orEmpty(), style = Prism.type.small, color = c.text3)
                    }
                }
            }
        }
    }
}

/** Bytes a day over the last 30 days; the day under the finger is written above. */
@Composable
private fun DaysChart(days: List<Total>) {
    val c = Prism.colors
    val keys = lastDays(30)
    val values = remember(days, keys) {
        val by = days.associateBy { it.key }
        keys.map { by[it] ?: Total(it, 0uL, 0uL) }
    }
    val ticks = remember(values) { byteTicks(values.maxOf { it.bytes }.toLong()) }
    val top = ticks.last().coerceAtLeast(1)
    var at by remember { mutableIntStateOf(-1) }
    val sum = sumDays(days, keys)
    val say = t("Last 30 days") + ": " + formatBytes(sum.bytes) + ", " + t("{count} files", "count" to sum.files)
    val measure = rememberTextMeasurer()
    val label = Prism.type.caption.copy(color = c.text3)
    Column(Modifier.padding(16.dp).semantics(mergeDescendants = true) { contentDescription = say }) {
        val day = values.getOrNull(at)
        Text(
            if (day == null) formatBytes(sum.bytes) + " · " + t("{count} files", "count" to sum.files) else shortDate(day.key) + " · " + formatBytes(day.bytes) + " · " + t("{count} files", "count" to day.files.toLong()),
            Modifier.padding(bottom = 10.dp), style = Prism.type.smallStrong, color = if (day == null) c.text2 else c.accent,
        )
        val names = ticks.map { if (it == 0L) "0" else formatBytes(it, 0) }
        val widths = remember(names, label) { names.maxOf { measure.measure(it, label).size.width } }
        Box(
            Modifier.fillMaxWidth().height(150.dp).pointerInput(values) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    fun pick(x: Float) {
                        val left = widths + 8.dp.toPx()
                        at = ((x - left) / ((size.width - left) / values.size)).toInt().coerceIn(values.indices)
                    }
                    pick(down.position.x)
                    while (true) {
                        val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) break
                        // Sideways it reads the days; up and down the page goes on scrolling.
                        if (change.isConsumed) break
                        pick(change.position.x)
                    }
                }
            }.drawBehind {
                val left = widths + 8.dp.toPx()
                ticks.forEachIndexed { i, tick ->
                    val y = size.height * (1 - tick.toFloat() / top)
                    drawLine(c.divider, Offset(left, y), Offset(size.width, y), 1.dp.toPx())
                    val text = measure.measure(names[i], label)
                    drawText(text, topLeft = Offset(widths - text.size.width.toFloat(), (y - text.size.height / 2).coerceIn(0f, (size.height - text.size.height).coerceAtLeast(0f))))
                }
                val step = (size.width - left) / values.size
                val wide = (step * 0.62f).coerceAtMost(14.dp.toPx())
                values.forEachIndexed { i, d ->
                    if (d.bytes == 0uL) return@forEachIndexed
                    val h = (size.height * d.bytes.toLong() / top).coerceAtLeast(3.dp.toPx())
                    drawRoundRect(if (at < 0 || at == i) c.accent else c.accent.copy(alpha = 0.35f), Offset(left + step * i + (step - wide) / 2, size.height - h), Size(wide, h), CornerRadius(3.dp.toPx()))
                }
            },
        )
        val start = with(LocalDensity.current) { widths.toDp() + 8.dp }
        Row(Modifier.fillMaxWidth().padding(start = start, top = 6.dp), Arrangement.SpaceBetween) {
            for (text in listOf(shortDate(keys[0]), shortDate(keys[15]), t("Today"))) Text(text, style = Prism.type.caption, color = c.text3)
        }
    }
}

private class Ranked(val name: String, val icon: String, val tint: String?, val total: Total)

/** Sites or categories, most first, each with a bar as long as its share of the first. */
@Composable
private fun Ranking(rows: List<Ranked>) {
    val c = Prism.colors
    val most = rows.maxOfOrNull { it.total.bytes.toLong() }?.coerceAtLeast(1) ?: 1
    Column(Modifier.padding(vertical = 6.dp)) {
        for (r in rows) Column(Modifier.padding(horizontal = 16.dp, vertical = 9.dp).semantics(mergeDescendants = true) {}) {
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                val ink = r.tint?.let(c::tint) ?: c.text2
                Icon(r.icon, null, size = 18.dp, tint = ink)
                Text(r.name, Modifier.weight(1f), style = Prism.type.bodyMedium, maxLines = 1)
                Text(formatBytes(r.total.bytes), style = Prism.type.smallStrong)
                Text(t("{count} files", "count" to r.total.files.toLong()), style = Prism.type.small, color = c.text3)
            }
            Box(Modifier.fillMaxWidth().padding(top = 7.dp).height(5.dp).clip(Radii.pill).background(c.sunken)) {
                val share = (r.total.bytes.toLong().toFloat() / most).coerceAtLeast(0.01f)
                Box(Modifier.fillMaxWidth(share).height(5.dp).background(r.tint?.let(c::tint) ?: c.accent, RoundedCornerShape(3.dp)))
            }
        }
    }
}

/** Sites left out of the statistics. */
@Composable
internal fun HiddenSitesSheet() {
    val state = SettingsState.of(LocalApp.current)
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val doing = rememberDoing()
    val now = rememberValues()?.texts(PATH).orEmpty()
    var draft by rememberSaveable { mutableStateOf("") }
    var refused by remember { mutableStateOf<String?>(null) }
    fun add() {
        val sites = draft.split(Regex("[,;\\s]+")).filter { it.isNotEmpty() }.map { siteOf(it) }
        if (sites.isEmpty()) return
        if (null in sites) {
            refused = t("Check the domain names and try again.")
            return
        }
        doing.run {
            state.write(PATH, (now + sites.filterNotNull()).distinct())
            draft = ""
        }
    }
    SheetBody(t("Hidden sites"), { nav.close(entry) }, footer = {
        doing.problem?.let { ErrorLine(it.plainAgain()) { add() } }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextField(draft, { draft = it; refused = null }, Modifier.weight(1f).testTag("edit.field"), hint = "example.com", error = refused, keyboard = androidx.compose.ui.text.input.KeyboardType.Uri, onAction = { add() })
            PrismButton(t("Add"), { add() }, Modifier.testTag("edit.add"), enabled = draft.isNotBlank(), busy = doing.busy)
        }
    }) {
        Hint(t("These sites aren't counted here, nor are their subdomains."))
        if (now.isEmpty()) Text(t("Nothing yet"), Modifier.padding(horizontal = 20.dp, vertical = 16.dp), color = Prism.colors.text3)
        Tags(now) { i -> state.set(PATH, now.filterIndexed { n, _ -> n != i }) }
    }
}

private const val PATH = "hiddenStatisticsSites"
