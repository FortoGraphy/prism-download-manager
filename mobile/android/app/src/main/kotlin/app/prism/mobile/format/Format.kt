package app.prism.mobile.format

import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

// Sizes, speeds, times and dates, the same as on the PC (`app/src/lib/format.ts`), with the
// decimal mark of the app's language.

private val UNITS = arrayOf("B", "KB", "MB", "GB", "TB")

private fun decimal(v: Double, digits: Int): String = String.format(I18n.locale, "%.${digits}f", v)

/** On one line: "12 min 14 s" must not leave its "s" alone on the next one. */
private fun String.whole() = replace(' ', '\u00A0')

/** "12.4 MB"; "—" when it isn't known. */
fun formatBytes(n: Long?, digits: Int = 1): String {
    if (n == null || n < 0) return "—"
    if (n < 1024) return "$n\u00A0B"
    var v = n.toDouble()
    var i = 0
    while (v >= 1024 && i < UNITS.size - 1) {
        v /= 1024
        i++
    }
    // 1023.96 KB would read "1024 KB".
    if (i < UNITS.size - 1 && v >= 1023.5) {
        v /= 1024
        i++
    }
    return "${decimal(v, if (v >= 99.95) 0 else digits)}\u00A0${UNITS[i]}"
}

fun formatBytes(n: ULong?, digits: Int = 1): String = formatBytes(n?.toLong(), digits)

/** "3.2 MB/s"; "—" when nothing moves. */
fun formatSpeed(perSecond: Long?): String = if (perSecond == null || perSecond <= 0) "—" else "${formatBytes(perSecond)}/s"

fun formatSpeed(perSecond: ULong?): String = formatSpeed(perSecond?.toLong())

/** A speed as its number and unit, for the big number beside the prism. */
fun speedParts(perSecond: Long): Pair<String, String> {
    if (perSecond < 1024) return "0" to "KB/s"
    val s = formatBytes(perSecond)
    return s.substringBeforeLast('\u00A0') to s.substringAfterLast('\u00A0') + "/s"
}

/** "4 min 20 s" of a running download, in the largest two units. */
fun formatDuration(secs: Long?): String {
    if (secs == null || secs < 0) return "—"
    if (secs < 60) return t("{count} s", "count" to secs).whole()
    val m = secs / 60
    if (m < 60) return t("{minutes} min {seconds} s", "minutes" to m, "seconds" to secs % 60).whole()
    val h = m / 60
    if (h < 24) return t("{hours} h {minutes} min", "hours" to h, "minutes" to m % 60).whole()
    return t("{days} d {hours} h", "days" to h / 24, "hours" to h % 24).whole()
}

/** "4 min": one unit, for a row of the list. */
fun formatEta(secs: Long?): String = when {
    secs == null || secs < 0 -> "—"
    secs < 60 -> t("{count} s", "count" to secs)
    secs < 3600 -> t("{count} min", "count" to (secs + 30) / 60)
    secs < 48 * 3600 -> t("{count} h", "count" to (secs + 1800) / 3600)
    else -> t("{count} d", "count" to (secs + 43200) / 86400)
}.whole()

/** The length of a video: "1:02:03" or "4:05". */
fun formatClock(secs: Double?): String {
    if (secs == null || secs.isNaN() || secs < 0) return ""
    val s = Math.round(secs)
    val h = s / 3600
    val m = s % 3600 / 60
    val ss = (s % 60).toString().padStart(2, '0')
    return if (h > 0) "$h:${m.toString().padStart(2, '0')}:$ss" else "$m:$ss"
}

/** "Today 14:05", "Yesterday 9:30", "3 Dec", "3 Dec 2025". */
fun formatDate(ms: Long?, now: Long = System.currentTimeMillis()): String {
    if (ms == null || ms <= 0) return "—"
    val locale = I18n.locale
    val d = Calendar.getInstance().apply { timeInMillis = ms }
    val n = Calendar.getInstance().apply { timeInMillis = now }
    val time = DateFormat.getTimeInstance(DateFormat.SHORT, locale).format(Date(ms))
    if (d.sameDay(n)) return t("Today {time}", "time" to time)
    n.add(Calendar.DAY_OF_YEAR, -1)
    if (d.sameDay(n)) return t("Yesterday {time}", "time" to time)
    val thisYear = d[Calendar.YEAR] == Calendar.getInstance().apply { timeInMillis = now }[Calendar.YEAR]
    return dayPattern(locale, thisYear).format(Date(ms))
}

/** A date inside a line, not at its beginning: "104 MB · today 10:35". */
fun String.inside(): String = replaceFirstChar { it.lowercase(I18n.locale) }

/** "just now", "5 min ago", then the date. */
fun formatAgo(ms: Long, now: Long = System.currentTimeMillis()): String {
    val secs = (now - ms).coerceAtLeast(0) / 1000
    if (secs < 60) return t("just now")
    if (secs < 3600) return t("{count} min ago", "count" to secs / 60)
    return formatDate(ms, now)
}

private fun Calendar.sameDay(o: Calendar) = this[Calendar.YEAR] == o[Calendar.YEAR] && this[Calendar.DAY_OF_YEAR] == o[Calendar.DAY_OF_YEAR]

internal fun dayPattern(locale: Locale, thisYear: Boolean): SimpleDateFormat = when (locale.language) {
    "cs" -> SimpleDateFormat(if (thisYear) "d. M." else "d. M. yyyy", locale)
    "zh" -> SimpleDateFormat(if (thisYear) "M月d日" else "yyyy年M月d日", locale)
    else -> SimpleDateFormat(if (thisYear) "d MMM" else "d MMM yyyy", locale)
}

/** Percent of a part, 0–100; `null` when the whole isn't known. */
fun percent(done: Long, total: Long?): Double? =
    if (total == null || total <= 0) null else (done.toDouble() / total * 100).coerceIn(0.0, 100.0)

/** Rounded down, so 100 means done. */
fun formatPercent(p: Double?): String = if (p == null) "—" else percentSign(p.toInt().coerceIn(0, 100))

/** "45 %" in Czech and Spanish, "45%" elsewhere. */
fun percentSign(n: Int): String = if (I18n.language == "cs" || I18n.language == "es") "$n\u00A0%" else "$n%"

/** "5M", "800k", "2,5 MB" as bytes a second; 0 when it isn't a rate. */
fun parseRate(input: String): Long {
    val m = Regex("""^(\d+(?:[.,]\d+)?)\s*([kmg]?)(?:i?b)?(?:/s)?$""", RegexOption.IGNORE_CASE).find(input.trim()) ?: return 0
    val unit = when (m.groupValues[2].lowercase()) {
        "k" -> 1L shl 10
        "m" -> 1L shl 20
        "g" -> 1L shl 30
        else -> 1L
    }
    return Math.round(m.groupValues[1].replace(',', '.').toDouble() * unit)
}

/** The middle of a long name left out, so the end with the extension stays readable. */
fun middleTruncate(name: String, max: Int = 48): String {
    if (name.length <= max) return name
    val ext = name.substringAfterLast('.', "")
    val tail = if (ext.isNotEmpty() && ext.length < 8) ext.length + 6 else 8
    return name.take(max - tail - 1) + "…" + name.takeLast(tail)
}
