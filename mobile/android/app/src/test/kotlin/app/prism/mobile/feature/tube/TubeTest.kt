package app.prism.mobile.feature.tube

import app.prism.mobile.core.ffi.TubeStored
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TubeTest {
    private fun times(text: String) = linksIn(text).mapNotNull { (it.second as? Link.Time)?.seconds }
    private fun pages(text: String) = linksIn(text).mapNotNull { (it.second as? Link.Web)?.url }

    @Test
    fun timesInADescription() {
        assertEquals(listOf(0, 83, 5025), times("0:00 Start\n1:23 - Middle (1:23:45) end"))
        assertEquals(listOf(446), times("lift off at 7:26 a.m."))
        // Not times: too many seconds, a version, an IP address with a port, longer rows of numbers.
        assertEquals(emptyList<Int>(), times("4:75, 1.2:30, 10:20:30:40, 1:75:10, 16:9"))
    }

    @Test
    fun addressesEndWhereTheSentenceDoes() {
        assertEquals(listOf("https://example.com/a?b=1"), pages("See (https://example.com/a?b=1)."))
        assertEquals(listOf("https://example.com/x"), pages("https://example.com/x, and more"))
        // A time inside of an address stays a part of it.
        assertTrue(times("https://example.com/1:23").isEmpty())
    }

    @Test
    fun aVideoGoesThroughARoute() {
        val v = TubeStored("aqz-KE-bpKQ", "Big Buck Bunny & \"friends\"", "UC1", "Blender", 635u, "https://i.ytimg.com/vi/aqz-KE-bpKQ/mqdefault.jpg", false)
        assertEquals(v, v.route(VIDEO).video())
        val song = TubeStored("aqz-KE-bpKQ", "Song", null, null, null, "", true)
        assertEquals(song, song.route(VIDEO, "live" to null).video())
        assertEquals("https://i.ytimg.com/vi/aqz-KE-bpKQ/mqdefault.jpg", pictureOf(song))
    }

    @Test
    fun onlyCoversOfMusicGrow() {
        assertEquals("https://lh3.googleusercontent.com/abc=w720-h720-l90-rj", largeOf("https://lh3.googleusercontent.com/abc=w226-h226-l90-rj"))
        assertEquals("https://i.ytimg.com/vi/x/mqdefault.jpg", largeOf("https://i.ytimg.com/vi/x/mqdefault.jpg"))
    }
}
