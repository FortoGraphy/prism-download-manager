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
        assertNull(validateDownloadUrl("https://example.com:0/file.zip"))
        assertNull(validateDownloadUrl("https://example.com:65536/file.zip"))
        assertNull(validateDownloadUrl("https://example.com:/file.zip"))
    }

    @Test
    fun stripsPathTraversalAndUnsafeFilenameCharacters() {
        assertEquals("payload.zip", sanitizeDownloadFileName("../../payload.zip"))
        assertEquals("bad_name_.zip", sanitizeDownloadFileName("C:\\temp\\bad:name?.zip"))
    }

    @Test
    fun parsesQuotedContentDispositionFilename() {
        assertEquals("report final.pdf", fileNameFromContentDisposition("attachment; filename=\"report final.pdf\""))
    }

    @Test
    fun prefersUtf8ExtendedFilenameAndSanitizesIt() {
        assertEquals("café report.pdf", fileNameFromContentDisposition("attachment; filename=old.pdf; filename*=UTF-8''caf%C3%A9%20report.pdf"))
    }

    @Test
    fun rejectsEmptyContentDispositionFilename() {
        assertNull(fileNameFromContentDisposition("attachment; filename=\"\""))
        assertNull(fileNameFromContentDisposition(null))
    }

    @Test
    fun acceptsOnlySafeRelativeDownloadFolders() {
        assertEquals("", sanitizeDownloadSubfolder(""))
        assertEquals("Movies/Anime", sanitizeDownloadSubfolder("Movies/Anime"))
        assertNull(sanitizeDownloadSubfolder("../private"))
        assertNull(sanitizeDownloadSubfolder("/storage/emulated/0"))
        assertNull(sanitizeDownloadSubfolder("C:/Downloads"))
        assertNull(sanitizeDownloadSubfolder("Movies//Anime"))
    }

    @Test
    fun suppliesFallbackForEmptyFilename() {
        assertEquals("download", sanitizeDownloadFileName("../../"))
    }
}
