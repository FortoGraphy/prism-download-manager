package app.prism.mobile.feature.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class SignInTest {
    @Test fun aSiteForMembersGetsItsCookies() {
        val s = signIn("https://forum.example/a.zip") { if (it == "https://forum.example/a.zip") "sid=1; lang=cs" else null }!!
        assertEquals("sid=1; lang=cs", s.cookies)
        assertFalse(s.private)
    }

    /** Nothing to say is nothing said: the core then does it as always. */
    @Test fun withoutThemThereIsNoSession() {
        assertNull(signIn("https://forum.example/a.zip") { null })
        assertNull(signIn("https://forum.example/a.zip") { " " })
        assertNull("the web view isn't there", signIn("https://forum.example/a.zip") { error("no web view") })
        assertNull("a torrent has no cookies", signIn("magnet:?xt=urn:btih:00") { "sid=1" })
    }

    /** The account at YouTube is for the browser only: videos are downloaded without one. */
    @Test fun theOneForYouTubeStaysInTheBrowser() {
        for (url in listOf("https://m.youtube.com/watch?v=1", "https://www.youtube.com/watch?v=1", "https://youtu.be/1", "https://music.youtube.com/watch?v=1")) assertNull(url, signIn(url) { "LOGIN_INFO=1" })
    }
}
