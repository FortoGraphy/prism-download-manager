package app.prism.mobile.feature.browser

import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.PageFind
import app.prism.mobile.core.ffi.PageLink
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the browser decides about addresses, pages and what they play, without a phone. */
class BrowserLogicTest {
    private fun link(url: String, tag: String = PageLinks.REQUEST, text: String? = null) = PageLink(url, text, tag, null, null, null)

    private fun find(kind: FindKind) = PageFind("https://a.test/$kind", "$kind", kind, null, null, "file", "type-other")

    // ----- a page that didn't come --------------------------------------------------------------

    /** An error without a page of the site's own: Prism says what happened. */
    @Test fun whatAnErrorOfAServerMeans() {
        assertEquals(listOf(Trouble.Missing, Trouble.Missing), listOf(404, 410).map(::trouble))
        assertEquals(listOf(Trouble.Closed, Trouble.Closed), listOf(401, 403).map(::trouble))
        assertEquals(listOf(Trouble.Broken, Trouble.Broken, Trouble.Broken), listOf(500, 503, 429).map(::trouble))
        assertEquals(listOf(Trouble.Slow, Trouble.Other), listOf(504, 400).map(::trouble))
    }

    @Test fun theWebViewsOwnErrorPageIsNeverShown() {
        val tab = BrowserTab("1", false, "https://a.test/")
        tab.drawn()
        assertFalse(tab.blank)
        tab.failed(PageError(Trouble.Other, "https://b.test/"))
        tab.drawn()
        assertTrue("the page about the error counts as one", tab.blank)
        // Loaded again: covered until the page itself is there.
        tab.error = null
        assertTrue(tab.blank)
        tab.drawn()
        assertFalse(tab.blank)
    }

    @Test fun whatPrismStoppedLeavesThePageBefore() {
        val tab = BrowserTab("1", false, "https://a.test/")
        tab.drawn()
        tab.failed(PageError(Trouble.Certificate, "https://b.test/", stopped = true))
        assertFalse(tab.blank)
    }

    // ----- addresses ----------------------------------------------------------------------------

    @Test fun theHostIsTheOneTheServerGets() {
        assertEquals("evil.test", Addresses.host("https://www.bank.test@evil.test/login"))
        assertEquals("evil.test", Addresses.host("https://evil.test\\@bank.test/"))
        assertEquals("evil.test", Addresses.host("https://evil.test?bank.test/"))
        assertEquals("evil.test", Addresses.host("https://evil.test#@bank.test/"))
        assertEquals("https://a.test:8443", Addresses.origin("https://a.test:8443/x?y"))
    }

    @Test fun filesAndScriptsNeverLeaveToOtherApps() {
        for (url in listOf("file:///sdcard/a", "content://x/y", "javascript:alert(1)", "data:text/html,x", "blob:https://a.test/1", "prism://settings", "about:blank", "JavaScript:x")) {
            assertFalse(url, Addresses.mayLeave(url))
        }
        for (url in listOf("tel:123", "mailto:a@b.test", "intent://x#Intent;package=com.a;end", "magnet:?xt=1")) assertTrue(url, Addresses.mayLeave(url))
        assertEquals("com.a.b", Addresses.outside("intent://x#Intent;scheme=zxing;package=com.a.b;end"))
    }

    @Test fun onlyYouTubeItselfIsYouTube() {
        assertTrue(Addresses.isYouTube("https://m.youtube.com/watch?v=1"))
        assertTrue(Addresses.isYouTube("https://youtu.be/1"))
        assertFalse(Addresses.isYouTube("https://youtube.com.evil.test/watch?v=1"))
        assertFalse(Addresses.isYouTube("https://evil.test/youtube.com"))
    }

    // ----- what a page plays --------------------------------------------------------------------

    @Test fun piecesOfAVideoAreNotFiles() {
        for (url in listOf("https://c.test/v/segment.mp4", "https://c.test/chunk-12.m4a", "https://c.test/init.mp4", "https://c.test/seg_4.mp4?x=1", "https://c.test/v.mp4?range=0-999")) {
            assertTrue(url, PageLinks.piece(url))
        }
        for (url in listOf("https://c.test/movie.mp4", "https://c.test/segments-explained.mp4", "https://c.test/initial.mp4", "https://c.test/v.mp4?range=all")) {
            assertFalse(url, PageLinks.piece(url))
        }
    }

    @Test fun aRowOfNumberedRequestsIsAStreamAndGoesAway() {
        val links = PageLinks()
        links.add(link("https://c.test/film.mp4"), 1)
        for (n in 1..20) links.add(link("https://c.test/v/part$n.mp4"), 1)
        assertEquals(listOf("https://c.test/film.mp4"), links.list().map { it.url })
        // What the page itself links to stays, however many there are.
        for (n in 1..20) links.add(link("https://c.test/song$n.mp3", "a"), 1)
        assertEquals(21, links.list().size)
    }

    @Test fun thePagesOwnElementSaysMoreThanItsRequest() {
        val links = PageLinks()
        assertTrue(links.add(link("https://c.test/a.mp4"), 1))
        assertTrue(links.add(link("https://c.test/a.mp4#t=3", "video", "A film"), 2))
        assertFalse(links.add(link("https://c.test/a.mp4"), 3))
        assertEquals("video" to "A film", links.list().single().let { it.tag to it.text })
    }

    @Test fun theNextPageBeginsEmpty() {
        val links = PageLinks()
        links.add(link("https://a.test/old.mp4"), 10)
        links.add(link("https://b.test/new.mp4"), 20)
        links.forget(15)
        assertEquals(listOf("https://b.test/new.mp4"), links.list().map { it.url })
    }

    @Test fun oneStreamWithItsQualitiesIsOneStream() {
        val master = "https://c.test/film/master.m3u8"
        val streams = listOf(master, "https://c.test/film/720p.m3u8", "https://c.test/film/audio/cs.m3u8", "https://c.test/other/master.m3u8")
        assertEquals(setOf(streams[1], streams[2]), PageLinks.qualities(streams))
    }

    @Test fun theButtonCountsEveryVideoOnce() {
        val stream = find(FindKind.STREAM)
        val file = find(FindKind.FILE)
        val image = find(FindKind.IMAGE)
        assertEquals(listOf(stream, file), counted(listOf(stream, file, image)))
        val page = find(FindKind.VIDEO_PAGE)
        assertEquals(listOf(page, file), counted(listOf(page, stream, file, image)))
    }

    // ----- questions of a page ------------------------------------------------------------------

    @Test fun aPageThatOnlyAsksIsStopped() {
        val guard = AskGuard()
        assertTrue(guard.next())
        assertFalse(guard.tiring)
        assertTrue(guard.next())
        assertTrue(guard.tiring)
        guard.quiet = true
        assertFalse(guard.next())
        assertTrue((1..61).map { guard.loops(5_000L + it) }.last())
        // One question now and then isn't a loop.
        assertFalse((1..200).any { guard.loops(100_000L + it * 5_000L) })
        guard.reset()
        assertTrue(guard.next())
    }

    /** They show their files first; a page about torrents opens as any other. */
    @Test fun torrentsAreKnownByTheirAddress() {
        for (u in listOf("magnet:?xt=urn:btih:88d7", "https://a.cz/t.torrent", "https://a.cz/T.TORRENT?key=1#x")) assertTrue(u, isTorrent(u))
        for (u in listOf("https://a.cz/torrent", "https://a.cz/x.torrent/info", "https://a.cz/?f=x.torrent", "https://a.cz/x.zip")) assertFalse(u, isTorrent(u))
    }

    // ----- what a page wants to give ------------------------------------------------------------

    private class Mine : Offered.Made {
        var dropped = 0
        override suspend fun save() = java.io.File("x")
        override fun drop() { dropped++ }
    }

    private fun file(url: String, made: Offered.Made? = null) = Offered(url, url.substringAfterLast('/'), 5uL, "a.test", made)

    @Test fun severalFilesOfOnePageAreOneQuestion() {
        val offers = Offers()
        val gate = Gate()
        val a = offers.add(gate, null, file("https://a.test/1.zip"))!!
        assertTrue(a === offers.add(gate, null, file("https://a.test/2.zip")))
        // The same tap can be told twice.
        offers.add(gate, null, file("https://a.test/1.zip"))
        assertEquals(2, a.files.size)
        val other = offers.add(Gate(), null, file("https://b.test/1.zip"))
        assertFalse(a === other)
    }

    @Test fun afterANoAPageIsntHeardUntilTheNextTap() {
        val offers = Offers()
        val gate = Gate()
        val made = Mine()
        val offer = offers.add(gate, null, file("blob:https://a.test/1", made))!!
        offers.refuse(offer)
        assertEquals("the page may forget its file", 1, made.dropped)
        assertFalse(offer in offers)
        assertEquals(null, offers.add(gate, null, file("https://a.test/2.zip")))
        gate.tapped()
        assertEquals(1, offers.add(gate, null, file("https://a.test/2.zip"))!!.files.size)
        // Closing the sheet after the answer says nothing more.
        assertTrue(offers.refuse(offer).isEmpty())
        assertTrue(gate.open)
    }

    @Test fun aRefusedPageStaysRefusedUntilTheNextOneBegins() {
        val offers = Offers()
        val gate = Gate()
        offers.refuse(offers.add(gate, null, file("https://a.test/1.zip?t=1"))!!)
        // Another address is on its way, and the old page still runs and tries once more.
        gate.goes("https://b.test/")
        assertEquals(null, offers.add(gate, null, file("https://a.test/1.zip?t=2")))
        assertEquals(null, offers.add(gate, null, file("https://a.test/2.zip")))
        assertEquals(null, offers.add(gate, null, file("blob:https://a.test/9")))
        // The new page may ask, also about the same file.
        assertTrue(gate.began())
        assertEquals(1, offers.add(gate, null, file("https://a.test/1.zip"))!!.files.size)
        // A page that loads itself again isn't a new one.
        assertFalse(gate.began())
    }

    @Test fun theLastWordOfTheOldPageIsNotTheNewOnes() = runBlocking {
        val gate = Gate()
        gate.refused()
        gate.goes("https://b.test/")
        val late = async(start = CoroutineStart.UNDISPATCHED) { gate.heard("https://a.test/9.zip") }
        assertTrue(gate.began())
        assertFalse(late.await())
        assertTrue("the new page is heard", gate.heard("https://b.test/1.zip"))
        // A tap that is told a moment later still counts.
        gate.refused()
        val tapped = async(start = CoroutineStart.UNDISPATCHED) { gate.heard("https://b.test/2.zip") }
        gate.tapped()
        assertTrue(tapped.await())
    }

    @Test fun anAddressThatIsAFileIsAskedAbout() {
        val offers = Offers()
        val gate = Gate()
        offers.refuse(offers.add(gate, null, file("https://a.test/1.zip"))!!)
        gate.goes("https://a.test/my file.zip")
        val typed = offers.add(gate, null, file("https://a.test/my%20file.zip"))!!
        offers.refuse(typed)
        assertEquals("no page came, so the old one is still refused", null, offers.add(gate, null, file("https://a.test/2.zip")))
        // The address leads to a file elsewhere.
        gate.goes("https://b.test/get")
        assertEquals(null, offers.add(gate, null, file("https://c.test/3.zip")))
        gate.redirected("https://c.test/3.zip")
        assertEquals(1, offers.add(gate, null, file("https://c.test/3.zip"))!!.files.size)
    }

    @Test fun questionsOfAPageThatWasLeftGoWithIt() {
        val offers = Offers()
        val gate = Gate()
        val made = Mine()
        val offer = offers.add(gate, null, file("blob:https://a.test/1", made))!!
        val other = offers.add(Gate(), null, file("https://c.test/1.zip"))!!
        offers.shown = offer
        gate.goes("https://b.test/")
        assertTrue(gate.began())
        assertEquals(1, offers.left(gate).size)
        assertEquals(1, made.dropped)
        assertEquals(null, offers.shown)
        assertTrue(other in offers)
        assertTrue("nothing was refused", gate.open)
    }

    @Test fun onlyWhatIsPickedIsTaken() {
        val offers = Offers()
        val gate = Gate()
        val made = Mine()
        val offer = offers.add(gate, null, file("https://a.test/1.zip"))!!
        offers.add(gate, null, file("https://a.test/2.zip"))
        offers.add(gate, null, file("https://a.test/3.zip"))
        offers.add(gate, null, file("blob:https://a.test/4", made))
        offer.files[1].picked = false
        offer.files[2].wrong = "gone"
        offer.files[3].picked = false
        assertEquals(listOf("1.zip"), offers.take(offer).map { it.name })
        assertEquals(1, made.dropped)
        assertTrue("a page may go on after a yes", gate.open)
        assertTrue("answered once", offers.take(offer).isEmpty())
    }

    @Test fun aQuestionWaitsForItsPageAndItsNames() {
        val offers = Offers()
        val here = BrowserTab("1", false, "https://a.test/")
        val there = BrowserTab("2", false, "https://b.test/")
        val a = offers.add(there.gate, there, file("https://b.test/1.zip"))!!
        assertEquals("its name isn't known yet", null, offers.next { true })
        a.ready = true
        assertEquals("nobody sees that page", null, offers.next { it === here })
        assertTrue(offers.next { it === there } === a)
        // It was a page and no file.
        offers.without(a, a.files[0])
        assertEquals(null, offers.next { true })
    }

    @Test fun aWindowIsOnePageWithTheOneThatOpenedIt() {
        val tab = BrowserTab("1", false, "https://a.test/")
        val window = BrowserTab("2", false, "https://a.test/w", opener = tab.id, gate = tab.gate)
        tab.gate.refused()
        assertFalse(window.gate.open)
    }

    @Test fun aTorrentOnItsOwnShowsItsFilesAsTheQuestion() {
        val offers = Offers()
        val gate = Gate()
        val offer = offers.add(gate, null, file("https://a.test/t.torrent"))!!
        assertTrue(offer.torrent)
        offers.add(gate, null, file("https://a.test/1.zip"))
        assertFalse(offer.torrent)
        assertTrue(offers.add(Gate(), null, Offered("https://a.test/get?id=1", "a.torrent", null, "a.test", torrent = true))!!.torrent)
    }

    @Test
    fun aLinkSaysOnlyWhatTheNameOfTheFileDoesNot() {
        assertEquals("Installer Recommended", beside("Installer Recommended Prism_1.4.4_x64-setup.exe", "Prism_1.4.4_x64-setup.exe"))
        assertEquals("Intel · 22.6 MB", beside("Intel Prism_1.4.4_x64.dmg · 22.6 MB", "Prism_1.4.4_x64.dmg"))
        assertEquals(null, beside("notes.pdf", "notes.pdf"))
        assertEquals(null, beside(" – ", "notes.pdf"))
        assertEquals("Notes from the lecture about…", beside("Notes from the lecture about probability and more", "notes.pdf"))
    }
}
