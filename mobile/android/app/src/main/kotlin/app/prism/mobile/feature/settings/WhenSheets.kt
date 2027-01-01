package app.prism.mobile.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.TimeInput
import androidx.compose.material3.TimePicker
import androidx.compose.material3.TimePickerDefaults
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import app.prism.mobile.LocalApp
import app.prism.mobile.components.IconButton
import app.prism.mobile.components.PrismButton
import app.prism.mobile.components.SheetBody
import app.prism.mobile.components.SkeletonRows
import app.prism.mobile.components.Text
import app.prism.mobile.components.press
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.nav.LocalEntry
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.theme.Prism
import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.format.TextStyle
import java.util.Locale

internal const val TIME = "queue.time"
internal const val DATE = "queue.date"

/** When a queue starts or stops. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun TimeSheet(id: String, stop: Boolean) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val edits = QueueEdits.of(LocalApp.current)
    val q = rememberQueue(id)
    val title = if (stop) t("Stop at") else t("Start at")
    if (q == null) {
        SheetBody(title, { nav.close(entry) }) { SkeletonRows(3) }
        return
    }
    val now = (if (stop) q.schedule.stopTime else q.schedule.startTime) ?: "01:00"
    val state = rememberTimePickerState(now.substringBefore(':').toInt(), now.substringAfter(':').toInt(), hours24())
    fun save() {
        val at = "%02d:%02d".format(Locale.ROOT, state.hour, state.minute)
        edits.change(id) { it.copy(schedule = if (stop) it.schedule.copy(stopTime = at) else it.schedule.copy(startTime = at).upcoming(LocalDateTime.now())) }
        nav.close(entry)
    }
    val c = Prism.colors
    val colours = TimePickerDefaults.colors(
        clockDialColor = c.sunken, clockDialSelectedContentColor = c.onAccent, clockDialUnselectedContentColor = c.text, selectorColor = c.accentSolid, containerColor = c.overlay,
        periodSelectorBorderColor = c.line2, periodSelectorSelectedContainerColor = c.accentSoft, periodSelectorUnselectedContainerColor = Color.Transparent,
        periodSelectorSelectedContentColor = c.accent, periodSelectorUnselectedContentColor = c.text2, timeSelectorSelectedContainerColor = c.accentSoft,
        timeSelectorUnselectedContainerColor = c.control, timeSelectorSelectedContentColor = c.accent, timeSelectorUnselectedContentColor = c.text,
    )
    SheetBody(title, { nav.close(entry) }, footer = { PrismButton(t("Save"), { save() }, Modifier.fillMaxWidth().testTag("time.save")) }) {
        Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 12.dp), Alignment.Center) {
            val look = LocalConfiguration.current
            // The clock needs room; without it, or with large text, the numbers are typed.
            val small = look.screenHeightDp < 620 || look.screenWidthDp < 340 || LocalDensity.current.fontScale > 1.4f
            MaterialTheme(MaterialTheme.colorScheme.copy(primary = c.accent, onSurface = c.text, onSurfaceVariant = c.text2, outline = c.line2)) {
                if (small) TimeInput(state, colors = colours) else TimePicker(state, colors = colours)
            }
        }
    }
}

/** The one day a queue runs on: a month at a time, days gone can't be picked. */
@Composable
internal fun DateSheet(id: String) {
    val nav = LocalNav.current
    val entry = LocalEntry.current
    val edits = QueueEdits.of(LocalApp.current)
    val q = rememberQueue(id)
    SheetBody(t("Date"), { nav.close(entry) }) {
        if (q == null) SkeletonRows(4) else {
            val today = LocalDate.now()
            val now = runCatching { LocalDate.parse(q.schedule.onceDate) }.getOrNull()
            MonthOf(now ?: today, now, today) { day ->
                edits.change(id) { it.copy(schedule = it.schedule.copy(onceDate = day.toString())) }
                nav.close(entry)
            }
        }
    }
}

/** "December 2026" */
private fun monthName(month: YearMonth, locale: Locale): String =
    if (locale.language == "zh") "${month.year}年${month.monthValue}月" else month.month.getDisplayName(TextStyle.FULL_STANDALONE, locale).replaceFirstChar { it.titlecase(locale) } + " " + month.year

@Composable
private fun MonthOf(start: LocalDate, chosen: LocalDate?, today: LocalDate, onPick: (LocalDate) -> Unit) {
    val c = Prism.colors
    val locale = I18n.locale
    val first = YearMonth.from(today)
    // Months from this one on: the state survives a rotation as a number.
    var ahead by rememberSaveable { mutableIntStateOf(((start.year - first.year) * 12 + start.monthValue - first.monthValue).coerceIn(0, MONTHS)) }
    val month = first.plusMonths(ahead.toLong())
    Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp)) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            IconButton("chevron-left", t("Previous month"), { ahead-- }, enabled = ahead > 0)
            Text(monthName(month, locale), Modifier.weight(1f), style = Prism.type.h3, align = TextAlign.Center)
            IconButton("chevron-right", t("Next month"), { ahead++ }, enabled = ahead < MONTHS)
        }
        Row(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
            for (d in DayOfWeek.entries) Text(d.getDisplayName(TextStyle.SHORT_STANDALONE, locale), Modifier.weight(1f), style = Prism.type.caption, color = c.text3, align = TextAlign.Center, maxLines = 1)
        }
        val gap = month.atDay(1).dayOfWeek.value - 1
        val long = DateTimeFormatter.ofLocalizedDate(FormatStyle.FULL).withLocale(locale)
        for (week in 0 until 6) Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(2.dp)) {
            for (col in 0 until 7) {
                val n = week * 7 + col - gap + 1
                if (n !in 1..month.lengthOfMonth()) {
                    Box(Modifier.weight(1f).defaultMinSize(minHeight = 46.dp))
                    continue
                }
                val day = month.atDay(n)
                val on = day == chosen
                val can = !day.isBefore(today)
                val name = day.format(long)
                Box(
                    Modifier.weight(1f).defaultMinSize(minHeight = 46.dp).press(CircleShape, can, role = Role.RadioButton) { onPick(day) }
                        .background(if (on) c.accentSolid else Color.Transparent, CircleShape).semantics { contentDescription = name; selected = on },
                    Alignment.Center,
                ) { Text("$n", style = if (day == today) Prism.type.smallStrong else Prism.type.body, color = if (on) c.onAccent else if (!can) c.disabled else if (day == today) c.accent else c.text) }
            }
        }
    }
}

private const val MONTHS = 24
