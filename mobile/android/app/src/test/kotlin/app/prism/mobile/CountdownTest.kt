package app.prism.mobile

import app.prism.mobile.core.ffi.Progress
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.core.ffi.Text
import app.prism.mobile.core.gone
import app.prism.mobile.core.tr
import app.prism.mobile.format.at
import app.prism.mobile.format.steady
import app.prism.mobile.i18n.I18n
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Before
import org.junit.Test

class CountdownTest {
    private val cs = TestTexts.load("cs")
    private val en = TestTexts.load("en")

    @Before fun english() = I18n.use(en)

    private fun waits(next: Long?, key: String = "Trying again in {secs} s", status: Status = Status.RETRYING) =
        Progress("a", status, 0uL, null, 0uL, null, 0u, Text(key, mapOf("secs" to "20"), null), null, next)

    private fun Progress.says(now: Long) = at(now).detail!!.tr()

    @Test fun theSecondsGoDownOneByOne() {
        val p = waits(1_000_300 + 20_000)
        // The clock steps a little late now and then.
        val said = listOf(1_000_300L, 1_001_004, 1_002_000, 1_002_950, 1_019_002, 1_020_001, 1_020_299).map { p.says(it) }
        assertEquals(listOf(20, 19, 18, 18, 1, 1, 1).map { "Trying again in $it s" }, said)
        assertEquals("Connecting", p.says(1_020_300))
        assertEquals("the clock was moved on", "Retrying", p.says(1_900_000))
        assertEquals("Connecting", waits(null).says(1_000_000))
        I18n.use(cs, en)
        assertEquals("Nový pokus za 12 s", p.says(1_008_000))
        assertEquals("Připojuje se", p.says(1_020_300))
    }

    @Test fun aClockThatWasSetShowsNoNonsense() {
        assertEquals("Trying again in 20 s", waits(1_020_000).says(1_020_000 - 86_400_000))
        assertEquals("the longest a server may ask for", "Trying again in 299 s", waits(1_300_000).says(1_001_000))
    }

    /** A reason isn't a countdown, and what a reader hears doesn't change with every second. */
    @Test fun theRestStaysAsItIs() {
        val other = waits(5_000, key = "The link has expired.")
        assertSame(other, other.at(1_000))
        assertSame(other, other.steady())
        val runs = waits(null, status = Status.DOWNLOADING)
        assertSame(runs, runs.at(1_000))
        assertEquals("Retrying", waits(5_000).steady().detail!!.tr())
    }

    @Test fun aSizeOfTheCoreIsWrittenAsAnyOther() {
        val full = Text("There isn't enough space on the device: {size} more is needed.", mapOf("size" to "1.5 GB", "sizeBytes" to "1610612736"), null)
        assertEquals(full.tr(), true, full.tr().endsWith("on the device: 1.5\u00A0GB more is needed."))
        I18n.use(cs, en)
        assertEquals(true, full.tr().contains("1,5\u00A0GB"))
        assertEquals("an older one has no bytes", true, full.copy(args = mapOf("size" to "1.5 GB")).tr().contains("1.5 GB"))
    }

    /** The system's question was left open: a turn of the phone isn't that, another app is. */
    @Test fun aQuestionThatWasLeft() = runTest {
        val here = MutableStateFlow(true)
        val gone = async { here.gone(3000) }
        advanceTimeBy(60_000)
        here.value = false
        advanceTimeBy(1000)
        here.value = true
        advanceTimeBy(60_000)
        assertEquals(false, gone.isCompleted)
        here.value = false
        advanceTimeBy(2900)
        assertEquals(false, gone.isCompleted)
        advanceTimeBy(200)
        runCurrent()
        assertEquals(true, gone.isCompleted)
    }
}
