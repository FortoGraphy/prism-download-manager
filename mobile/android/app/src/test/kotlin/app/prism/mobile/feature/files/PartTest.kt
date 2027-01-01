package app.prism.mobile.feature.files

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The window over a video from which a GIF is made. */
class PartTest {
    private fun rule(length: Double) = PartRule(length, 60.0)

    private fun assertPart(start: Double, end: Double, p: Part) {
        assertEquals(start, p.start, 0.0001)
        assertEquals(end, p.end, 0.0001)
    }

    // ----- where it begins ----------------------------------------------------------------------

    @Test fun aShortVideoIsAllChosenAndALongOneItsBeginning() {
        assertPart(0.0, 30.4, rule(30.4).first)
        assertPart(0.0, 60.0, rule(60.0).first)
        assertPart(0.0, 10.0, rule(61.0).first)
        assertPart(0.0, 10.0, rule(3 * 3600.0).first)
        assertPart(0.0, 0.4, rule(0.4).first)
    }

    /** A minute of 25 pictures a second is often 60.04 s long. */
    @Test fun aHairOverAMinuteIsAMinute() {
        val r = rule(60.04)
        assertPart(0.0, 60.0, r.first)
        assertFalse(r.full(r.first))
        assertPart(0.0, 60.0, r.step(r.first, Edge.End, 1))
    }

    // ----- the handles --------------------------------------------------------------------------

    @Test fun handlesStandOnWholeSeconds() {
        val r = rule(600.0)
        assertPart(4.0, 10.0, r.move(r.first, Edge.Start, 4.4))
        assertPart(0.0, 13.0, r.move(r.first, Edge.End, 12.6))
    }

    @Test fun aHandleStopsASecondBeforeTheOther() {
        val r = rule(600.0)
        val p = Part(20.0, 30.0)
        assertPart(29.0, 30.0, r.move(p, Edge.Start, 200.0))
        assertPart(20.0, 21.0, r.move(p, Edge.End, 3.0))
        assertEquals(p.copy(start = 29.0), r.step(p.copy(start = 29.0), Edge.Start, 1))
    }

    @Test fun overAMinuteTheOtherHandleIsPulledAlong() {
        val r = rule(600.0)
        val p = Part(100.0, 150.0)
        assertPart(90.0, 150.0, r.move(p, Edge.Start, 90.0))
        assertPart(80.0, 140.0, r.move(p, Edge.Start, 80.0))
        assertPart(120.0, 180.0, r.move(p, Edge.End, 180.0))
        assertTrue(r.full(r.move(p, Edge.End, 180.0)))
        assertFalse(r.full(p))
        // Back again in the same move: nothing is lost, each step begins with the same part.
        assertPart(100.0, 151.0, r.move(p, Edge.End, 151.0))
    }

    @Test fun nothingGoesOutOfTheVideo() {
        val r = rule(90.5)
        assertPart(0.0, 10.0, r.move(r.first, Edge.Start, -30.0))
        assertPart(31.0, 90.5, r.move(r.first, Edge.End, 500.0))
        assertPart(0.0, 10.0, r.move(r.first, Edge.Whole, -3.0))
        assertPart(81.0, 90.5, r.move(r.first, Edge.Whole, 500.0))
    }

    // ----- the end of the video -----------------------------------------------------------------

    /** 30.4 s reads 0:30: a step back must read 0:29, and there is no second 0:30 between. */
    @Test fun stepsAtTheEndAreSeenInTheClock() {
        val r = rule(30.4)
        val back = r.step(r.first, Edge.End, -1)
        assertPart(0.0, 29.0, back)
        assertPart(0.0, 30.4, r.step(back, Edge.End, 1))
        assertEquals(30L, r.first.shown)
        val s = rule(30.6)
        assertPart(0.0, 30.0, s.step(s.first, Edge.End, -1))
        assertEquals(31L, s.first.shown)
    }

    @Test fun theWholeWindowKeepsItsLength() {
        val r = rule(90.5)
        val last = Part(82.0, 90.5)
        val back = r.step(last, Edge.Whole, -1)
        assertPart(81.0, 90.0, back)
        assertPart(82.0, 90.5, r.step(back, Edge.Whole, 1))
        assertPart(82.0, 90.5, r.step(last, Edge.Whole, 1))
        assertPart(40.0, 50.0, r.move(Part(0.0, 10.0), Edge.Whole, 40.3))
        // All of a short one has nowhere to go.
        assertPart(0.0, 30.4, rule(30.4).run { step(first, Edge.Whole, 1) })
    }

    @Test fun lessThanASecond() {
        val r = rule(0.4)
        for (e in Edge.entries) for (by in listOf(-1, 1)) assertPart(0.0, 0.4, r.step(r.first, e, by))
    }

    /** Whatever is done, the part is in the video, from a second to a minute long. */
    @Test fun alwaysAPartThatCanBeMade() {
        for (length in listOf(1.0, 1.4, 5.0, 59.9, 60.3, 61.0, 90.5, 600.0, 10800.7)) {
            val r = rule(length)
            var p = r.first
            var seed = 7L
            repeat(4000) {
                seed = (seed * 1103515245 + 12345) and 0x7fffffff
                val edge = Edge.entries[(seed / 7 % 3).toInt()]
                p = if (seed % 2 == 0L) r.step(p, edge, if (seed / 3 % 2 == 0L) 1 else -1) else r.move(p, edge, (seed % 100_000) / 100_000.0 * length * 1.4 - length * 0.2)
                val at = "$length: $p"
                assertTrue(at, p.start >= 0 && p.end <= length + 0.0001)
                assertTrue(at, p.length >= 0.9999 || p.end == length && p.length > 0.4)
                assertTrue(at, p.length <= 60.0001)
                assertEquals(at, p.start, Math.rint(p.start), 0.0)
            }
        }
    }

    // ----- on the strip -------------------------------------------------------------------------

    private fun assertSpan(left: Float, right: Float, s: Span) {
        assertEquals("$s", left, s.left, 0.05f)
        assertEquals("$s", right, s.right, 0.05f)
    }

    private fun PartStrip.width(p: Part) = right(p) - left(p)

    @Test fun theStripOfAShortVideoIsTrueToScale() {
        val s = PartStrip(rule(60.0), 300f)
        assertSpan(50f, 200f, s.span(Part(10.0, 40.0)))
        assertEquals(10.0, s.startAt(Part(10.0, 40.0), 50f), 0.001)
    }

    /** Ten seconds and a minute of a long film would be drawn the same: a hair. */
    @Test fun howLongThePartIsCanBeSeenInAnyFilm() {
        for (length in listOf(600.0, 7200.0, 36_000.0)) {
            val s = PartStrip(rule(length), 325f)
            assertEquals(28f, s.width(Part(0.0, 1.0)), 0.01f)
            assertEquals(41.5f, s.width(Part(0.0, 10.0)), 0.01f)
            assertEquals(116.5f, s.width(Part(0.0, 60.0)), 0.01f)
            // From one end of the strip to the other.
            assertSpan(0f, 41.5f, s.span(Part(0.0, 10.0)))
            assertSpan(283.5f, 325f, s.span(Part(length - 10, length)))
        }
        // Never over it.
        assertEquals(100f, PartStrip(rule(80.0), 100f).width(Part(0.0, 60.0)), 0.01f)
        assertEquals(300f, PartStrip(rule(0.4), 300f).width(rule(0.4).first), 0.01f)
    }

    @Test fun aHeldHandleIsUnderTheFinger() {
        val r = rule(7200.0)
        val s = PartStrip(r, 325f)
        val p = Part(3600.0, 3610.0)
        val (l, e) = s.span(p)
        // 15 dp are ten seconds; the other side stays where it is drawn.
        assertPart(3600.0, 3620.0, s.held(p, Edge.End, e + 15))
        assertSpan(l, e + 15, s.drawn(p, Edge.End, e + 15))
        assertPart(3590.0, 3610.0, s.held(p, Edge.Start, l - 15))
        assertSpan(l - 15, e, s.drawn(p, Edge.Start, l - 15))
        assertPart(3600.0, 3605.0, s.held(p, Edge.End, e - 7.5f))
        assertPart(3605.0, 3610.0, s.held(p, Edge.Start, l + 7.5f))
        // Also between two seconds.
        assertPart(3600.0, 3610.0, s.held(p, Edge.End, e + 0.6f))
        assertSpan(l, e + 0.6f, s.drawn(p, Edge.End, e + 0.6f))
        // Taken and let go: nothing.
        for (edge in Edge.entries) assertPart(3600.0, 3610.0, s.held(p, edge, if (edge == Edge.End) e else l))
    }

    @Test fun aHeldHandleOfAShortVideoShowsItsPicture() {
        val s = PartStrip(rule(30.0), 300f)
        val p = Part(5.0, 20.0)
        assertPart(8.0, 20.0, s.held(p, Edge.Start, 80f))
        assertSpan(80f, 200f, s.drawn(p, Edge.Start, 80f))
        assertPart(5.0, 25.0, s.held(p, Edge.End, 250f))
        assertPart(5.0, 30.0, s.held(p, Edge.End, 900f))
        assertSpan(50f, 300f, s.drawn(p, Edge.End, 900f))
    }

    @Test fun aHeldHandleStopsASecondBeforeTheOther() {
        val s = PartStrip(rule(7200.0), 325f)
        val p = Part(3600.0, 3610.0)
        val (l, r) = s.span(p)
        assertPart(3600.0, 3601.0, s.held(p, Edge.End, l - 60))
        assertSpan(l, l + 28, s.drawn(p, Edge.End, l - 60))
        assertPart(3609.0, 3610.0, s.held(p, Edge.Start, r + 60))
        assertSpan(r - 28, r, s.drawn(p, Edge.Start, r + 60))
    }

    @Test fun overAMinuteTheWindowGoesAlongWithTheFinger() {
        val s = PartStrip(rule(7200.0), 325f)
        val p = Part(3600.0, 3660.0)
        val (l, r) = s.span(p)
        assertPart(3620.0, 3680.0, s.held(p, Edge.End, r + 30))
        assertSpan(l + 30, r + 30, s.drawn(p, Edge.End, r + 30))
        assertPart(3580.0, 3640.0, s.held(p, Edge.Start, l - 30))
        assertSpan(l - 30, r - 30, s.drawn(p, Edge.Start, l - 30))
        // In a video where a minute is drawn as wide as it is, by its own pace.
        val short = PartStrip(rule(90.0), 360f)
        val q = Part(0.0, 60.0)
        assertPart(10.0, 70.0, short.held(q, Edge.End, 280f))
        assertSpan(40f, 280f, short.drawn(q, Edge.End, 280f))
    }

    /** At the end of the strip there is still a finger's width up to the edge of the panel. */
    @Test fun atTheEndsOfTheStripTheOtherSideIsPushed() {
        val s = PartStrip(rule(7200.0), 325f)
        val p = Part(5.0, 15.0)
        assertPart(0.0, 15.0, s.held(p, Edge.Start, -30f))
        assertSpan(0f, 49f, s.drawn(p, Edge.Start, -30f))
        val q = Part(7180.0, 7190.0)
        assertPart(7180.0, 7200.0, s.held(q, Edge.End, 355f))
        assertSpan(325f - 56.5f, 325f, s.drawn(q, Edge.End, 355f))
        // The very ends of the film.
        assertPart(0.0, 10.0, s.held(Part(0.0, 10.0), Edge.Start, -30f))
        assertPart(7190.0, 7200.0, s.held(Part(7190.0, 7200.0), Edge.End, 400f))
        assertPart(7190.0, 7200.0, s.held(p, Edge.Whole, 400f))
        assertPart(0.0, 10.0, s.held(q, Edge.Whole, -20f))
    }

    @Test fun theWholeWindowIsUnderTheFinger() {
        val s = PartStrip(rule(7200.0), 325f)
        val p = Part(0.0, 10.0)
        val to = s.held(p, Edge.Whole, 150f)
        assertEquals(10.0, to.length, 0.0)
        assertEquals(150f, s.left(to), 0.05f)
        assertSpan(150f, 191.5f, s.drawn(p, Edge.Whole, 150f))
        assertSpan(283.5f, 325f, s.drawn(p, Edge.Whole, 400f))
    }

    /** Wherever the finger goes, what is drawn is on the strip and as wide as what is chosen (to a second). */
    @Test fun whatIsDrawnIsWhatIsChosen() {
        for (length in listOf(0.4, 5.3, 42.0, 60.04, 75.0, 200.5, 600.0, 7200.0)) for (wide in listOf(250f, 325f, 490f)) {
            val r = rule(length)
            val s = PartStrip(r, wide)
            for (from in listOf(r.first, r.move(r.first, Edge.Whole, length / 2), r.move(r.first, Edge.Whole, length))) for (edge in Edge.entries) for (x in -40..wide.toInt() + 40 step 7) {
                val p = s.held(from, edge, x.toFloat())
                val d = s.drawn(from, edge, x.toFloat())
                val at = "$length $wide $from $edge $x: $p $d"
                assertTrue(at, p.start >= 0 && p.end <= length + 0.0001 && p.length <= 60.0001)
                assertTrue(at, d.left >= -0.01f && d.right <= wide + 0.01f && d.left <= d.right)
                assertEquals(at, s.width(p), d.right - d.left, maxOf(1.5f, wide / length.toFloat()) * 1.01f)
            }
        }
    }

    // ----- what a finger takes ------------------------------------------------------------------

    /** Everything between the handles moves the window; a handle is taken from itself outwards. */
    @Test fun theInsideBelongsToTheWindow() {
        val r = rule(7200.0)
        val s = PartStrip(r, 325f)
        for (p in listOf(Part(3600.0, 3601.0), Part(3600.0, 3610.0), Part(0.0, 10.0), Part(7190.0, 7200.0))) {
            val (a, b) = s.span(p)
            for (x in listOf(a + 0.5f, a + 6, (a + b) / 2, b - 6, b - 0.5f)) assertEquals("$p $x", Edge.Whole, s.at(p, x))
            for (x in listOf(a - 1, a - 14, a - 33, a - 47)) assertEquals("$p $x", Edge.Start, s.at(p, x))
            for (x in listOf(b + 1, b + 14, b + 33, b + 47)) assertEquals("$p $x", Edge.End, s.at(p, x))
            assertNull(s.at(p, a - 50))
            assertNull(s.at(p, b + 50))
        }
    }

    /** At the very beginning the left handle would have only its own width at the edge of the screen. */
    @Test fun aWideWindowLeavesTheHandlesALittleOfItself() {
        val r = rule(30.0)
        val s = PartStrip(r, 325f)
        assertEquals(Edge.Start, s.at(r.first, 12f))
        assertEquals(Edge.End, s.at(r.first, 325f - 12f))
        assertEquals(Edge.Whole, s.at(r.first, 16f))
        assertEquals(Edge.Whole, s.at(r.first, 160f))
        // As much is left for moving it as a finger needs.
        for (long in 1..30) {
            val p = Part(0.0, long.toDouble())
            val taken = (0..3250).count { s.at(p, it / 10f) == Edge.Whole && it / 10f <= s.right(p) }
            assertTrue("$p $taken", taken >= minOf(s.width(p), 48f) * 10 - 2)
        }
    }

    /** Up and down is for the panel: over the strip one scrolls it, and the part stays as it was. */
    @Test fun onlySidewaysMovesTheWindow() {
        assertNull(sideways(0f, 0f, 8f))
        assertNull(sideways(8f, -8f, 8f))
        assertEquals(true, sideways(9f, 0f, 8f))
        assertEquals(true, sideways(-60f, 40f, 8f))
        assertEquals(false, sideways(0f, -9f, 8f))
        assertEquals(false, sideways(30f, -200f, 8f))
        assertEquals(false, sideways(-9f, 9f, 8f))
    }
}
