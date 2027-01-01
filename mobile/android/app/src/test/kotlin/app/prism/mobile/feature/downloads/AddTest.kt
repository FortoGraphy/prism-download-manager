package app.prism.mobile.feature.downloads

import app.prism.mobile.core.ffi.Quality
import app.prism.mobile.core.ffi.Start
import app.prism.mobile.core.ffi.SubtitleOffer
import app.prism.mobile.core.ffi.WebSession
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AddTest {
    private fun quality(id: String, audio: Boolean = false, format: String? = null) = Quality(id, audio, id, "", null, null, false, null, format, null, "{}")
    private val many = (1..9).map { quality("v$it") } + quality("webm", true, "webm") + quality("m4a", true, "m4a")

    @Test
    fun a_pattern_shows_its_first_and_last_addresses() {
        assertEquals(listOf("a01.jpg", "a02.jpg", "…", "a20.jpg"), patternExamples("a[01-20].jpg"))
        assertEquals(listOf("a1.jpg", "a2.jpg"), patternExamples("a[1-2].jpg"))
        assertEquals(emptyList<String>(), patternExamples("a[x-2].jpg"))
        assertEquals(emptyList<String>(), patternExamples("a[1-99999999999999999999].jpg"))
    }

    @Test
    fun the_picked_quality_is_always_among_the_rays() {
        assertEquals(listOf("v1", "v2", "v3", "v4", "m4a"), shownQualities(many, "v1", false).map { it.id })
        assertTrue("v6" in shownQualities(many, "v6", false).map { it.id })
        assertTrue("webm" in shownQualities(many, "webm", false).map { it.id })
        assertEquals(10, shownQualities(many, "v1", true).size)
        assertEquals(emptyList<Quality>(), shownQualities(emptyList(), null, false))
    }

    /** "Change quality": the core puts the new video in the place of the old one in one step. */
    @Test
    fun a_new_quality_says_whose_place_it_takes() {
        assertEquals("old", Choices(null, 1080, true).answer("https://example.com/v", null, Start.Now, "old").replaces)
        assertNull(Choices(null, 1080, true).answer("https://example.com/v", null, Start.Now).replaces)
    }

    /** A page for members needs to be signed in for the other quality, too. */
    @Test
    fun a_new_quality_goes_with_the_sign_in_of_the_page() {
        val session = WebSession("sid=1", null, null, false)
        assertEquals(session, Choices(null, 1080, true).answer("https://example.com/v", null, Start.Now, "old", session).session)
        assertNull(Choices(null, 1080, true).answer("https://example.com/v", null, Start.Now, "old").session)
    }

    @Test
    fun of_the_machines_subtitles_only_the_useful_ones_are_offered() {
        fun s(lang: String, auto: Boolean) = SubtitleOffer(lang, null, auto, null, null)
        assertEquals(listOf("de", "en-orig", "cs"), shownSubtitles(listOf(s("fr", true), s("en-orig", true), s("de", false), s("de", true), s("cs", true), s("en", true)), listOf("cs", "de")).map { it.lang })
    }

    /** Every time the connection comes back, once: a server that says no isn't asked again and again. */
    @Test
    fun a_link_is_read_again_when_the_connection_is_back() {
        val back = Back()
        assertFalse("it was never gone", back.reads(online = true, lost = true))
        assertFalse(back.reads(online = false, lost = true))
        assertTrue(back.reads(online = true, lost = true))
        assertFalse(back.reads(online = true, lost = false))
        assertFalse(back.reads(online = true, lost = true))
        // The answer that nothing came can also arrive only after the connection is back.
        assertFalse(back.reads(online = false, lost = false))
        assertFalse(back.reads(online = true, lost = false))
        assertTrue(back.reads(online = true, lost = true))
    }

    @Test
    fun archives_are_known_by_their_names() {
        listOf("a.zip", "A.RAR", "a.tar.gz", "a.7z.001", "a.r00", "a.tzst").forEach { assertTrue(it, isArchive(it)) }
        listOf("a.mp4", "zip", "a.zip.txt", "a.gz").forEach { assertFalse(it, isArchive(it)) }
    }

    @Test
    fun a_magnet_is_called_by_its_name() {
        assertEquals("Moje videa", torrentName("magnet:?xt=urn:btih:abc&dn=Moje%20videa&tr=x"))
        assertEquals("Magnet", torrentName("magnet:?xt=urn:btih:abc"))
        assertEquals("a", torrentName("https://example.com/x/a.torrent?k=1"))
    }

    @Test
    fun a_folder_picks_and_unpicks_what_is_in_it() {
        val tree = Tree(listOf(Leaf(0, "film/a.srt", 1), Leaf(1, "film/a.mp4", 9), Leaf(2, "b.txt", 2)))
        val top = tree.rows(emptySet())
        assertEquals(listOf("film", "b.txt"), top.map { it.name })
        assertEquals(setOf(0, 1), toggled(top[0].keys, emptySet()))
        assertEquals(setOf(2), toggled(top[0].keys, setOf(0, 1, 2)))
        assertEquals(4, tree.rows(setOf("film")).size)
    }

    /** A name in a ZIP may have 65 535 bytes: that many folders ended the app. */
    @Test
    fun a_path_without_an_end_does_not_end_the_app() {
        val deep = (0 until 40).joinToString("/") { "d$it" } + "/file.txt"
        val tree = Tree(listOf(Leaf(0, "a/".repeat(32_000) + "x.txt", 2), Leaf(1, deep, 3), Leaf(2, "b.txt", 4)))
        assertTrue("${tree.folders.size} folders", tree.folders.size < 80)
        assertTrue(tree.folders.all { it.length < 1000 })
        val all = tree.rows(tree.folders.toSet())
        assertEquals(setOf("x.txt", "file.txt", "b.txt"), all.mapNotNull { r -> r.leaf?.let { r.name } }.toSet())
        assertEquals(listOf(0, 1, 2), all.mapNotNull { it.leaf?.key }.sorted())
        assertEquals("the size is counted up", 9L, tree.rows(emptySet()).sumOf { it.size })
    }
}
