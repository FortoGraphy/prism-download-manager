package app.prism.mobile

import app.prism.mobile.core.ffi.Status
import app.prism.mobile.format.together
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The word over the running downloads: the same as in their rows. */
class HeadTest {
    @Test
    fun aVideoThatIsJoinedIsNotConnecting() {
        assertEquals(Status.PROCESSING, together(listOf(Status.PROCESSING), false))
        // The last speed can still be there for a moment.
        assertEquals(Status.PROCESSING, together(listOf(Status.PROCESSING), true))
        assertEquals(Status.PROCESSING, together(listOf(Status.CONNECTING, Status.PROCESSING), false))
    }

    @Test
    fun oneThatHasJustEndedIsDone() {
        assertEquals(Status.COMPLETED, together(listOf(Status.COMPLETED), false))
        assertEquals(Status.COMPLETED, together(listOf(Status.COMPLETED, Status.COMPLETED), true))
        assertEquals(Status.CONNECTING, together(listOf(Status.COMPLETED, Status.CONNECTING), false))
    }

    @Test
    fun theSpeedSaysTheRest() {
        assertNull(together(listOf(Status.DOWNLOADING), false))
        assertNull(together(listOf(Status.PROCESSING, Status.DOWNLOADING), true))
        assertNull(together(listOf(Status.CONNECTING), true))
        assertEquals(Status.CONNECTING, together(listOf(Status.CONNECTING), false))
    }
}
