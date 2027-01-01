package app.prism.mobile

import app.prism.mobile.components.Messages
import app.prism.mobile.core.Later
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class LaterTest {
    private val done = ArrayList<String>()

    @Test fun happensOnlyAfterTheOfferIsOver() = runTest {
        val messages = Messages()
        val later = Later(backgroundScope, messages) { 8000L }
        later.run("a", "gone") { done += "a" }
        advanceTimeBy(8000)
        assertEquals(emptyList<String>(), done)
        assertEquals("a", later.pending)
        advanceTimeBy(1000)
        assertEquals(listOf("a"), done)
        assertNull(later.pending)
        assertNull("the offer went with it", messages.current)
    }

    @Test fun undoMeansNothingHappened() = runTest {
        val messages = Messages()
        val later = Later(backgroundScope, messages) { 8000L }
        later.run("a", "gone", back = { done += "back" }) { done += "a" }
        messages.current!!.onAction!!()
        advanceTimeBy(20_000)
        assertEquals(listOf("back"), done)
        assertNull(later.pending)
    }

    @Test fun theNextOneAndLeavingEndTheOffer() = runTest {
        val later = Later(backgroundScope, Messages()) { 8000L }
        later.run("a", "gone") { done += "a" }
        later.run("b", "gone") { done += "b" }
        runCurrent()
        assertEquals(listOf("a"), done)
        assertEquals("b", later.pending)
        later.left()
        runCurrent()
        assertEquals(listOf("a", "b"), done)
        assertNull(later.pending)
    }

    /** The same link again, a moment after its download was deleted: that one has to be gone first. */
    @Test fun newOnesWaitForWhatIsBeingDeleted() = runTest {
        val later = Later(backgroundScope, Messages()) { 8000L }
        later.run("downloads", "gone") {
            delay(300)
            done += "a"
        }
        later.now("something else")
        assertEquals(emptyList<String>(), done)
        later.now("downloads")
        assertEquals(listOf("a"), done)
        later.now("downloads")
    }
}
