package app.prism.mobile

import app.prism.mobile.feature.settings.numberName
import app.prism.mobile.format.formatAgo
import app.prism.mobile.format.formatBytes
import app.prism.mobile.format.formatClock
import app.prism.mobile.format.formatDate
import app.prism.mobile.format.formatDuration
import app.prism.mobile.format.formatEta
import app.prism.mobile.format.formatPercent
import app.prism.mobile.format.formatSpeed
import app.prism.mobile.format.middleTruncate
import app.prism.mobile.format.parseRate
import app.prism.mobile.format.shown
import app.prism.mobile.format.speedParts
import app.prism.mobile.i18n.I18n
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import java.util.Calendar

class FormatTest {
    private val cs = TestTexts.load("cs")
    private val en = TestTexts.load("en")

    @Before fun english() = I18n.use(en)

    @Test fun sizes() {
        assertEquals("—", formatBytes(null as Long?))
        assertEquals("0\u00A0B", formatBytes(0L))
        assertEquals("1023\u00A0B", formatBytes(1023L))
        assertEquals("1.0\u00A0KB", formatBytes(1024L))
        assertEquals("12.4\u00A0MB", formatBytes(13_002_342L))
        assertEquals("120\u00A0MB", formatBytes(125_829_120L))
        // Never "1024 KB".
        assertEquals("1.0\u00A0MB", formatBytes(1024L * 1024 - 10))
        assertEquals("3.4\u00A0GB", formatBytes((3.4 * (1L shl 30)).toLong()))
        I18n.use(cs, en)
        assertEquals("12,4\u00A0MB", formatBytes(13_002_342L))
    }

    /** On a tablet "12 min 14 s" left its "s" alone on a line of its own. */
    @Test fun numbersNeverPartFromTheirUnits() {
        I18n.use(cs, en)
        for (text in listOf(formatDuration(734), formatDuration(7500), formatDuration(90_000), formatEta(240), formatBytes(13_002_342L), formatSpeed(1_572_864L), formatPercent(45.0))) assertEquals(text, -1, text.indexOf(' '))
        assertEquals("1,5" to "MB/s", speedParts(1_572_864L))
    }

    /** The languages of the beta: each with its own mark, sign and order of a date. */
    @Test fun otherLanguages() {
        val now = Calendar.getInstance().apply { set(2026, Calendar.DECEMBER, 27, 12, 0, 0) }.timeInMillis
        val day = Calendar.getInstance().apply { set(2026, Calendar.DECEMBER, 3, 12, 0, 0) }.timeInMillis
        val old = Calendar.getInstance().apply { set(2025, Calendar.DECEMBER, 3, 12, 0, 0) }.timeInMillis
        I18n.use(TestTexts.load("es"), en)
        assertEquals("12,4\u00A0MB", formatBytes(13_002_342L))
        assertEquals("45\u00A0%", formatPercent(45.0))
        assertEquals("3 dic", formatDate(day, now).removeSuffix("."))
        I18n.use(TestTexts.load("id"), en)
        assertEquals("12,4\u00A0MB", formatBytes(13_002_342L))
        assertEquals("45%", formatPercent(45.0))
        assertEquals("3 Des", formatDate(day, now))
        I18n.use(TestTexts.load("zh"), en)
        assertEquals("12.4\u00A0MB", formatBytes(13_002_342L))
        assertEquals("45%", formatPercent(45.0))
        assertEquals("15%", numberName(15, "%"))
        assertEquals("12月3日", formatDate(day, now))
        assertEquals("2025年12月3日", formatDate(old, now))
    }

    @Test fun speeds() {
        assertEquals("—", formatSpeed(0L))
        assertEquals("1.5\u00A0MB/s", formatSpeed(1_572_864L))
        assertEquals("0" to "KB/s", speedParts(12))
        assertEquals("25.3" to "MB/s", speedParts((25.3 * (1 shl 20)).toLong()))
    }

    @Test fun times() {
        assertEquals("45\u00A0s", formatDuration(45))
        assertEquals("4\u00A0min\u00A020\u00A0s", formatDuration(260))
        assertEquals("2\u00A0h\u00A05\u00A0min", formatDuration(7500))
        assertEquals("1\u00A0d\u00A01\u00A0h", formatDuration(90_000))
        assertEquals("—", formatDuration(null))
        assertEquals("4\u00A0min", formatEta(240))
        assertEquals("59\u00A0s", formatEta(59))
        assertEquals("2\u00A0h", formatEta(7200))
        assertEquals("4:05", formatClock(245.0))
        assertEquals("1:02:03", formatClock(3723.2))
        assertEquals("", formatClock(null))
    }

    @Test fun dates() {
        I18n.use(cs, en)
        val now = Calendar.getInstance().apply { set(2026, Calendar.DECEMBER, 24, 14, 5, 0) }
        fun at(day: Int, month: Int = Calendar.DECEMBER, year: Int = 2026) = Calendar.getInstance().apply { set(year, month, day, 9, 30, 0) }.timeInMillis
        assertEquals("Dnes 9:30", formatDate(at(24), now.timeInMillis))
        assertEquals("Včera 9:30", formatDate(at(23), now.timeInMillis))
        assertEquals("3. 12.", formatDate(at(3), now.timeInMillis))
        assertEquals("3. 12. 2025", formatDate(at(3, year = 2025), now.timeInMillis))
        assertEquals("právě teď", formatAgo(now.timeInMillis - 5000, now.timeInMillis))
        assertEquals("před 7 min", formatAgo(now.timeInMillis - 7 * 60_000, now.timeInMillis))
    }

    @Test fun percents() {
        assertEquals("99%", formatPercent(99.96))
        I18n.use(cs, en)
        assertEquals("45\u00A0%", formatPercent(45.4))
        assertEquals("—", formatPercent(null))
    }

    @Test fun rates() {
        assertEquals(5L shl 20, parseRate("5M"))
        assertEquals(800L shl 10, parseRate("800k"))
        assertEquals(2_621_440L, parseRate("2,5 MB"))
        assertEquals(1L shl 20, parseRate("1 MiB/s"))
        assertEquals(0L, parseRate("fast"))
    }

    @Test fun namesCannotLie() {
        // Written as "report<right to left>fdp.exe", it would read "reportexe.pdf".
        assertEquals("reportfdp.exe", shown("report\u202Efdp.exe"))
        assertEquals("a b.zip", shown(" a\n\t\u0000b.zip\u2069"))
        assertEquals("\u017elu\u0165 \u05e9.mp4", shown("\u017elu\u0165 \u05e9.mp4"))
    }

    @Test fun longNames() {
        val name = "a".repeat(60) + ".part01.rar"
        assertEquals(48, middleTruncate(name).length)
        assertEquals("01.rar", middleTruncate(name).takeLast(6))
        assertEquals("short.zip", middleTruncate("short.zip"))
    }
}
