package app.prism.mobile

import android.app.ApplicationExitInfo
import app.prism.mobile.feature.downloads.startsByItself
import app.prism.mobile.i18n.I18n
import app.prism.mobile.i18n.t
import app.prism.mobile.service.End
import app.prism.mobile.service.endOf
import app.prism.mobile.service.endedByPhone
import app.prism.mobile.service.withoutNames
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StopsTest {
    @Test fun whoEndedIt() {
        val phone = listOf(ApplicationExitInfo.REASON_LOW_MEMORY, ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE, ApplicationExitInfo.REASON_FREEZER, ApplicationExitInfo.REASON_OTHER)
        for (r in phone) assertEquals("$r", End.Phone, endOf(r, 0))
        assertEquals("killed", End.Phone, endOf(ApplicationExitInfo.REASON_SIGNALED, 9))
        assertEquals("a fault in a library", End.Prism, endOf(ApplicationExitInfo.REASON_SIGNALED, 11))
        for (r in listOf(ApplicationExitInfo.REASON_CRASH, ApplicationExitInfo.REASON_CRASH_NATIVE, ApplicationExitInfo.REASON_ANR, ApplicationExitInfo.REASON_EXIT_SELF)) assertEquals("$r", End.Prism, endOf(r, 0))
        for (r in listOf(ApplicationExitInfo.REASON_USER_REQUESTED, ApplicationExitInfo.REASON_USER_STOPPED)) assertEquals("$r", End.User, endOf(r, 0))
        assertEquals(End.Update, endOf(ApplicationExitInfo.REASON_PACKAGE_UPDATED, 0))
        assertEquals("a reason of a newer Android", End.Unknown, endOf(99, 0))
    }

    private val hour = 3_600_000L
    private val now = 1_800_000_000_000L

    private fun ended(end: End = End.Phone, ago: Long = hour, booted: Long = now - 24 * hour, updated: Long = now - 48 * hour) = endedByPhone(end, now - ago, now, booted, updated)

    @Test fun whenItIsWorthAWord() {
        assertTrue(ended())
        for (e in End.entries - End.Phone) assertFalse("$e", ended(e))
        assertFalse("the system had started it again at once", ended(ago = 5_000))
        assertTrue(ended(ago = 60_000))
        assertFalse("the phone was turned off", ended(booted = now - hour / 2))
        assertFalse("an update came just then", ended(updated = now - hour + 2_000))
        assertFalse(ended(updated = now - hour - 2_000))
        assertTrue("updated later", ended(updated = now - hour / 2))
    }

    @Test fun aCrashTellsNothingOfTheUser() {
        val said = withoutNames("main: java.lang.IllegalArgumentException: Key \"https://example.com/secret/film.mp4\" was already used\n\tat app.prism.mobile.Nav.open(Nav.kt:12)\nopen /storage/emulated/0/Download/Holiday 2026.mp4: denied magnet:?xt=urn:btih:abc")
        for (word in listOf("example.com", "film.mp4", "Holiday", "btih")) assertFalse(word, word in said)
        assertTrue(said, "at app.prism.mobile.Nav.open(Nav.kt:12)" in said && "was already used" in said)
    }

    /** The makers with a switch of their own, each with a sentence in every language. */
    @Test fun wherePhonesHaveTheirSwitch() {
        for (maker in listOf("Xiaomi", "OPPO", "realme", "OnePlus", "HUAWEI", "HONOR")) {
            val key = startsByItself(maker)!!
            for (l in I18n.LANGUAGES - "en") {
                I18n.use(TestTexts.load(l), TestTexts.load("en"))
                assertNotEquals("$maker $l", key, t(key))
            }
        }
        for (maker in listOf("samsung", "Google", "vivo", "motorola", "")) assertNull(maker, startsByItself(maker))
    }
}
