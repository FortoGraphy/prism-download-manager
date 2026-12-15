package site.prism.downloadmanager

import org.junit.Assert.assertEquals
import org.junit.Test

class DownloadSettingsTest {
    @Test
    fun acceptsSupportedConcurrencyValues() {
        listOf(1, 2, 3, 5).forEach { value ->
            assertEquals(value, DownloadSettings.normalizeConcurrency(value))
        }
    }

    @Test
    fun fallsBackToOneForUnsupportedValues() {
        listOf(-1, 0, 4, 6, 100).forEach { value ->
            assertEquals(1, DownloadSettings.normalizeConcurrency(value))
        }
    }
}
