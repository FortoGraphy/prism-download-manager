package app.prism.mobile

import app.prism.mobile.core.ffi.AfterQueue
import app.prism.mobile.core.ffi.Schedule
import app.prism.mobile.service.startsAt
import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class QueueClockTest {
    // A Friday.
    private val friday = ZonedDateTime.of(2026, 12, 25, 2, 5, 0, 0, ZoneId.of("Europe/Prague"))
    private val daily = Schedule(true, "02:05", null, ByteArray(0), null, false, AfterQueue.NOTHING)

    @Test fun onlyTheQueueOfThisMomentStarts() {
        assertTrue(daily.startsAt(friday))
        assertTrue(daily.copy(startTime = "02:05:00").startsAt(friday))
        assertFalse(daily.startsAt(friday.plusMinutes(1)))
        assertFalse(daily.copy(enabled = false).startsAt(friday))
        assertFalse(daily.copy(startTime = null).startsAt(friday))
    }

    @Test fun daysAndDatesCount() {
        assertTrue(daily.copy(days = byteArrayOf(1, 5)).startsAt(friday))
        assertFalse(daily.copy(days = byteArrayOf(6, 7)).startsAt(friday))
        assertTrue(daily.copy(onceDate = "2026-12-25").startsAt(friday))
        assertFalse(daily.copy(onceDate = "2026-12-24").startsAt(friday))
    }
}
