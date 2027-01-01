package app.prism.mobile.feature.browser

import app.prism.mobile.core.ffi.FindKind
import app.prism.mobile.core.ffi.PageFind
import app.prism.mobile.core.ffi.PageLink
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The button over a page: it has one place, and what it says doesn't come and go. */
class PageFindsTest {
    private fun find(kind: FindKind, n: Int = 0) = PageFind("https://a.test/$kind/$n", "$kind", kind, null, null, "file", "type-other")
    private val page = find(FindKind.VIDEO_PAGE)
    private val video = find(FindKind.VIDEO)
    private val nothing = Found()

    // ----- what was found -----------------------------------------------------------------------

    @Test fun whatWasFoundStaysWhileThePageBuildsItsPlayerAnew() {
        val kept = Kept()
        val has = Found(listOf(video), video)
        assertEquals(has, kept.take("a", nothing, has, 0))
        assertEquals(has, kept.take("a", has, nothing, 100))
        assertEquals(Kept.PATIENCE, kept.waits(100))
        assertEquals(has, kept.take("a", has, nothing, 2000))
        // There again: the time begins anew.
        assertEquals(has, kept.take("a", has, has, 2300))
        assertNull(kept.waits(2300))
        assertEquals(has, kept.take("a", has, nothing, 2700))
        assertEquals(has, kept.take("a", has, nothing, 5100))
        assertEquals(nothing, kept.take("a", has, nothing, 5200))
        assertNull(kept.waits(5200))
    }

    @Test fun onlyTheVideoGoneIsTheSame() {
        val kept = Kept()
        val file = find(FindKind.FILE)
        val has = Found(listOf(video, file), video)
        val less = Found(listOf(file), null)
        kept.take("a", nothing, has, 0)
        assertEquals(has, kept.take("a", has, less, 10))
        assertEquals(less, kept.take("a", has, less, 10 + Kept.PATIENCE))
    }

    @Test fun anotherPageThatLoadsBeginsAtOnce() {
        val kept = Kept()
        val has = Found(listOf(page), page)
        kept.take("a", nothing, has, 0)
        kept.reset()
        kept.page("b", nothing, 5)
        assertFalse(kept.late)
        assertEquals(nothing, kept.take("b", nothing, nothing, 10))
        assertNull(kept.waits(10))
    }

    /** YouTube's next video: the address changes at once, the new player is there half a second later. */
    @Test fun aPageThatOnlyChangesItsAddressDoesntBlink() {
        val kept = Kept()
        val has = Found(listOf(video), video)
        val new = find(FindKind.VIDEO, 2).let { Found(listOf(it), it) }
        kept.take("a", nothing, has, 0)
        kept.page("b", has, 1000)
        assertTrue(kept.late)
        assertEquals(has, kept.take("b", has, nothing, 1350))
        assertEquals(Kept.TURN - 350, kept.waits(1350))
        // The last player stands there still.
        assertEquals(has, kept.take("b", has, has, 1700))
        assertEquals(emptyList<PageFind>(), kept.fresh(has.finds))
        assertEquals(new, kept.take("b", has, new, 1900))
        kept.settle()
        assertFalse(kept.late)
        assertNull(kept.waits(1900))
        // On a page with nothing it goes, and sooner where the address says that there is nothing.
        kept.page("c", new, 5000)
        assertEquals(new, kept.take("c", new, nothing, 5400))
        assertEquals(nothing, kept.take("c", new, nothing, 5000 + Kept.TURN))
        kept.page("d", has, 9000)
        assertEquals(nothing, kept.take("d", has, nothing, 9350, sure = true))
        // The same video again, as in a list with one film in many places: it is the one of this page then.
        kept.page("e", has, 12000)
        assertEquals(has, kept.take("e", has, has, 12500))
        assertTrue(kept.late || kept.waits(12500) != null)
        assertEquals(has, kept.take("e", has, has, 12000 + Kept.TURN))
        assertNull(kept.waits(14000))
    }

    @Test fun aTapRightAfterTheChangeTakesTheNewVideo() = runTest {
        val kept = Kept()
        val new = find(FindKind.VIDEO, 2)
        var found = kept.take("a", nothing, Found(listOf(video), video), 0)
        assertEquals(video, kept.video { found })
        kept.page("b", found, 1000)
        val taken = mutableListOf<PageFind?>()
        backgroundScope.launch { taken += kept.video { found } }
        runCurrent()
        found = kept.take("b", found, nothing, 1350)
        kept.settle()
        runCurrent()
        assertEquals("never the last one", emptyList<PageFind?>(), taken)
        found = kept.take("b", found, Found(listOf(new), new), 1800)
        kept.settle()
        runCurrent()
        assertEquals(listOf<PageFind?>(new), taken)
        // Nothing came: nothing is taken.
        kept.page("c", found, 3000)
        backgroundScope.launch { taken += kept.video { found } }
        runCurrent()
        found = kept.take("c", found, nothing, 3000 + Kept.TURN)
        kept.settle()
        runCurrent()
        assertEquals(listOf(new, null), taken)
    }

    /** The files of a page are told before its player is there: the words don't change twice. */
    @Test fun itWaitsForTheVideoAndNotForTheFirstFile() {
        val kept = Kept()
        val has = Found(listOf(video), video)
        val file = Found(listOf(find(FindKind.FILE)), null)
        kept.take("a", nothing, has, 0)
        kept.page("b", has, 1000)
        assertEquals(has, kept.take("b", has, file, 1400))
        assertEquals(file, kept.take("b", has, file, 1000 + Kept.TURN))
    }

    @Test fun theElementsOfThePageBeforeAreForgotten() {
        val links = PageLinks()
        fun link(url: String, tag: String) = PageLink(url, null, tag, null, null, null)
        links.add(link("https://a.test/old.mp4", "video"), 500)
        links.add(link("https://a.test/new.m3u8", PageLinks.REQUEST), 800)
        links.turn(1000)
        assertEquals(listOf("https://a.test/new.m3u8"), links.list().map { it.url })
    }

    @Test fun whatTheButtonIsAbout() {
        val file = find(FindKind.FILE)
        assertNull(subject(nothing))
        assertNull(subject(Found(listOf(find(FindKind.IMAGE)))))
        assertEquals(Subject(video, 1), subject(Found(listOf(video), video)))
        assertEquals(Subject(null, 1), subject(Found(listOf(file))))
        assertEquals(Subject(null, 2), subject(Found(listOf(video, file), video)))
        // The page of a video is only about it.
        assertEquals(page, subject(Found(listOf(page, video, file), page))?.video)
    }

    @Test fun previewsInTheListsOfYouTubeArentTheVideoOfThePage() {
        val file = find(FindKind.FILE)
        val plays = listOf(find(FindKind.STREAM), video, find(FindKind.AUDIO), file)
        assertEquals(listOf(file), worth(plays, "https://m.youtube.com/"))
        assertEquals(listOf(file), worth(plays, "https://m.youtube.com/results?search_query=forest"))
        assertEquals(listOf(page, file), worth(listOf(page) + plays, "https://m.youtube.com/watch?v=aqz-KE-bpKQ"))
        // Everywhere else what plays is what the page has.
        assertEquals(plays, worth(plays, "https://vimeo.com/categories/animation"))
        assertEquals(plays, worth(plays, "https://a.test/youtube.com/"))
    }

    @Test fun aPlaylistOrAChannelIsTakenAsOne() {
        for (list in listOf("playlist?list=PL1", "@blender", "@blender/videos", "channel/UC1", "c/blender", "user/blender/playlists")) assertTrue(list, Addresses.isPlaylist("https://m.youtube.com/$list"))
        for (one in listOf("", "watch?v=aqz-KE-bpKQ&list=PL1", "shorts/abc", "feed/subscriptions", "results?search_query=@blender", "clip/abc")) assertFalse(one, Addresses.isPlaylist("https://m.youtube.com/$one"))
        assertFalse(Addresses.isPlaylist("https://www.tiktok.com/@nasa"))
    }

    @Test fun aPageIsKnownWithoutThePlaceInIt() {
        assertEquals("https://a.test/x?p=2", Addresses.page("https://a.test/x?p=2#part"))
        assertEquals("https://m.youtube.com/watch?v=abc", Addresses.page("https://m.youtube.com/watch?v=abc&pp=ygU%3D&t=10s#menu"))
        assertEquals("https://m.youtube.com/watch?v=abc", Addresses.page("https://m.youtube.com/watch?list=x&v=abc"))
        assertEquals("https://m.youtube.com/results?search_query=a", Addresses.page("https://m.youtube.com/results?search_query=a"))
    }

    // ----- the words ----------------------------------------------------------------------------

    @Test fun theWordsFoldOnceAndComeBackWithAnotherPage() {
        val words = Words()
        words.page("a", 0, 0)
        words.moved(20, 20, 28, 5, 6)
        assertTrue(words.shown)
        words.moved(20, 40, 28, 5, 7)
        assertFalse(words.shown)
        // Up again, to its very beginning, and loaded anew.
        words.moved(-40, 0, 28, 8, 9)
        words.page("a", 0, 10)
        assertFalse(words.shown)
        words.page("b", 0, 11)
        assertTrue(words.shown)
    }

    @Test fun onlyAFingerFoldsThem() {
        val words = Words()
        words.page("a", 0, 100)
        // Back on a page that stands where it was left.
        words.moved(4000, 4000, 28, 90, 110)
        assertTrue(words.shown)
        words.moved(40, 4040, 28, 120, 130)
        assertFalse(words.shown)
    }

    @Test fun aLongListThatChangesItsAddressIsReadOn() {
        val words = Words()
        words.page("a", 0, 0)
        words.moved(900, 900, 28, 1, 2)
        words.page("a?page=2", 900, 3)
        assertFalse(words.shown)
        words.moved(100, 1000, 28, 4, 5)
        assertFalse(words.shown)
        // A site that puts another page there without loading goes to its beginning.
        words.page("b", 1000, 6)
        words.moved(-1000, 0, 28, 4, 7)
        assertTrue(words.shown)
    }

    /** A video's page on YouTube scrolls only the part under the picture, and the web view says nothing. */
    @Test fun aPageThatMovesOnlyInsideFoldsThemToo() {
        val words = Words()
        words.page("a", 0, 100)
        words.pushed(90)
        assertTrue(words.shown)
        words.pushed(120)
        assertFalse(words.shown)
        words.page("b", 0, 200)
        assertTrue(words.shown)
    }

    /** Short videos: every push of the finger brings another one, and the words would come and go with each. */
    @Test fun theFingerThatBringsTheNextVideoDoesntBringTheWordsBack() {
        val words = Words()
        words.page("short 1", 0, 100, 0)
        words.pushed(1000)
        words.page("short 2", 0, 1900, touchedAt = 1000)
        assertFalse(words.shown)
        words.pushed(9000)
        words.page("short 3", 0, 9800, touchedAt = 9000)
        assertFalse(words.shown)
        // A tap on another page, or one that came by itself later, is a new page.
        words.page("home", 0, 12000, touchedAt = 11800)
        assertTrue(words.shown)
        words.pushed(13000)
        words.page("next", 0, 40000, touchedAt = 13000)
        assertTrue(words.shown)
    }

    @Test fun aPercentHasOneWidth() {
        assertEquals("Downloading 00%", widest("Downloading 5%"))
        assertEquals(widest("Downloading 5%"), widest("Downloading 47%"))
        assertEquals("Download video", widest("Download video"))
    }
}
