package app.prism.mobile

import android.content.Intent
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import app.prism.mobile.core.Phase
import app.prism.mobile.core.ffi.Status
import app.prism.mobile.feature.player.LocalServer
import app.prism.mobile.feature.settings.SettingsState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.concurrent.thread

/** Settings that mean something outside of any screen really do it. */
@RunWith(AndroidJUnit4::class)
class EffectsTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val device = UiDevice.getInstance(instrumentation)
    private val app = instrumentation.targetContext.prism
    private val server = LocalServer()
    private val stamp = System.currentTimeMillis()

    private suspend fun set(path: String, value: Any?) = withContext(Dispatchers.Main) { SettingsState.of(app).write(path, value) }

    @Before fun open() = runBlocking {
        app.startActivity(app.packageManager.getLaunchIntentForPackage(app.packageName)!!.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK or Intent.FLAG_ACTIVITY_NEW_TASK))
        assertNotNull("the first screen", device.wait(Until.findObject(By.res("home")), 15_000))
        withTimeout(20_000) { app.store.phase.first { it == Phase.Ready } }
        app.asks.storage()
        Unit
    }

    @After fun close() = runBlocking {
        server.close()
        set("downloads.openWhenFinished", false)
        set("mobile.battery.keepScreenOn", false)
        set("mobile.saveToGallery", "off")
    }

    private suspend fun fetch(url: String): app.prism.mobile.core.ffi.Item {
        app.core.call { it.share(url, null) }
        val item = withTimeout(30_000) { app.store.items.first { l -> l.all.any { it.url == url && it.status in setOf(Status.COMPLETED, Status.FAILED) } }.all.first { it.url == url } }
        assertEquals(item.errorDetail ?: "", Status.COMPLETED, item.status)
        return item
    }

    private fun known(name: String): Boolean =
        app.contentResolver.query(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, arrayOf("_id"), "_display_name = ?", arrayOf(name), null)!!.use { it.count > 0 }

    @Test fun picturesGoToTheGallery() = runBlocking {
        set("mobile.saveToGallery", "images")
        val name = "effect$stamp.png"
        server.files[name] = PNG
        fetch(server.url(name))
        withTimeout(10_000) { while (!known(name)) delay(200) }
    }

    @Test fun aFinishedVideoOpens() = runBlocking {
        set("downloads.openWhenFinished", true)
        set("downloads.openTypes", listOf("mp4"))
        val name = "effect$stamp.mp4"
        server.files[name] = ByteArray(200_000) { (it * 31).toByte() }
        fetch(server.url(name))
        assertNotNull("the player", device.wait(Until.findObject(By.res("player")), 10_000))
        device.pressBack()
        Unit
    }

    @Test fun theScreenStaysOnWhileDownloading() = runBlocking {
        val slow = ServerSocket(0, 5, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) {
            while (!slow.isClosed) runCatching {
                val s = slow.accept()
                thread(isDaemon = true) {
                    runCatching {
                        s.getInputStream().read(ByteArray(8192))
                        s.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Length: 50000000\r\nContent-Type: application/octet-stream\r\n\r\n".toByteArray())
                        while (true) {
                            s.getOutputStream().write(ByteArray(4096))
                            Thread.sleep(100)
                        }
                    }
                }
            }
        }
        val url = "http://127.0.0.1:${slow.localPort}/slow$stamp.bin"
        fun kept() = device.executeShellCommand("dumpsys window windows").split("Window #").any { "app.prism.mobile/" in it && "KEEP_SCREEN_ON" in it }
        try {
            set("mobile.battery.keepScreenOn", true)
            assertTrue("nothing runs yet", !kept())
            app.core.call { it.share(url, null) }
            withTimeout(15_000) { app.store.activity.first { it.downloading > 0u } }
            withTimeout(5_000) { while (!kept()) delay(200) }
            set("mobile.battery.keepScreenOn", false)
            withTimeout(5_000) { while (kept()) delay(200) }
        } finally {
            withContext(Dispatchers.Main) { app.actions.delete(app.store.items.value.all.filter { it.url == url }) }
            slow.close()
        }
    }

    private companion object {
        /** One dark point. */
        val PNG: ByteArray = android.util.Base64.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==", android.util.Base64.DEFAULT)
    }
}
