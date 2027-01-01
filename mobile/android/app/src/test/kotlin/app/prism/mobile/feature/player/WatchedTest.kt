package app.prism.mobile.feature.player

import app.prism.mobile.core.ffi.PlayStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What a stream is kept under: addresses run out, the video and its format stay. */
class WatchedTest {
    private fun key(url: String, id: String = "aqz-KE-bpKQ", size: ULong? = null) = keyOf(id, PlayStream(url, "video/mp4", "avc1", size, null, null))

    private fun address(format: Int, expires: Int, sound: String = "", copy: Long = 1700000000000001) =
        "https://rr3---sn-x.googlevideo.com/videoplayback?expire=$expires&itag=$format&lmt=$copy&clen=1234" + if (sound.isEmpty()) "" else "&xtags=lang%3D$sound"

    @Test
    fun aNewAddressOfTheSameStreamIsTheSame() {
        val first = key(address(137, expires = 1))
        assertEquals(first, key(address(137, expires = 2).replace("rr3", "rr7")))
        assertEquals("aqz-KE-bpKQ/137//1700000000000001/1234", first)
    }

    @Test
    fun anotherVideoFormatLanguageOrCopyIsAnother() {
        val one = key(address(140, 1, "en"))
        for (other in listOf(key(address(251, 1, "en")), key(address(140, 1, "cs")), key(address(140, 1)), key(address(140, 1, "en", copy = 5)), key(address(140, 1, "en"), id = "dQw4w9WgXcQ"))) assertNotEquals(one, other)
    }

    @Test
    fun whatIsntFromPrismTubeIsntKept() {
        val url = "https://example.org/film.mp4?itag=18&lmt=5"
        assertNull(key(url))
        assertNull(key(url, id = url))
        assertNull(key(address(18, 1), id = address(18, 1)))
        // Without the sign of its copy it could be mixed with another one.
        assertNull(key("https://rr3---sn-x.googlevideo.com/videoplayback?itag=18"))
        assertNull(key("not an address"))
    }
}
