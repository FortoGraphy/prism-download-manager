package app.prism.mobile.feature.files

import app.prism.mobile.components.Messages
import app.prism.mobile.core.ffi.CategorySize
import app.prism.mobile.core.ffi.LibraryFile
import app.prism.mobile.core.ffi.Storage
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Deleted files can come back for a while, and nothing gets lost by a tap. */
class FileBinTest {
    private val deleted = ArrayList<List<String>>()
    private var closed = 0

    private fun file(name: String, size: Int = 10, category: String = "video", item: String? = null, folder: Boolean = false) =
        LibraryFile("/files/$name", name, "", size.toULong(), 0, category, item, folder, null, null, null, "file", "type-other")

    private fun TestScope.bin() = FileBin(backgroundScope) { l -> deleted += l.map { it.name } }

    private fun FileBin.names(vararg files: LibraryFile) = without(files.toList()).map { it.name }

    @Test fun deletedAndBack() = runTest {
        val bin = bin()
        val turn = bin.put(listOf(file("a")), 8000)
        assertEquals("every list is without it at once", listOf("b"), bin.names(file("a"), file("b")))
        advanceTimeBy(7900)
        assertTrue("but it is still in the phone", deleted.isEmpty())
        assertTrue(bin.undo(turn))
        assertEquals(listOf("a", "b"), bin.names(file("a"), file("b")))
        advanceTimeBy(60_000)
        assertTrue("and stays there", deleted.isEmpty())
        assertNull(bin.finish())
        assertFalse(bin.undo(turn))
    }

    @Test fun afterAWhileItIsGone() = runTest {
        val bin = bin()
        val turn = bin.put(listOf(file("a"), file("b")), 8000) { closed++ }
        advanceTimeBy(8001)
        assertEquals(listOf(listOf("a", "b")), deleted)
        assertEquals("nobody offers Undo any more", 1, closed)
        assertTrue(bin.files.value.isEmpty())
        assertFalse("too late", bin.undo(turn))
    }

    /** The same file downloaded again waits until the old one is really gone. */
    @Test fun somethingNewWaitsForTheDeleting() = runTest {
        val bin = FileBin(backgroundScope) { l ->
            delay(500)
            deleted += l.map { it.name }
        }
        bin.settle()
        bin.put(listOf(file("a")), 8000)
        bin.settle()
        assertEquals(listOf(listOf("a")), deleted)
        assertTrue(bin.files.value.isEmpty())
    }

    /** The first can't come back any more, the second one still can. */
    @Test fun theNextDeletingEndsTheOneBefore() = runTest {
        val bin = bin()
        val first = bin.put(listOf(file("a")), 8000) { closed++ }
        advanceTimeBy(5000)
        val second = bin.put(listOf(file("b")), 8000)
        runCurrent()
        assertEquals(listOf(listOf("a")), deleted)
        assertEquals(1, closed)
        assertFalse("the old button must not bring back the new one", bin.undo(first))
        advanceTimeBy(5000)
        assertEquals("the time of the first says nothing about the second", listOf(listOf("a")), deleted)
        assertTrue(bin.has("/files/b"))
        assertTrue(bin.undo(second))
        assertFalse(bin.has("/files/b"))
        advanceTimeBy(60_000)
        assertEquals(listOf(listOf("a")), deleted)
    }

    /** Prism leaves the screen: it is done then and there, once. */
    @Test fun leavingEndsIt() = runTest {
        val bin = bin()
        bin.put(listOf(file("a")), 8000)
        bin.finish()!!.join()
        assertEquals(listOf(listOf("a")), deleted)
        assertNull(bin.finish())
        bin.put(listOf(file("b")), 8000)
        assertNull("an older offer has nothing to say about what is deleted later", bin.finish(1))
        assertEquals(listOf(listOf("a")), deleted)
    }

    /** While it is being deleted it doesn't come back into a list either; what can't be deleted does after it. */
    @Test fun itStaysHiddenWhileItIsDeleted() = runTest {
        var told = 0
        val bin = FileBin(backgroundScope, { told++ }) { delay(300) }
        bin.put(listOf(file("a")), 8000)
        val work = bin.finish()!!
        advanceTimeBy(200)
        assertTrue(bin.has("/files/a"))
        work.join()
        assertFalse(bin.has("/files/a"))
        assertEquals("the lists heard of both", 2, told)
    }

    @Test fun whatLiesInADeletedFolderIsHiddenToo() = runTest {
        val bin = bin()
        bin.put(listOf(file("Film", folder = true)), 8000)
        assertTrue(bin.has("/files/Film/part/a.mp4"))
        assertFalse(bin.has("/files/Film 2/a.mp4"))
        assertEquals(listOf("Film 2"), bin.names(file("Film", folder = true), file("Film/a.mp4"), file("Film 2", folder = true)))
    }

    @Test fun theRoomIsAsIfTheyWereGone() {
        val all = Storage(100uL, 35uL, listOf(CategorySize("video", 2u, 30uL), CategorySize("music", 1u, 5uL)), 0uL, 0uL, 0uL)
        val less = all.without(listOf(file("a", 10), file("b", 5, "music")))
        assertEquals(20uL, less.usedByPrism)
        assertEquals(115uL, less.free)
        assertEquals(listOf(CategorySize("video", 1u, 20uL)), less.categories)
        // Bigger than what is known: never under nothing.
        assertEquals(0uL, all.without(listOf(file("a", 99))).usedByPrism)
    }

    /** Deleted or renamed, and then the same name comes once more: that is a new file, not the old one. */
    @Test fun aNameThatIsThereAgainIsANewFile() {
        val changes = mapOf("/a.jpg" to null, "/b.jpg" to "/c.jpg", "/c.jpg" to "/d.jpg", "/e.jpg" to "/E.jpg")
        fun now(path: String, vararg there: String) = follow(path, changes) { it in there }
        assertNull(now("/a.jpg"))
        assertEquals("/a.jpg", now("/a.jpg", "/a.jpg"))
        assertEquals("/d.jpg", now("/b.jpg", "/d.jpg"))
        assertEquals("/b.jpg", now("/b.jpg", "/b.jpg", "/d.jpg"))
        assertEquals("/x.jpg", now("/x.jpg"))
        // A storage that doesn't tell small letters from capitals finds the old spelling too.
        assertEquals("/E.jpg", now("/e.jpg", "/e.jpg", "/E.jpg"))
    }

    /** Putting the offer away means no; the button itself and the end of its time don't. */
    @Test fun theOffer() {
        val messages = Messages()
        var refused = 0
        var back = 0
        val first = messages.offer("Deleted", { refused++ }) { back++ }
        messages.dismiss(first)
        first.onAction!!()
        assertEquals(listOf(0, 1), listOf(refused, back))
        val second = messages.offer("Deleted", { refused++ }) { back++ }
        messages.putAway(first)
        assertNotNull("the older one can't close it", messages.current)
        messages.putAway(second)
        assertNull(messages.current)
        assertEquals(listOf(1, 1), listOf(refused, back))
    }
}
