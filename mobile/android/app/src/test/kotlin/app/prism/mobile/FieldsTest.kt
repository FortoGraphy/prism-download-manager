package app.prism.mobile

import app.prism.mobile.components.ended
import org.junit.Assert.assertEquals
import org.junit.Test

/** Enter in a field of one line, from keyboards that write it as a new line. */
class FieldsTest {
    @Test
    fun onlyALoneNewLineEndsTheWriting() {
        val link = "https://example.com/a.zip"
        assertEquals(true, ended(link, link + "\n"))
        assertEquals(true, ended(link, "\n" + link))
        assertEquals(true, ended(link, link.replaceFirst("com", "co\nm")))
        assertEquals(true, ended("a\nb", "a\n\nb"))
        assertEquals(true, ended("", "\n"))
    }

    @Test
    fun pastedLinesAreLinks() {
        val link = "https://example.com/a.zip"
        assertEquals(false, ended("", link + "\n"))
        assertEquals(false, ended("", link + "\n" + link))
        assertEquals(false, ended(link, link + "\n" + link))
        assertEquals(false, ended(link, link + "x"))
        assertEquals(false, ended(link + "\n", link))
        assertEquals(false, ended(link, "\n"))
        assertEquals(false, ended(link, link))
    }
}
