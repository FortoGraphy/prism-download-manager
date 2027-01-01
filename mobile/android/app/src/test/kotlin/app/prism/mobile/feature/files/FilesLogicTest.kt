package app.prism.mobile.feature.files

import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.MediaFile
import app.prism.mobile.core.ffi.MediaFileKind
import java.io.File
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** What Files shows and offers, without a phone. */
class FilesLogicTest {
    @get:Rule val tmp = TemporaryFolder()

    private val cs = Locale.forLanguageTag("cs")
    private val order = listOf("all", "video", "music", "images", "documents", "compressed", "other")

    private fun file(name: String, category: String = "other", size: Int = 1, at: Long = 0, item: String? = null, folder: String = "", title: String? = null, isFolder: Boolean = false) =
        LibraryFile("/d/$folder/$name", name, folder, size.toULong(), at, category, item, isFolder, title, null, null, "file", "type-other")

    private fun List<LibraryFile>.names() = map { it.name }

    // ----- order, search, categories ------------------------------------------------------------

    @Test fun picturesAreTilesOnlyInTheGrid() {
        val all = listOf(file("a.mp4", "video", at = 1), file("b.pdf", "documents", at = 3), file("c.jpg", "images", at = 2))
        val grid = arrange(all, order, null, "", FileSort.Newest, true, cs)
        assertEquals(listOf("c.jpg", "a.mp4"), grid.tiles.names())
        assertEquals(listOf("b.pdf"), grid.rows.names())
        assertEquals(listOf("c.jpg", "a.mp4", "b.pdf"), grid.all.names())
        val list = arrange(all, order, null, "", FileSort.Newest, false, cs)
        assertTrue(list.tiles.isEmpty())
        assertEquals(listOf("b.pdf", "c.jpg", "a.mp4"), list.rows.names())
    }

    @Test fun categoriesStandAsInTheAppAndUnknownOnesLast() {
        val all = listOf(file("x", "mine"), file("a.zip", "compressed"), file("a.mp3", "music"), file("b.mp3", "music"), file("v.mp4", "video"))
        val s = arrange(all, order, "music", "", FileSort.Name, false, cs)
        assertEquals(listOf("video" to 1, "music" to 2, "compressed" to 1, "mine" to 1), s.categories)
        assertEquals(listOf("a.mp3", "b.mp3"), s.rows.names())
        assertEquals(5, s.total)
    }

    /** "Video 1" over "0 files, no file matches": the numbers were of all files, not of what was found. */
    @Test fun categoriesCountWhatWasFound() {
        val all = listOf(file("Ranní vlak.mp3", "music"), file("Večer.mp3", "music"), file("Vlak.mp4", "video"), file("a.zip", "compressed"))
        val s = arrange(all, order, null, "ranni", FileSort.Name, false, cs)
        assertEquals(listOf("video" to 0, "music" to 1, "compressed" to 0), s.categories)
        assertEquals(1, s.count)
        // The one that is chosen changes nothing about the numbers of the others.
        assertEquals(listOf("video" to 1, "music" to 1, "compressed" to 0), arrange(all, order, "video", "vlak", FileSort.Name, false, cs).categories)
        assertEquals(4, s.total)
    }

    @Test fun searchForgivesAccentsAndOrder() {
        val all = listOf(file("Příšerně žluťoučký kůň.mp4"), file("notes.txt", folder = "Škola/Fyzika"), file("clip.mp4", title = "Výlet na Šumavu"))
        fun find(text: String) = arrange(all, order, null, text, FileSort.Name, false, cs).rows.names()
        assertEquals(listOf("Příšerně žluťoučký kůň.mp4"), find("kun PRISERNE"))
        assertEquals(listOf("notes.txt"), find("skola"))
        assertEquals(listOf("clip.mp4"), find(" šumavu  vylet "))
        assertEquals(emptyList<String>(), find("kun xyz"))
        assertEquals(3, find("   ").size)
    }

    @Test fun receivedFilesHaveTheirOwnNames() {
        val all = listOf(file("a.jpg", item = "1", title = "Blue Beam"), file("clip.mp4", item = "2", title = "A film"))
        assertEquals(listOf("a.jpg", "A film"), named(all, setOf("1")).map { it.shownName })
    }

    @Test fun sortsByCzechLetters() {
        val all = listOf("Zebra.txt", "čáp.txt", "cihla.txt", "Dům.txt", "chata.txt", "hora.txt").map { file(it) }
        assertEquals(listOf("cihla.txt", "čáp.txt", "Dům.txt", "hora.txt", "chata.txt", "Zebra.txt"), arrange(all, order, null, "", FileSort.Name, false, cs).rows.names())
    }

    @Test fun sortsBySizeAndTime() {
        val all = listOf(file("a", size = 5, at = 9), file("b", size = 50, at = 1), file("c", size = 7, at = 5))
        assertEquals(listOf("b", "c", "a"), arrange(all, order, null, "", FileSort.Largest, false, cs).rows.names())
        assertEquals(listOf("a", "c", "b"), arrange(all, order, null, "", FileSort.Newest, false, cs).rows.names())
    }

    @Test fun thousandsOfFilesAreQuick() {
        val all = List(5000) { file("Soubor číslo ${it * 7919 % 5000}.mp4", "video", it, it.toLong()) }
        arrange(all, order, null, "cislo", FileSort.Name, true, cs)
        val began = System.nanoTime()
        assertEquals(5000, arrange(all, order, null, "cislo", FileSort.Name, true, cs).count)
        val ms = (System.nanoTime() - began) / 1_000_000
        assertTrue("$ms ms", ms < 1500)
    }

    // ----- the menu -----------------------------------------------------------------------------

    private fun acts(vararg f: LibraryFile, send: Boolean = true, hidden: Boolean = false, zip: Boolean = false) = fileActs(f.toList(), send, hidden, zip)

    @Test fun offersOnlyWhatMakesSense() {
        assertEquals(emptyList<FileAct>(), acts())
        val video = acts(file("a.mp4", item = "1"), hidden = true)
        assertEquals(
            listOf(FileAct.Open, FileAct.OpenIn, FileAct.Share, FileAct.Send, FileAct.Gallery, FileAct.Convert, FileAct.Shrink, FileAct.Zip, FileAct.Rename, FileAct.Move, FileAct.Download, FileAct.Delete), video,
        )
        val text = acts(file("a.txt"), hidden = true)
        for (a in listOf(FileAct.Gallery, FileAct.Convert, FileAct.Shrink, FileAct.Extract, FileAct.Download)) assertFalse("$a", a in text)
        assertTrue(FileAct.Extract in acts(file("a.zip", item = "1"), zip = true))
        assertFalse("Prism Send isn't in this version", FileAct.Send in acts(file("a.mp4"), send = false))
        assertFalse("the Gallery shows it already", FileAct.Gallery in acts(file("a.mp4"), hidden = false))
    }

    @Test fun aFolderIsNoVideo() {
        val folder = acts(file("Season 1.mp4", isFolder = true))
        assertTrue(FileAct.Open in folder)
        for (a in listOf(FileAct.OpenIn, FileAct.Convert, FileAct.Shrink)) assertFalse("$a", a in folder)
    }

    @Test fun manyFilesHaveCommonActions() {
        val same = acts(file("a.mp4", item = "1"), file("b.mkv"))
        assertTrue(FileAct.Convert in same && FileAct.Shrink in same)
        for (a in listOf(FileAct.Open, FileAct.OpenIn, FileAct.Rename, FileAct.Download)) assertFalse("$a", a in same)
        val mixed = acts(file("a.mp4"), file("b.jpg"))
        assertFalse("no format is common to them", FileAct.Convert in mixed)
        assertTrue(FileAct.Shrink in mixed)
        assertFalse(FileAct.Shrink in acts(file("a.mp4"), file("b.pdf")))
    }

    @Test fun routesCarryFewFilesInThemselves() {
        val few = listOf("/d/a b.mp4", "/d/#1.txt")
        assertEquals(few, Handful.get(Handful.put(few)))
        val many = List(500) { "/d/$it" }
        val key = Handful.put(many)
        assertTrue(key.length < 10)
        assertEquals(many, Handful.get(key))
        assertEquals("after the end of the process", emptyList<String>(), Handful.get("#9999"))
        assertEquals(emptyList<String>(), Handful.get(null))
    }

    // ----- names and moving ---------------------------------------------------------------------

    @Test fun endingsStayWhenRenaming() {
        assertEquals(".mp4", ending("video.mp4"))
        assertEquals(".tar.gz", ending("backup.tar.gz"))
        assertEquals("", ending("README"))
        assertEquals("", ending(".nomedia"))
        assertEquals("", ending("Mr. Robinson and his friends"))
        assertEquals("", ending("file."  + "a".repeat(20)))
    }

    // ----- archives -------------------------------------------------------------------------------

    @Test fun aZipSaysWhatIsInside() {
        val f = tmp.newFile("a.zip")
        ZipOutputStream(f.outputStream()).use { z ->
            z.setComment("a note at the end")
            for (n in listOf("Fotky/", "Fotky/Pláž.jpg", "čti mě.txt")) {
                z.putNextEntry(ZipEntry(n))
                if (!n.endsWith("/")) z.write(ByteArray(1000))
                z.closeEntry()
            }
        }
        val l = zipList(f, 100)!!
        assertEquals(listOf("Fotky/Pláž.jpg", "čti mě.txt"), l.map { it.name })
        assertEquals(listOf(1000L, 1000L), l.map { it.size })
        assertFalse(l.any { it.locked })
        assertEquals(1, zipList(f, 1)!!.size)
        // The mark of a password is in the list as well: bit 0 of the flags.
        val bytes = f.readBytes()
        val at = (0 until bytes.size - 4).first { bytes[it] == 'P'.code.toByte() && bytes[it + 1] == 'K'.code.toByte() && bytes[it + 2].toInt() == 1 && bytes[it + 3].toInt() == 2 }
        bytes[at + 8] = (bytes[at + 8].toInt() or 1).toByte()
        val dir = bytes.copyOf()
        f.writeBytes(dir)
        // The folder comes first and is not listed, so the first file has no mark.
        assertFalse(zipList(f, 100)!!.any { it.locked })
        val second = (at + 4 until bytes.size - 4).first { bytes[it] == 'P'.code.toByte() && bytes[it + 1] == 'K'.code.toByte() && bytes[it + 2].toInt() == 1 && bytes[it + 3].toInt() == 2 }
        bytes[second + 8] = (bytes[second + 8].toInt() or 1).toByte()
        f.writeBytes(bytes)
        assertEquals(listOf(true, false), zipList(f, 100)!!.map { it.locked })
    }

    @Test fun halfAZipHasNoList() {
        val f = tmp.newFile("half.zip")
        ZipOutputStream(f.outputStream()).use { z -> z.putNextEntry(ZipEntry("a")); z.write(ByteArray(5000) { (it * 31).toByte() }) }
        f.writeBytes(f.readBytes().copyOf(300))
        assertNull(zipList(f, 100))
        f.writeBytes(ByteArray(0))
        assertNull(zipList(f, 100))
    }

    @Test fun theCoreIsAskedOnlyForWhatItLists() {
        for (n in listOf("a.zip", "b.7z", "d.RAR", "d.part1.rar", "d.r00", "a.z01", "a.zip.001", "b.7z.002")) assertTrue(n, listed(n))
        for (n in listOf("a.tar.gz", "a.tar", "a.7z.txt", "zip", "a.001", "a.gz")) assertFalse(n, listed(n))
    }

    @Test fun anArchiveOpensInPrism() {
        for (n in listOf("a.zip", "b.7z", "c.tar.gz", "d.rar")) assertTrue(n, FileAct.Extract in acts(file(n)))
        assertFalse(FileAct.Extract in acts(file("photos.zip", isFolder = true)))
        assertFalse(FileAct.Extract in acts(file("a.txt")))
    }

    @Test fun smallPartsOfTheBarAreStillSeen() {
        val s = shares(listOf(1000.0, 1.0, 0.0))
        assertEquals(1f, s.sum(), 0.001f)
        assertTrue(s[1] >= 0.019f)
        assertEquals(0f, s[2])
        assertEquals(listOf(0f, 0f), shares(listOf(0.0, 0.0)))
    }

    @Test fun formatsCommonToAll() {
        fun media(vararg t: String) = MediaFile("/a", "a", 1uL, MediaFileKind.VIDEO, null, null, null, t.toList(), null, "")
        assertEquals(listOf("mp4", "mp3", "webm"), targetsOf(listOf(media("webm", "mp3", "gif", "mp4"), media("mp4", "webm", "mp3")), 60.0))
        assertEquals(emptyList<String>(), targetsOf(emptyList(), 60.0))
        assertEquals(emptyList<String>(), targetsOf(listOf(media("mp3"), media("jpg")), 60.0))
    }

    /** One video has the picker of the part; several go whole, and a long one would only fail. */
    @Test fun thePartChosenLastWaitsForTheSameVideo() {
        fun film(path: String, length: Double?) = MediaFile(path, "a", 1uL, MediaFileKind.VIDEO, null, null, length, listOf("mp4", "gif"), null, "")
        LastPart.set(film("/a", 7200.0), Part(3600.0, 3644.0))
        assertEquals(Part(3600.0, 3644.0), LastPart.of(film("/a", 7200.0)))
        assertEquals("another video of that name", null, LastPart.of(film("/a", 7100.0)))
        assertEquals(null, LastPart.of(film("/b", 7200.0)))
        assertEquals(null, LastPart.of(null))
    }

    @Test fun severalVideosBecomeGifsOnlyWhenAllAreShort() {
        fun media(length: Double?) = MediaFile("/a", "a", 1uL, MediaFileKind.VIDEO, null, null, length, listOf("mp4", "gif"), null, "")
        assertEquals(listOf("mp4", "gif"), targetsOf(listOf(media(3600.0)), 60.0))
        assertEquals(listOf("mp4", "gif"), targetsOf(listOf(media(30.0), media(60.0)), 60.0))
        assertEquals(listOf("mp4"), targetsOf(listOf(media(30.0), media(61.0)), 60.0))
        // One that doesn't say how long it is may have hours; alone, its beginning is taken.
        assertEquals(listOf("mp4"), targetsOf(listOf(media(30.0), media(null)), 60.0))
        assertEquals(listOf("mp4"), targetsOf(listOf(media(30.0), media(0.0)), 60.0))
        assertEquals(listOf("mp4", "gif"), targetsOf(listOf(media(null)), 60.0))
    }

    /** "This can't be converted" isn't why: alone each of them can be. */
    @Test fun whySeveralFilesHaveNoFormatTogether() {
        fun media(length: Double?, vararg t: String) = MediaFile("/a", "a", 1uL, MediaFileKind.VIDEO, null, null, length, t.toList(), null, "")
        val gifs = listOf(media(20.0, "mp4", "gif"), media(80.0, "webm", "gif"))
        assertEquals(emptyList<String>(), targetsOf(gifs, 60.0))
        assertTrue(whyNone(gifs), whyNone(gifs).startsWith("The only format they share is GIF"))
        assertTrue(whyNone(listOf(media(20.0, "mp4"), media(20.0, "jpg"))).startsWith("These files can't all become the same format"))
        assertEquals("Prism can't convert this file.", whyNone(listOf(media(20.0))))
        assertEquals("Prism can't convert this file.", whyNone(emptyList()))
    }

    @Test fun kindsByName() {
        assertEquals(FileKind.Video, kindOf("A.MKV"))
        assertEquals(FileKind.Music, kindOf("a.b.opus"))
        assertEquals(FileKind.Picture, kindOf("a.heic"))
        assertEquals(FileKind.Archive, kindOf("a.tar.gz"))
        assertEquals(FileKind.App, kindOf("prism.apk"))
        assertEquals(FileKind.Other, kindOf("mp4"))
    }

    @Test fun theFirstScreenKeepsTheOrder() {
        fun f(name: String, type: String) = file(name, category = type)
        val all = listOf(f("a.txt", "documents"), f("b.mp4", "video"), f("c.mp4", "video"), f("d.mp4", "video"), f("e.txt", "documents"), f("f.png", "images"))
        assertEquals(listOf("a.txt" to false, "b.mp4" to true, "c.mp4" to true, "d.mp4" to false, "e.txt" to false, "f.png" to false), front(all, true).map { it.first.name to it.second })
        assertEquals(all, front(all, false).map { it.first })
    }
}
