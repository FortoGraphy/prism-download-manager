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
    fun detectsDuplicateUrlsAcrossDownloadSources() {
        val activeUrls = listOf(
            "https://example.com/engine.zip",
            "http://example.com/system.apk"
        )
        assertEquals(true, isDuplicateActiveDownload(" https://example.com/engine.zip ", activeUrls))
        assertEquals(true, isDuplicateActiveDownload("http://example.com/system.apk", activeUrls))
        assertEquals(false, isDuplicateActiveDownload("https://example.com/new.zip", activeUrls))
        assertEquals(false, isDuplicateActiveDownload("ftp://example.com/file", activeUrls))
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

    @Test
    fun choosesCollisionFreeNamesAndPreservesCompoundExtensions() {
        val unavailable = setOf("archive.tar.gz", "archive.tar (1).gz", "archive.tar (2).gz")
        val selected = uniqueDownloadFileName("archive.tar.gz") { it in unavailable }
        assertEquals("archive.tar (3).gz", selected)
    }

    @Test
    fun keepsAvailableNameAndAddsSuffixForExtensionlessFiles() {
        assertEquals("report", uniqueDownloadFileName("report") { false })
        assertEquals("report (1)", uniqueDownloadFileName("report") { it == "report" })
    }

    @Test
    fun sanitizesFilenameBeforeCheckingCollisions() {
        assertEquals("bad_name_ (1).zip", uniqueDownloadFileName("bad:name?.zip") { it == "bad_name_.zip" })
    }



    @Test
    fun transferIdsArePositiveAndMonotonicallyUnique() {
        val ids = (1..1_000).map { DownloadTransferIds.next() }
        assertEquals(true, ids.all { it > 0L })
        assertEquals(1_000, ids.toSet().size)
        assertEquals(true, ids.zipWithNext().all { (left, right) -> right > left })
    }

    @Test
    fun filenameReservationPreventsConcurrentBackendsFromChoosingSameName() {
        DownloadNameAllocationLock.reserve("shared.zip")
        try {
            assertEquals(
                "shared (1).zip",
                uniqueDownloadFileName("shared.zip") { DownloadNameAllocationLock.isReserved(it) }
            )
        } finally {
            DownloadNameAllocationLock.release("shared.zip")
        }
        assertEquals(
            "shared.zip",
            uniqueDownloadFileName("shared.zip") { DownloadNameAllocationLock.isReserved(it) }
        )
    }

    @Test
    fun storageCheckSupportsLargeFilesWithoutIntegerOverflow() {
        val twoAndAHalfGiB = 2_684_354_560L
        assertEquals(true, hasSufficientDownloadSpace(twoAndAHalfGiB, twoAndAHalfGiB))
        assertEquals(false, hasSufficientDownloadSpace(twoAndAHalfGiB - 1L, twoAndAHalfGiB))
        assertEquals(false, hasSufficientDownloadSpace(Long.MAX_VALUE, -1L))
    }
}
