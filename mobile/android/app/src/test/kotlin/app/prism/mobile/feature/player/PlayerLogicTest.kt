package app.prism.mobile.feature.player

import app.prism.mobile.core.ffi.Cue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The parts of the player that need no phone. */
class PlayerLogicTest {
    /** Films were opened in Files; one opened from Downloads then showed the one in the small player. */
    @Test fun aFileThatIsOpenedPlaysItself() {
        val queue = listOf("a", "b", "c")
        assertEquals(Wish.Jump, wish("a", queue, "b", opened = false))
        assertEquals(Wish.GoOn, wish("b", queue, "b", opened = false))
        assertEquals(Wish.Play, wish("a", queue, "x", opened = false))
        assertEquals(Wish.Play, wish(null, emptyList(), "b", opened = false))
        // Coming back to the page changes nothing about what plays.
        assertEquals(Wish.Leave, wish("a", queue, "b", opened = true))
        assertEquals(Wish.Wait, wish(null, emptyList(), "b", opened = true))
    }

    // ----- positions ----------------------------------------------------------------------------

    @Test fun positionsSurviveAnyName() {
        val all = mapOf(
            "/d/A video.mp4" to Position(61, 600),
            "/d/tab\tin it.mkv" to Position(300, 5400),
            "/d/line\nbreak \\ and \\n.mp4" to Position(16, 241),
            "/d/Žluťoučký kůň 🐎.webm" to Position(1, 2),
        )
        val back = Positions.parse(Positions.print(all))
        assertEquals(all, back)
        assertEquals("the newest stays first", all.keys.toList(), back.keys.toList())
    }

    @Test fun aBrokenFileOfPositionsLosesOnlyItsBrokenLines() {
        assertEquals(mapOf("/a" to Position(20, 300)), Positions.parse("20\t300\t/a\nxx\t1\t/b\n5\n\n7\t\t/c\n"))
        assertEquals(emptyMap<String, Position>(), Positions.parse(""))
        assertEquals(emptyMap<String, Position>(), Positions.parse("\u0000\u0000\u0000"))
    }

    @Test fun onlyLongFilesAndTheirMiddleAreWorthRemembering() {
        assertFalse("a short one", Positions.worth(100, 239))
        assertTrue(Positions.worth(100, 240))
        assertFalse("just begun", Positions.worth(14, 3600))
        assertTrue(Positions.worth(15, 3600))
        // The credits: 1/40 of the length, at least 20 seconds and at most three minutes.
        assertTrue(Positions.worth(219, 240))
        assertFalse(Positions.worth(220, 240))
        assertTrue(Positions.worth(7019, 7200))
        assertFalse(Positions.worth(7020, 7200))
        assertTrue(Positions.worth(35_819, 36_000))
        assertFalse(Positions.worth(35_820, 36_000))
    }

    @Test fun fractionStaysInTheBar() {
        assertEquals(0f, Position(5, 0).fraction)
        assertEquals(0.5f, Position(5, 10).fraction)
        assertEquals(1f, Position(50, 10).fraction)
    }

    // ----- captions -----------------------------------------------------------------------------

    private fun cues(vararg c: Triple<Int, Int, String>) = Lines.Timed(c.map { (a, b, t) -> Cue(a.toULong(), b.toULong(), t) })

    @Test fun captionsStandExactlyInTheirTime() {
        val l = cues(Triple(1000, 2000, "one"), Triple(2000, 3000, "two"), Triple(5000, 6000, "three"))
        assertNull(l.at(0))
        assertNull(l.at(999))
        assertEquals("one", l.at(1000))
        assertEquals("one", l.at(1999))
        assertEquals("two", l.at(2000))
        assertNull(l.at(3000))
        assertEquals("three", l.at(5999))
        assertNull(l.at(600_000))
        assertNull(cues().at(10))
    }

    @Test fun captionsAtTheSameTimeStandUnderEachOther() {
        val l = cues(Triple(0, 9000, "a sign"), Triple(1000, 3000, "– Hi."), Triple(1000, 3000, "– Hello."))
        assertEquals("a sign\n– Hi.\n– Hello.", l.at(1500))
        assertEquals("a sign", l.at(5000))
    }

    // ----- addresses ----------------------------------------------------------------------------

    @Test fun lengthOfTheWholeFileFromAPart() {
        assertEquals(1234L, PartSource.total("bytes 0-99/1234"))
        assertEquals(1234L, PartSource.total("bytes */1234"))
        assertNull(PartSource.total("bytes 0-99/*"))
        assertNull(PartSource.total("nonsense"))
        assertNull(PartSource.total(null))
    }

    @Test fun proxiesAsTheCoreGivesThem() {
        fun all(p: ProxyAddress?) = p?.let { listOf(it.socks, it.host, it.port, it.user, it.password) }
        assertEquals(listOf(false, "10.0.0.1", 3128, null, null), all(ProxyAddress.of("http://10.0.0.1:3128")))
        assertEquals(listOf(true, "proxy.example", 1080, "me", "a:b@c+d"), all(ProxyAddress.of("socks5h://me:a%3Ab%40c+d@proxy.example")))
        assertEquals(listOf(false, "proxy.example", 8080, null, null), all(ProxyAddress.of("proxy.example")))
        assertEquals(listOf(true, "::1", 9050, null, null), all(ProxyAddress.of("socks5://[::1]:9050")))
        assertNull(ProxyAddress.of("http://"))
        assertNull(ProxyAddress.of("not an address at all"))
    }

    // ----- the phone in the hand ----------------------------------------------------------------

    @Test fun knowsHowThePhoneIsHeld() {
        for (d in listOf(0, 25, 340, 180)) assertEquals("$d", false, Turning.held(d))
        for (d in listOf(90, 60, 120, 270, 240, 300)) assertEquals("$d", true, Turning.held(d))
        // Between them and lying flat (-1) nothing is decided.
        for (d in listOf(45, 135, 220, 320, -1)) assertNull("$d", Turning.held(d))
    }

    @Test fun clocks() {
        assertEquals("0:00", clock(-5))
        assertEquals("0:59", clock(59_999))
        assertEquals("1:00:00", clock(3_600_000))
    }
}
