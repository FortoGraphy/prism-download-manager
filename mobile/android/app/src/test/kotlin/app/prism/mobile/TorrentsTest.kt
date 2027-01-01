package app.prism.mobile

import app.prism.mobile.core.copyUpTo
import app.prism.mobile.core.isOwn
import app.prism.mobile.core.looksLikeTorrent
import app.prism.mobile.share.Shared
import app.prism.mobile.share.textOf
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.InputStream

/** What comes from other apps: files, addresses and texts. */
class TorrentsTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun whatAnotherAppOffersIsCopiedWhole() {
        val bytes = ByteArray(200_000) { it.toByte() }
        val to = folder.newFile()
        assertTrue(bytes.inputStream().copyUpTo(to, 200_000))
        assertArrayEquals(bytes, to.readBytes())
    }

    @Test fun aStreamWithoutAnEndIsStopped() {
        var given = 0L
        val endless = object : InputStream() {
            override fun read() = 0
            override fun read(b: ByteArray, off: Int, len: Int) = len.also { given += it }
        }
        assertFalse(endless.copyUpTo(folder.newFile(), 1_000_000))
        assertTrue("$given bytes were read", given < 1_200_000)
        assertFalse("nothing", ByteArray(0).inputStream().copyUpTo(folder.newFile(), 10))
        assertEquals(10L, folder.newFile().also { assertTrue(ByteArray(10).inputStream().copyUpTo(it, 10)) }.length())
    }

    @Test fun prismsOwnFilesAreNotForOthers() {
        for (own in listOf("app.prism.mobile", "app.prism.mobile.files", "0@app.prism.mobile.files", "x@0@app.prism.mobile.files", null)) assertTrue("$own", isOwn(own, "app.prism.mobile"))
        for (other in listOf("media", "com.android.providers.downloads.documents", "app.prism.mobile@media")) assertFalse(other, isOwn(other, "app.prism.mobile"))
    }

    @Test fun aLongTextIsCutBetweenItsLinks() {
        val link = "https://example.com/a.zip"
        val taken = Shared.capped("$link\n".repeat(10_000))
        assertTrue(taken.length in 199_000..200_000)
        assertTrue(taken.lines().all { it == link })
        assertEquals(link, Shared.capped(link))
        assertEquals(200_000, Shared.capped("a".repeat(300_000)).length)
    }

    @Test fun aSavedWebPageIsNoTorrent() {
        fun holds(text: String) = folder.newFile().apply { writeText(text) }.looksLikeTorrent()
        assertTrue(holds("d4:infod4:name1:aee"))
        assertFalse(holds("<html>Sign in first</html>"))
        assertFalse(holds(""))
        // A list of links that begins with the same letter.
        assertFalse(holds("download https://example.com/a.zip"))
        assertFalse(holds("d"))
    }

    @Test fun aListOfLinksIsReadInEveryCommonEncoding() {
        val list = "Můj seznam\r\nhttps://example.com/a.zip\r\n"
        assertEquals(list, textOf(list.toByteArray()))
        assertEquals(list, textOf("\uFEFF$list".toByteArray()))
        assertEquals(list, textOf("\uFEFF$list".toByteArray(Charsets.UTF_16LE)))
        assertEquals(list, textOf("\uFEFF$list".toByteArray(Charsets.UTF_16BE)))
        assertEquals("", textOf(ByteArray(0)))
        // A picture is no text.
        assertNull(textOf(byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0, 0, 0, 13)))
    }

    /** Beside a file another app often sends only its name. */
    @Test fun aNameBesideAFileIsNoLink() {
        assertFalse(Shared.hasLink("ubuntu.torrent"))
        assertFalse(Shared.hasLink(null))
        assertTrue(Shared.hasLink("Look: https://example.com/"))
        assertTrue(Shared.hasLink("Magnet:?xt=urn:btih:00"))
    }
}
