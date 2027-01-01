package app.prism.mobile

import android.app.Notification
import android.content.Intent
import android.os.Build
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import app.prism.mobile.core.Folders
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.service.Notices
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** The app starts, its core runs, every tab opens, and a file really downloads over HTTPS. */
@RunWith(AndroidJUnit4::class)
class SmokeTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism

    @Before fun open() {
        val i = app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK)
        app.startActivity(i)
        assertNotNull("the first screen", device.wait(Until.findObject(By.res("home")), 15_000))
    }

    @Test fun coreStarts() = runBlocking {
        val phase = withTimeout(20_000) { app.store.phase.first { it != Phase.Starting } }
        assertEquals(Phase.Ready, phase)
    }

    @Test fun tabsAndSheetsOpen() {
        for (tag in listOf("tab.files", "tab.browser", "tab.send", "tab.downloads")) {
            device.wait(Until.findObject(By.res(tag)), 5_000).click()
            device.waitForIdle()
        }
        device.findObject(By.res("add")).click()
        assertNotNull("the sheet", device.wait(Until.findObject(By.res("add.url")), 5_000))
        device.pressBack()
        assertTrue("back closes the sheet", device.wait(Until.gone(By.res("add.url")), 5_000))
        assertNotNull(device.findObject(By.res("home")))
    }

    @SdkSuppress(minSdkVersion = 36)
    @Test fun progressCanBeALiveUpdate() {
        val now = Notices.Now("file.zip", "42% · 5 MB/s", "42%", 0.42f, true)
        val live = app.notices.progress(now, live = true)
        assertEquals("android.app.Notification\$ProgressStyle", live.extras.getString(Notification.EXTRA_TEMPLATE))
        assertTrue(live.extras.getBoolean("android.requestPromotedOngoing"))
        assertTrue(live.flags and Notification.FLAG_ONGOING_EVENT != 0)
        assertFalse(app.notices.progress(now, live = false).extras.getBoolean("android.requestPromotedOngoing"))
        // 16.0 has only the interface of live updates and older conditions (coloured); they
        // work from 16 QPR1, where the system itself can say whether ours is right.
        assumeTrue(Build.VERSION.SDK_INT_FULL >= 36_00_001)
        assertTrue(live.hasPromotableCharacteristics())
    }

    /** Torrents need a home folder that an app doesn't have by itself (see `PrismNative`). */
    @Test fun torrentsStart() = runBlocking {
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
        val file = File(app.cacheDir, "smoke.torrent")
        val pieces = "d5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi6e4:pathl5:b.txteee4:name5:smoke12:piece lengthi16384e6:pieces20:${"x".repeat(20)}e"
        file.writeText("d4:info${pieces}e")
        try {
            val found = withTimeout(60_000) { app.core.call { it.torrentOpen(file.path) } }
            assertEquals("smoke", found.name)
            assertEquals(2, found.files.size)
        } finally {
            file.delete()
        }
    }

    @Test fun downloadsOverHttps() = runBlocking {
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
        // A small public file; the certificate goes through the system's check.
        val url = InstrumentationRegistry.getArguments().getString("url") ?: "https://raw.githubusercontent.com/google/fonts/main/ofl/inter/OFL.txt"
        // As every way into the list does; without the permission it would wait for an answer here.
        if (!Folders.needsPermission(app)) app.asks.storage()
        app.core.call { it.share(url, null) }
        val item = withTimeout(60_000) {
            app.store.items.first { l -> l.all.any { it.url == url && (it.status == Status.COMPLETED || it.status == Status.FAILED) } }.all.first { it.url == url }
        }
        assertEquals(item.errorDetail ?: item.error?.key ?: "", Status.COMPLETED, item.status)
        assertTrue(File(item.path).length() > 0)
        assertTrue("in the public folder", !Folders.canWrite(Folders.public) || item.path.startsWith(Folders.public.path))
    }
}
