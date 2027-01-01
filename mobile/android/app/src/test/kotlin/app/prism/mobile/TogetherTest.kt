package app.prism.mobile

import app.prism.mobile.service.Together
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Notifications of finished files: a few by themselves, many as one. */
class TogetherTest {
    private var now = 100_000L
    private val joint = 5
    private fun together() = Together(clock = { now })

    @Test
    fun aFewHaveTheirOwnAndManyAreOne() {
        val t = together()
        val shade = HashMap<Int, Int>()
        var most = 0
        for (i in 101..400) {
            now += 330
            val many = t.add(i, joint, HashMap(shade))
            if (many == null) shade[i] = 1 else {
                many.cancel.forEach(shade::remove)
                shade[joint] = many.count
            }
            most = maxOf(most, shade.size)
        }
        assertEquals(mapOf(joint to 300), shade)
        assertEquals(4, most)
    }

    @Test
    fun theSystemShowsAndRemovesLater() {
        val t = together()
        // Five end at once and nothing is in the shade yet.
        for (i in 101..104) assertNull(t.add(i, joint, emptyMap()))
        assertEquals(5, t.add(105, joint, emptyMap())?.count)
        // The four are still there although they were taken away a moment ago.
        assertEquals(6, t.add(106, joint, mapOf(101 to 1, 102 to 1, 103 to 1, 104 to 1))?.count)
    }

    @Test
    fun whatWasSweptAwayIsNotCounted() {
        val t = together()
        for (i in 101..105) t.add(i, joint, emptyMap())
        now += 60_000
        assertNull(t.add(106, joint, emptyMap()))
        now += 60_000
        // One of its own is still there.
        assertNull(t.add(107, joint, mapOf(106 to 1)))
    }

    @Test
    fun theNumberGoesOnAfterTheAppWasClosed() {
        assertEquals(49, together().add(200, joint, mapOf(joint to 48))?.count)
        assertEquals(5, together().add(200, joint, mapOf(1 to 1, 2 to 1, 3 to 1, 4 to 1))?.count)
    }
}
