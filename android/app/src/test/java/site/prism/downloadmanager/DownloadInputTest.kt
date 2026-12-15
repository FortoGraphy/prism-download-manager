package site.prism.downloadmanager

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DownloadInputTest {
    @Test
    fun acceptsHttpAndHttpsUrls() {
        assertEquals("https://example.com/file.zip", validateDownloadUrl(" https://example.com/file.zip "))
        assertEquals("http://example.com/file", validateDownloadUrl("http://example.com/file"))
    }

    @Test
    fun rejectsUnsupportedOrMalformedUrls() {
        assertNull(validateDownloadUrl(""))
        assertNull(validateDownloadUrl("   "))
        assertNull(validateDownloadUrl("ftp://example.com/file"))
        assertNull(validateDownloadUrl("file:///sdcard/file.zip"))
        assertNull(validateDownloadUrl("https:///missing-host"))
        assertNull(validateDownloadUrl("https://example.com/a file.zip"))
    }

    @Test
    fun stripsPathTraversalAndUnsafeFilenameCharacters() {
        assertEquals("payload.zip", sanitizeDownloadFileName("../../payload.zip"))
        assertEquals("bad_name_.zip", sanitizeDownloadFileName("C:\\temp\\bad:name?.zip"))
    }

    @Test
    fun suppliesFallbackForEmptyFilename() {
        assertEquals("download", sanitizeDownloadFileName("../../"))
    }
}
